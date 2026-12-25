//! Commits from compiled apps, in the form that `program/README.md` describes.
//! Limits, accounting and errors match the object walk QuickJS uses.
use ink_protocol::{Decoder, HostKind, Operation, Props, ReactCommit};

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

/// Returns the commit and the bytes it occupies in the event queue.
pub(crate) fn decode(source: &[u8]) -> Result<(ReactCommit, usize), Thrown> {
    let mut source = Decoder::new(source);
    let mut operations = Vec::new();
    let (mut bytes, mut extra_queue_bytes) = (0_usize, 0);
    while let kind @ 1.. = source.byte().map_err(refused)? {
        let id = |source: &mut Decoder| source.varint().map(|id| id as usize).map_err(refused);
        bytes = bytes.saturating_add(32);
        let operation = match kind {
            1 => Operation::Create {
                id: id(&mut source)?,
                r#type: source.string().map_err(refused).map(|kind| HostKind::from_name(&kind))?
                    .ok_or_else(|| Thrown::Type("unknown React component".into()))?,
                props: props(&mut source, &mut bytes, 0)?,
            },
            2 => Operation::Update { id: id(&mut source)?, props: props(&mut source, &mut bytes, 0)? },
            3 => {
                let id = id(&mut source)?;
                let create = source.byte().map_err(refused)? != 0;
                // One more than their number, or 0 without any.
                let points = match source.varint().map_err(refused)? {
                    0 => None,
                    pairs => {
                        let points = source.points(pairs - 1).map_err(refused)?;
                        let message_bytes = path_message_bytes(points.len());
                        bytes = bytes.saturating_add(message_bytes);
                        extra_queue_bytes += size_of_val(&*points) - message_bytes;
                        if !points.iter().flatten().all(|value| value.is_finite()) {
                            return Err(Thrown::Type("CanvasPath points must be finite numbers".into()));
                        }
                        Some(points.into())
                    }
                };
                if create && points.is_none() {
                    return Err(Thrown::Type("CanvasPath requires points".into()));
                }
                Operation::CanvasPath { id, create, points, props: props(&mut source, &mut bytes, RESET_ALLOWANCE)? }
            }
            4 => {
                let (mut ids, mut values) = (Vec::new(), Vec::new());
                for _ in 0..source.varint().map_err(refused)? {
                    ids.push(id(&mut source)?);
                    let text = source.string().map_err(refused)?;
                    bytes = bytes.saturating_add(16 + text.len());
                    values.push(text);
                }
                Operation::Text { ids, values }
            }
            5 => Operation::Insert {
                id: id(&mut source)?,
                parent: id(&mut source)?,
                before: Some(id(&mut source)?).filter(|&before| before != 0),
            },
            6 => Operation::Remove { id: id(&mut source)?, parent: id(&mut source)? },
            7 => Operation::Hidden { id: id(&mut source)?, value: source.byte().map_err(refused)? != 0 },
            _ => return Err(refused(ink_protocol::DecodeError::Malformed)),
        };
        check_size(bytes)?;
        operations.push(operation);
    }
    source.finish().map_err(refused)?;
    Ok((ReactCommit(operations), bytes + extra_queue_bytes))
}

/// Adds the length of an operation's properties to `bytes`, but for the first `free`.
fn props(source: &mut Decoder, bytes: &mut usize, free: usize) -> Result<Props, Thrown> {
    let start = source.position();
    let props = source.props().map_err(refused)?;
    *bytes = bytes.saturating_add((source.position() - start).saturating_sub(free));
    Ok(props)
}

pub(crate) fn refused(error: ink_protocol::DecodeError) -> Thrown {
    match error {
        ink_protocol::DecodeError::Malformed => Thrown::Type(error.to_string().into()),
        ink_protocol::DecodeError::TooDeep => Thrown::Range(error.to_string().into()),
    }
}
