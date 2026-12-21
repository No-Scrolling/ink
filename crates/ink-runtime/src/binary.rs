use std::{collections::HashMap, sync::{Arc, Mutex}};
use super::{Event, EventSink, MAX_MESSAGE_BYTES, bridge::Thrown};

pub(super) const MAX_BYTES: usize = 512 * 1024;
const MAX_QUEUED_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Default)]
pub(super) struct Buffers(Arc<Mutex<Queued>>);

#[derive(Default)]
struct Queued {
    buffers: HashMap<u64, Vec<u8>>,
    bytes: usize,
}

impl Queued {
    fn remove(&mut self, id: u64) -> Option<Vec<u8>> {
        let bytes = self.buffers.remove(&id)?;
        self.bytes -= bytes.len();
        Some(bytes)
    }
}

impl Buffers {
    pub fn take(&self, id: u64) -> Option<Vec<u8>> { self.0.lock().ok()?.remove(id) }
}

impl Buffers {
    pub(crate) fn post(&self, message: String, bytes: Option<&[u8]>, events: &EventSink) -> Result<(), Thrown> {
        if message.len() > MAX_MESSAGE_BYTES { return Err(Thrown::Range("native message is too large".into())); }
        let request: serde_json::Value = serde_json::from_str(&message).map_err(|_| Thrown::Type("invalid binary request".into()))?;
        let id = request.get("id").and_then(serde_json::Value::as_u64).filter(|id| *id > 0)
            .ok_or_else(|| Thrown::Type("invalid binary request ID".into()))?;
        if request.get("type").and_then(serde_json::Value::as_str) != Some("call") || request.get("binary") != Some(&serde_json::Value::Bool(true)) {
            return Err(Thrown::Type("binary payload requires a native call".into()));
        }
        let bytes = bytes.ok_or_else(|| Thrown::Type("detached binary buffer".into()))?;
        if bytes.len() > MAX_BYTES { return Err(Thrown::Range("native binary payload is too large".into())); }
        let mut queued = self.0.lock().map_err(|_| Thrown::Error("binary queue unavailable".into()))?;
        if queued.buffers.len() >= 256 || queued.bytes + bytes.len() > MAX_QUEUED_BYTES {
            return Err(Thrown::Error("busy: native binary queue is full".into()));
        }
        if queued.buffers.contains_key(&id) { return Err(Thrown::Type("duplicate binary request ID".into())); }
        queued.buffers.insert(id, bytes.to_vec());
        queued.bytes += bytes.len();
        if events.try_send(Event::Message(message)).is_err() {
            queued.remove(id);
            return Err(Thrown::Error("busy: native event queue is unavailable".into()));
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "quickjs"))]
#[path = "../../../test/unit/runtime-binary.rs"]
mod tests;
