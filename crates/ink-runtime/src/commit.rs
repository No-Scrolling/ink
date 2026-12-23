//! Commits from compiled apps: the operations React builds, as an array in the binary form.
//! Limits, accounting and errors match the object walk QuickJS uses.
use ink_protocol::{Decoder, Map, Operation, Points, ReactCommit};

use crate::{MAX_MESSAGE_BYTES, bridge::Thrown};

/// A delta can include explicit defaults that the old full props omitted.
pub(crate) const RESET_ALLOWANCE: usize = br##"{"stroke":"#ffffff","strokeWidth":1}"##.len();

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

/// `paths` holds the coordinates of the operations whose `points` is true, in order. Returns the
/// commit and the bytes it occupies in the event queue.
pub(crate) fn decode(source: &[u8], paths: Vec<Points>) -> Result<(ReactCommit, usize), Thrown> {
    let mut source = Decoder::new(source);
    let mut paths = paths.into_iter();
    let mut operations = Vec::new();
    let (mut bytes, mut extra_queue_bytes) = (0_usize, 0);
    if !source.array().map_err(refused)? {
        return Err(Thrown::Type("Expected an array of React operations".into()));
    }
    while source.item().map_err(refused)? {
        let (fields, props_bytes) = operation(&mut source)?;
        let points = match fields.get("points").and_then(|points| points.as_bool()) {
            Some(true) => Some(paths.next().ok_or_else(|| Thrown::Type("CanvasPath requires points".into()))?),
            _ => None,
        };
        let operation = Operation::from_fields(fields, points).map_err(|error| Thrown::Type(error.into()))?;
        bytes = bytes.saturating_add(32).saturating_add(match &operation {
            Operation::Create { .. } | Operation::Update { .. } => props_bytes,
            Operation::CanvasPath { points, .. } => {
                let coordinates = points.as_ref().map_or(0, |points| {
                    let message_bytes = path_message_bytes(points.len());
                    extra_queue_bytes += size_of_val(&**points) - message_bytes;
                    message_bytes
                });
                props_bytes.saturating_sub(RESET_ALLOWANCE) + coordinates
            }
            Operation::Text { ids, values } => values.iter().map(|text| text.len()).sum::<usize>() + ids.len() * 16,
            _ => 0,
        });
        check_size(bytes)?;
        operations.push(operation);
    }
    source.finish().map_err(refused)?;
    Ok((ReactCommit(operations), bytes + extra_queue_bytes))
}

/// An operation's fields and the length of its properties.
fn operation(source: &mut Decoder) -> Result<(Map, usize), Thrown> {
    if !source.object().map_err(refused)? {
        return Err(Thrown::Type("unknown React operation".into()));
    }
    let mut fields = Map::new();
    let mut props_bytes = 0;
    while let Some(key) = source.key().map_err(refused)? {
        let start = source.position();
        let value = source.value().map_err(refused)?;
        if key == "props" {
            props_bytes = source.position() - start;
            check_size(props_bytes)?;
        }
        fields.insert(key, value);
    }
    Ok((fields, props_bytes))
}

pub(crate) fn refused(error: ink_protocol::DecodeError) -> Thrown {
    match error {
        ink_protocol::DecodeError::Malformed => Thrown::Type(error.to_string().into()),
        ink_protocol::DecodeError::TooDeep => Thrown::Range(error.to_string().into()),
    }
}
