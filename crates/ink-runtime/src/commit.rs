mod list;

use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, mpsc::TrySendError},
};

use ink_protocol::{Operation, ReactCommit};
use rquickjs::{Array, Ctx, Exception, FromJs, Function, Object, Result, TypedArray, Value};

use crate::{Event, EventSink, MAX_MESSAGE_BYTES};

pub(crate) fn install(
    ctx: &Ctx<'_>,
    events: EventSink,
    failed: Rc<RefCell<bool>>,
    snapshots: crate::host::Snapshots,
) -> Result<()> {
    let released = snapshots.clone();
    ctx.globals().set("__inkReleaseCollectionRows", Function::new(ctx.clone(), move |id: Id| {
        let rows = released.lock().unwrap().remove(&(id.0 as u64));
        drop(rows);
    })?)?;
    ctx.globals().prop("__inkListPages", true)?;
    ctx.globals().set(
        "__inkCommit",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, batch: Array<'_>| {
            ensure_open(&ctx, &failed)?;
            let (commit, bytes) = read(batch, &snapshots)?;
            send(&ctx, &events, &failed, commit, bytes)
        })?,
    )
}

fn ensure_open(ctx: &Ctx<'_>, failed: &Rc<RefCell<bool>>) -> Result<()> {
    if *failed.borrow() {
        return Err(Exception::throw_message(
            ctx,
            "native commit delivery failed; reload the runtime",
        ));
    }
    Ok(())
}

fn send(
    ctx: &Ctx<'_>,
    events: &EventSink,
    failed: &Rc<RefCell<bool>>,
    commit: ReactCommit,
    bytes: usize,
) -> Result<()> {
    events
        .try_send_sized(Event::Commit(commit), bytes)
        .map_err(|error| {
            *failed.borrow_mut() = true;
            Exception::throw_message(
                ctx,
                match error {
                    TrySendError::Full(_) => "busy: native event queue is full",
                    TrySendError::Disconnected(_) => "unavailable: native event queue is closed",
                },
            )
        })
}

