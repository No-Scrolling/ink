//! Bulk native lists arrive in bounded pages. Decode every page before publishing
//! one commit, so a rejected page cannot leave a partially updated native tree.
use super::{Id, check_size, json};
use ink_protocol::{HostKind, Operation};
use rquickjs::{
    Array, Class, Constructor, Ctx, Exception, Function, JsLifetime, Object, Result, TypedArray,
    class::{JsClass, Trace, Tracer, Writable},
};
use serde_json::{Map, Value};
use std::{cell::Cell, rc::Rc};

const MAX_ROWS: usize = 100_000;
const MAX_PAGE: usize = 256;
const MAX_LIST_BYTES: usize = 8 * 1024 * 1024;

struct Batch {
    records: Vec<Value>,
    measurement: Value,
    bytes: usize,
    pages: usize,
}

// An unfinished render owns its staged rows. Count their encoded size across
// the runtime, since native allocations are outside the QuickJS heap limit.
struct Staged {
    batch: Option<Batch>,
    pending: Rc<Cell<usize>>,
}

impl Staged {
    fn take(&mut self) -> Option<Batch> {
        let batch = self.batch.take()?;
        self.pending.set(self.pending.get() - batch.bytes);
        Some(batch)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        self.take();
    }
}

// Only owned JSON values, no references into QuickJS.
unsafe impl<'js> JsLifetime<'js> for Staged {
    type Changed<'to> = Self;
}

impl<'js> Trace<'js> for Staged {
    fn trace<'a>(&self, _: Tracer<'a, 'js>) {}
}

impl<'js> JsClass<'js> for Staged {
    const NAME: &'static str = "ListBatch";
    type Mutable = Writable;

    fn constructor(_: &Ctx<'js>) -> Result<Option<Constructor<'js>>> {
        Ok(None)
    }
}

impl Batch {
    fn new(ctx: &Ctx<'_>, measurement: Value) -> Result<Self> {
        if !matches!(
            measurement,
            Value::Null | Value::Number(_) | Value::String(_)
        ) {
            return Err(Exception::throw_type(ctx, "Invalid list measurement key"));
        }
        Ok(Self {
            records: Vec::new(),
            measurement,
            bytes: 0,
            pages: 0,
        })
    }

    fn append<'js>(&mut self, ctx: &Ctx<'js>, page: &Object<'js>) -> Result<()> {
        self.pages += 1;
        if self.pages > MAX_ROWS.div_ceil(MAX_PAGE) {
            return Err(Exception::throw_range(ctx, "Too many list pages"));
        }
        let measurement_bytes = match &self.measurement {
            Value::String(s) => s.len(),
            _ => 8,
        };
        let keys: Array = page.get("keys")?;
        let mut size = 0;
        let values: Vec<Value> = json(ctx, page, "values", &mut size)?;
        if keys.is_empty() || keys.len() > MAX_PAGE || self.records.len() + keys.len() > MAX_ROWS {
            return Err(Exception::throw_range(ctx, "Invalid list page size"));
        }
        if values.len() != keys.len() {
            return Err(Exception::throw_type(
                ctx,
                "List page keys and values differ",
            ));
        }
        for (key, values) in keys.iter::<String>().zip(values) {
            let key = key?;
            size += key.len() + measurement_bytes + 32;
            check_size(ctx, size)?;
            let mut record = Map::new();
            record.insert("key".into(), Value::String(key));
            record.insert("values".into(), values);
            record.insert("measurementKey".into(), self.measurement.clone());
            self.records.push(Value::Object(record));
        }
        self.bytes += size;
        if self.bytes > MAX_LIST_BYTES {
            return Err(Exception::throw_range(ctx, "List batch is too large"));
        }
        Ok(())
    }
}

fn consume<'js>(ctx: &Ctx<'js>, handle: &Class<'js, Staged>) -> Result<Batch> {
    handle
        .try_borrow_mut()?
        .take()
        .ok_or_else(|| Exception::throw_type(ctx, "List batch already consumed"))
}

pub(super) fn install<'js>(ctx: &Ctx<'js>) -> Result<()> {
    let pending = Rc::new(Cell::new(0));
    let stage = move |ctx: Ctx<'js>, handle: Option<Class<'js, Staged>>, page: Object<'js>| {
        // Consume before reading user-provided fields. Failed or re-entrant
        // calls cannot reuse a batch that contains only part of a page.
        let mut batch = match handle {
            Some(handle) => consume(&ctx, &handle)?,
            None => Batch::new(&ctx, json(&ctx, &page, "measurement", &mut 0)?)?,
        };
        batch.append(&ctx, &page)?;
        if pending.get() + batch.bytes > MAX_LIST_BYTES {
            // Another list is preparing. Fall back to ordinary commit-time decoding.
            return Ok(None);
        }
        pending.set(pending.get() + batch.bytes);
        let staged = Staged {
            batch: Some(batch),
            pending: pending.clone(),
        };
        Class::instance(ctx, staged).map(Some)
    };
    ctx.globals()
        .prop("__inkStageList", Function::new(ctx.clone(), stage)?)
}

pub(super) fn read_pages<'js>(
    ctx: &Ctx<'js>,
    item: &Object<'js>,
    bytes: &mut usize,
    extra: &mut usize,
) -> Result<Operation> {
    let id = item.get::<_, Id>("id")?.0;
    let create = item.get::<_, bool>("create")?;
    let mut props: Map<String, Value> = json(ctx, item, "props", bytes)?;
    let measurement: Value = json(ctx, item, "measurement", bytes)?;
    let pages: Object = item.get("pages")?;
    let batch = if let Some(staged) = pages.as_class::<Staged>() {
        let batch = consume(ctx, staged)?;
        if batch.measurement != measurement {
            return Err(Exception::throw_type(ctx, "List measurement key changed"));
        }
        batch
    } else {
        let pages = pages
            .as_array()
            .ok_or_else(|| Exception::throw_type(ctx, "Invalid list pages"))?;
        let mut batch = Batch::new(ctx, measurement)?;
        for page in pages.iter::<Object>() {
            batch.append(ctx, &page?)?;
        }
        batch
    };
    *extra += batch.bytes;
    if *extra > MAX_LIST_BYTES {
        return Err(Exception::throw_range(ctx, "List batch is too large"));
    }
    let records = batch.records;
    if let Some(indices) = item.get::<_, Option<TypedArray<u32>>>("indices")? {
        // The slice is valid until the next call into JavaScript.
        let raw = unsafe { indices.as_bytes() }
            .ok_or_else(|| Exception::throw_type(ctx, "Detached list indices"))?;
        if create || props.contains_key("itemSplice") || raw.len() != records.len() * 4 {
            return Err(Exception::throw_type(ctx, "Invalid list indices"));
        }
        *extra += raw.len();
        if *extra > MAX_LIST_BYTES {
            return Err(Exception::throw_range(ctx, "List batch is too large"));
        }
        let positions = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| Value::from(u32::from_ne_bytes(*word)))
            .collect();
        props.insert("itemIndices".into(), Value::Array(positions));
    }
    if !create && let Some(Value::Object(splice)) = props.get_mut("itemSplice") {
        splice.insert("items".into(), Value::Array(records));
    } else {
        props.insert(
            if create { "items" } else { "itemChanges" }.into(),
            Value::Array(records),
        );
    }
    Ok(if create {
        Operation::Create {
            id,
            r#type: HostKind::NativeList,
            props,
        }
    } else {
        Operation::Update { id, props }
    })
}
