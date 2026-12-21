//! Commits from compiled apps: the operations React builds, as a JSON array. Limits, accounting
//! and errors match the object walk QuickJS uses.
use std::{borrow::Cow, sync::Arc};

use ink_protocol::{Operation, ReactCommit, SmolStr};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::value::RawValue;

use crate::{MAX_MESSAGE_BYTES, bridge::Thrown};

/// A delta can include explicit defaults that the old full props omitted.
pub(crate) const RESET_ALLOWANCE: usize = br##"{"stroke":"#ffffff","strokeWidth":1}"##.len();

pub(crate) type Points = Arc<[[f32; 2]]>;

pub(crate) fn check_size(bytes: usize) -> Result<(), Thrown> {
    if bytes > MAX_MESSAGE_BYTES {
        return Err(Thrown::Range("native message is too large".into()));
    }
    Ok(())
}

// Use the old JSON lower bound for message admission to keep large paths compatible.
pub(crate) fn path_message_bytes(pairs: usize) -> usize {
    pairs * b"0,0,".len()
}

pub(crate) fn points(coordinates: &[f32]) -> Result<Points, Thrown> {
    let (pairs, rest) = coordinates.as_chunks::<2>();
    if !rest.is_empty() {
        return Err(Thrown::Type("CanvasPath points must be x, y pairs".into()));
    }
    check_size(path_message_bytes(pairs.len()))?;
    if !coordinates.iter().all(|value| value.is_finite()) {
        return Err(Thrown::Type("CanvasPath points must be finite numbers".into()));
    }
    Ok(pairs.into())
}

#[derive(Deserialize)]
struct Fields<'a> {
    #[serde(borrow)]
    op: Option<Cow<'a, str>>,
    #[serde(borrow)]
    r#type: Option<&'a RawValue>,
    #[serde(borrow)]
    id: Option<&'a RawValue>,
    #[serde(borrow)]
    parent: Option<&'a RawValue>,
    #[serde(borrow)]
    before: Option<&'a RawValue>,
    #[serde(borrow)]
    props: Option<&'a RawValue>,
    #[serde(borrow)]
    value: Option<&'a RawValue>,
    #[serde(borrow)]
    changes: Option<Vec<&'a RawValue>>,
    create: Option<bool>,
    points: Option<bool>,
}

/// `paths` holds the coordinates of the operations marked `"points":true`, in order. Returns the
/// commit and the bytes it occupies in the event queue.
pub(crate) fn decode(source: &str, paths: Vec<Points>) -> Result<(ReactCommit, usize), Thrown> {
    let batch: Vec<Fields> = parse(source)?;
    let mut paths = paths.into_iter();
    let mut bytes = batch.len().saturating_mul(32);
    let mut extra_queue_bytes = 0;
    check_size(bytes)?;
    let mut operations = Vec::with_capacity(batch.len());
    for item in batch {
        operations.push(match item.op.as_deref() {
            Some("create") => {
                let kind = field(item.r#type)?;
                Operation::Create {
                    id: id(item.id)?,
                    r#type: kind,
                    props: props(item.props, &mut bytes)?,
                }
            }
            Some("update") => Operation::Update {
                id: id(item.id)?,
                props: props(item.props, &mut bytes)?,
            },
            Some("canvaspath") => {
                let id = id(item.id)?;
                let create = item.create.unwrap_or(false);
                let mut style_bytes = 0;
                let props = props(item.props, &mut style_bytes)?;
                bytes = bytes.saturating_add(style_bytes.saturating_sub(RESET_ALLOWANCE));
                check_size(bytes)?;
                let points = if item.points == Some(true) { paths.next() } else { None };
                if let Some(points) = &points {
                    let message_bytes = path_message_bytes(points.len());
                    bytes = bytes.saturating_add(message_bytes);
                    check_size(bytes)?;
                    extra_queue_bytes += size_of_val(&**points) - message_bytes;
                }
                if (create || item.points == Some(true)) && points.is_none() {
                    return Err(Thrown::Type("CanvasPath requires points".into()));
                }
                Operation::CanvasPath { id, create, points, props }
            }
            Some("insert") => Operation::Insert {
                id: id(item.id)?,
                parent: id(item.parent)?,
                before: item.before.map(|before| id(Some(before))).transpose()?,
            },
            Some("remove") => Operation::Remove {
                id: id(item.id)?,
                parent: id(item.parent)?,
            },
            Some("hidden") => Operation::Hidden {
                id: id(item.id)?,
                value: field(item.value)?,
            },
            Some("text") => {
                let changes = item.changes.unwrap_or_default();
                let (changes, rest) = changes.as_chunks::<2>();
                if !rest.is_empty() {
                    return Err(Thrown::Type("invalid text batch length".into()));
                }
                bytes = bytes.saturating_add(changes.len().saturating_mul(16));
                check_size(bytes)?;
                let mut ids = Vec::with_capacity(changes.len());
                let mut values = Vec::with_capacity(changes.len());
                for &[target, text] in changes {
                    ids.push(id(Some(target))?);
                    let text: SmolStr = parse(text.get())?;
                    bytes = bytes.saturating_add(text.len());
                    check_size(bytes)?;
                    values.push(text);
                }
                Operation::Text { ids, values }
            }
            _ => return Err(Thrown::Type("unknown React operation".into())),
        });
    }
    Ok((ReactCommit(operations), bytes + extra_queue_bytes))
}

fn parse<'a, T: Deserialize<'a>>(source: &'a str) -> Result<T, Thrown> {
    serde_json::from_str(source).map_err(|error| Thrown::Type(error.to_string().into()))
}

fn field<T: DeserializeOwned>(value: Option<&RawValue>) -> Result<T, Thrown> {
    parse(value.map_or("null", RawValue::get))
}

fn props<T: DeserializeOwned>(value: Option<&RawValue>, bytes: &mut usize) -> Result<T, Thrown> {
    let value = value.ok_or_else(|| Thrown::Type("invalid React JSON value".into()))?.get();
    *bytes = bytes.saturating_add(value.len());
    check_size(*bytes)?;
    parse(value)
}

fn id(value: Option<&RawValue>) -> Result<usize, Thrown> {
    value
        .and_then(|value| value.get().parse::<f64>().ok())
        .filter(|number| number.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(number))
        .and_then(|number| usize::try_from(number as u64).ok())
        .ok_or_else(|| Thrown::Type("invalid React identifier".into()))
}