fn read(batch: Array<'_>, snapshots: &crate::host::Snapshots) -> Result<(ReactCommit, usize)> {
    let ctx = batch.ctx();
    let mut bytes = batch.len().saturating_mul(32);
    let mut extra_queue_bytes = 0;
    check_size(ctx, bytes)?;
    let mut operations = Vec::with_capacity(batch.len());
    for item in batch.iter::<Object>() {
        let item = item?;
        let op: String = item.get("op")?;
        let operation = match op.as_str() {
            "create" => {
                let kind: String = item.get("type")?;
                Operation::Create {
                    id: item.get::<_, Id>("id")?.0,
                    r#type: serde_json::from_value(serde_json::Value::String(kind))
                        .map_err(|error| Exception::throw_type(ctx, &error.to_string()))?,
                    props: json(ctx, &item, "props", &mut bytes)?,
                }
            }
            "update" => Operation::Update {
                id: item.get::<_, Id>("id")?.0,
                props: json(ctx, &item, "props", &mut bytes)?,
            },
            "list" => list::read_pages(ctx, &item, &mut bytes, &mut extra_queue_bytes)?,
            "canvaspath" => {
                let id = item.get::<_, Id>("id")?.0;
                let create = item.get::<_, Option<bool>>("create")?.unwrap_or(false);
                let mut style_bytes = 0;
                let props = json(ctx, &item, "props", &mut style_bytes)?;
                // A delta can include explicit defaults that the old full props omitted.
                let reset_allowance = br##"{"stroke":"#ffffff","strokeWidth":1}"##.len();
                bytes = bytes.saturating_add(style_bytes.saturating_sub(reset_allowance));
                check_size(ctx, bytes)?;
                let points = item.get::<_, Option<TypedArray<f32>>>("points")?
                    .map(|points| path_points(ctx, points, &mut bytes, &mut extra_queue_bytes))
                    .transpose()?;
                if create && points.is_none() {
                    return Err(Exception::throw_type(ctx, "CanvasPath requires points"));
                }
                Operation::CanvasPath { id, create, points, props }
            }
            "insert" => Operation::Insert {
                id: item.get::<_, Id>("id")?.0,
                parent: item.get::<_, Id>("parent")?.0,
                before: item.get::<_, Option<Id>>("before")?.map(|id| id.0),
            },
            "remove" => Operation::Remove {
                id: item.get::<_, Id>("id")?.0,
                parent: item.get::<_, Id>("parent")?.0,
            },
            "hidden" => Operation::Hidden {
                id: item.get::<_, Id>("id")?.0,
                value: item.get("value")?,
            },
            "text" => {
                let changes: Array = item.get("changes")?;
                let count = changes.len() / 2;
                if changes.len() % 2 != 0 {
                    return Err(Exception::throw_type(ctx, "invalid text batch length"));
                }
                bytes = bytes.saturating_add(count.saturating_mul(16));
                check_size(ctx, bytes)?;
                let mut ids = Vec::with_capacity(count);
                let mut texts = Vec::with_capacity(count);
                for index in (0..changes.len()).step_by(2) {
                    ids.push(changes.get::<Id>(index)?.0);
                    let encoded = changes.get::<rquickjs::String>(index + 1)?.to_cstring()?;
                    // CString owns this byte range until the compact copy is made.
                    let data = unsafe {
                        std::slice::from_raw_parts(encoded.as_ptr().cast::<u8>(), encoded.len())
                    };
                    let text = std::str::from_utf8(data)?;
                    bytes = bytes.saturating_add(text.len());
                    check_size(ctx, bytes)?;
                    texts.push(ink_protocol::SmolStr::new(text));
                }
                Operation::Text { ids, values: texts }
            }
            _ => return Err(Exception::throw_type(ctx, "unknown React operation")),
        };
        if let Operation::Create { id, props, r#type: ink_protocol::HostKind::NativeList }
            | Operation::Update { id, props } = &operation
            && let Some(token) = props.get("collectionSnapshot").and_then(serde_json::Value::as_u64)
        {
            let rows = snapshots.lock().unwrap().get(&token).cloned()
                .ok_or_else(|| Exception::throw_type(ctx, "collection snapshot expired"))?;
            operations.push(Operation::CollectionRows { id: *id, rows });
        }
        operations.push(operation);
    }
    Ok((ReactCommit(operations), bytes + extra_queue_bytes))
}

fn path_points<'js>(
    ctx: &Ctx<'js>,
    points: TypedArray<'js, f32>,
    bytes: &mut usize,
    extra_queue_bytes: &mut usize,
) -> Result<Arc<[[f32; 2]]>> {
    let raw = points.as_raw()
        .ok_or_else(|| Exception::throw_type(ctx, "CanvasPath points buffer is detached"))?;
    if raw.len() % size_of::<[f32; 2]>() != 0 {
        return Err(Exception::throw_type(ctx, "CanvasPath points must be x, y pairs"));
    }
    // Use the old JSON lower bound for message admission to keep large paths compatible.
    let pair_count = raw.len() / size_of::<[f32; 2]>();
    let message_bytes = pair_count * b"0,0,".len();
    *bytes = bytes.saturating_add(message_bytes);
    check_size(ctx, *bytes)?;
    *extra_queue_bytes += raw.len() - message_bytes;
    // QuickJS cannot run between getting this pointer and copying the view.
    let data = unsafe { raw.as_ref() };
    let (coordinates, _) = data.as_chunks::<4>();
    let pairs: Arc<[[f32; 2]]> = coordinates.as_chunks::<2>().0.iter()
        .map(|&[x, y]| [f32::from_ne_bytes(x), f32::from_ne_bytes(y)])
        .collect();
    if !pairs.iter().flatten().all(|value| value.is_finite()) {
        return Err(Exception::throw_type(ctx, "CanvasPath points must be finite numbers"));
    }
    Ok(pairs)
}

fn json<'js, T: serde::de::DeserializeOwned>(
    ctx: &Ctx<'js>,
    item: &Object<'js>,
    key: &str,
    bytes: &mut usize,
) -> Result<T> {
    let value: Value = item.get(key)?;
    let encoded = ctx.json_stringify(value)?
        .ok_or_else(|| Exception::throw_type(ctx, "invalid React JSON value"))?
        .to_cstring()?;
    *bytes = bytes.saturating_add(encoded.len());
    check_size(ctx, *bytes)?;
    serde_json::from_str(&encoded)
        .map_err(|error| Exception::throw_type(ctx, &error.to_string()))
}

fn check_size(ctx: &Ctx<'_>, bytes: usize) -> Result<()> {
    if bytes > MAX_MESSAGE_BYTES {
        return Err(Exception::throw_range(ctx, "native message is too large"));
    }
    Ok(())
}

struct Id(usize);

impl<'js> FromJs<'js> for Id {
    fn from_js(ctx: &Ctx<'js>, value: Value<'js>) -> Result<Self> {
        let number = value
            .as_number()
            .filter(|number| {
                number.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(number)
            })
            .and_then(|number| usize::try_from(number as u64).ok())
            .ok_or_else(|| Exception::throw_type(ctx, "invalid React identifier"))?;
        Ok(Self(number))
    }
}
