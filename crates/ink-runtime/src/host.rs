//! Native modules implemented in Rust answer calls without crossing to the platform's UI thread.
use std::{
    cell::RefCell,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

use ink_protocol::Value;

use crate::{Command, MAX_MESSAGE_BYTES, queue};

/// A `callNative` request addressed to a Rust module.
pub struct NativeCall {
    pub id: u64,
    pub module: String,
    pub operation: String,
    pub payload: Value,
    pub timeout: Duration,
}

pub(crate) struct NativeResult {
    pub(crate) id: u64,
    pub(crate) kind: Option<String>,
    pub(crate) message: Option<String>,
    pub(crate) retryable: Option<bool>,
    pub(crate) value: Option<String>,
}

impl NativeResult {
    fn value_of(id: u64, value: &str) -> Self {
        Self { id, kind: None, message: None, retryable: None, value: Some(value.into()) }
    }

    fn error(id: u64, kind: &str, message: &str, retryable: bool) -> Self {
        Self { id, kind: Some(kind.into()), message: Some(message.into()), retryable: Some(retryable), value: None }
    }

    /// The message an app without the SDK receives. Only QuickJS builds it here.
    #[cfg(feature = "quickjs")]
    pub(crate) fn value(&self) -> Value {
        let mut fields = ink_protocol::Map::new();
        fields.insert("id", self.id.into());
        for (name, text) in [("kind", &self.kind), ("message", &self.message)] {
            if let Some(text) = text {
                fields.insert(name, text.as_str().into());
            }
        }
        if let Some(retryable) = self.retryable {
            fields.insert("retryable", retryable.into());
        }
        fields.insert("type", "result".into());
        if let Some(value) = &self.value {
            fields.insert("value", value.as_str().into());
        }
        Value::Object(fields)
    }

    /// A lower bound for the message's size, without building it.
    fn size(&self) -> usize {
        32 + [&self.kind, &self.message, &self.value].into_iter().flatten().map(String::len).sum::<usize>()
    }
}

/// Delivers results to one runtime. Safe to use from worker threads after the runtime stops.
#[derive(Clone)]
pub struct Responder {
    commands: queue::Sender<Command>,
    stopped: Arc<AtomicBool>,
    pending: Arc<Mutex<ink_protocol::SmallMap<u64, Instant>>>,
    delivery_failed: Arc<Mutex<Option<String>>>,
}

impl Responder {
    pub(crate) fn new(commands: queue::Sender<Command>, stopped: Arc<AtomicBool>, delivery_failed: Arc<Mutex<Option<String>>>) -> Self {
        Self { commands, stopped, pending: Arc::default(), delivery_failed }
    }

    pub fn is_open(&self) -> bool {
        !self.stopped.load(Ordering::Acquire)
    }

    /// Queue a message for `__inkReceive`. Returns false when the runtime can no longer receive it.
    pub fn send(&self, message: impl Into<Value>) -> bool {
        let message = ink_protocol::encode(&message.into());
        let bytes = message.len();
        self.send_command(Command::Message(message, None), bytes)
    }

    fn send_result(&self, result: NativeResult) -> bool {
        let bytes = result.size();
        self.send_command(Command::NativeResult(result), bytes)
    }

    fn send_command(&self, command: Command, bytes: usize) -> bool {
        if !self.is_open() || bytes > MAX_MESSAGE_BYTES { return false; }
        match self.commands.try_send(command, bytes) {
            Ok(()) => true,
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                *self.delivery_failed.lock().unwrap() = Some("JavaScript message queue is full; reload the runtime".into());
                false
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => false,
        }
    }

    /// Resolve request `id` with a string value, or reject it when the envelope exceeds the message limit.
    pub fn resolve(&self, id: u64, value: &str) -> bool {
        let message = NativeResult::value_of(id, value);
        let bytes = message.size();
        if bytes > MAX_MESSAGE_BYTES {
            return self.reject(id, "protocol", "Native result exceeds the message limit", false);
        }
        self.complete(message, bytes)
    }

    pub fn reject(&self, id: u64, kind: &str, message: &str, retryable: bool) -> bool {
        let result = NativeResult::error(id, kind, message, retryable);
        let bytes = result.size();
        self.complete(result, bytes)
    }

    fn complete(&self, message: NativeResult, bytes: usize) -> bool {
        let id = message.id;
        let Some(deadline) = self.pending.lock().unwrap().remove(&id) else { return false };
        if Instant::now() >= deadline {
            self.send_result(timeout(id));
            return false;
        }
        self.send_command(Command::NativeResult(message), bytes)
    }
}

fn timeout(id: u64) -> NativeResult {
    NativeResult::error(id, "timeout", "Native request timed out", true)
}

/// Keeps Rust requests subject to the same deadlines and cancellation as platform requests.
pub(crate) struct Requests {
    session: RefCell<Box<dyn NativeSession>>,
    responder: Responder,
}

impl Requests {
    pub(crate) fn new(host: Arc<dyn NativeHost>, responder: Responder) -> Self {
        Self { session: RefCell::new(host.connect(responder.clone())), responder }
    }

    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.responder.pending.lock().unwrap().values().copied().min()
    }

    pub(crate) fn expire(&self) {
        let now = Instant::now();
        let expired = {
            let mut pending = self.responder.pending.lock().unwrap();
            let expired: Vec<_> = pending.iter().filter_map(|(&id, &deadline)| (deadline <= now).then_some(id)).collect();
            for id in &expired { pending.remove(id); }
            expired
        };
        for id in expired {
            self.session.borrow_mut().cancel(id);
            self.responder.send_result(timeout(id));
        }
    }
}

impl Drop for Requests {
    fn drop(&mut self) {
        let pending = std::mem::take(&mut *self.responder.pending.lock().unwrap());
        for id in pending.keys() { self.session.get_mut().cancel(*id); }
    }
}

/// Process-wide provider of Rust native modules.
pub trait NativeHost: Send + Sync {
    fn connect(&self, responder: Responder) -> Box<dyn NativeSession>;
}

/// Native modules for one runtime, used on its JavaScript thread.
pub trait NativeSession {
    /// Handle `call` and return true, or return false to forward it to the platform.
    fn call(&mut self, call: NativeCall) -> bool;
    /// Cancel a request this session accepted. Returns false for requests it does not own.
    fn cancel(&mut self, id: u64) -> bool;
}

/// Returns true if the message was handled without forwarding to the platform.
pub(crate) fn intercept(requests: &Requests, message: &Value) -> bool {
    let Some(id) = message.get("id").and_then(Value::as_u64) else {
        return false;
    };
    let text = |name| message.get(name).and_then(Value::as_str);
    match text("type") {
        Some("cancel") => {
            let owned = requests.responder.pending.lock().unwrap().remove(&id).is_some();
            if owned { requests.session.borrow_mut().cancel(id); }
            owned
        }
        Some("call") if message["controller"].is_null() && message["binary"] != Value::Bool(true) => {
            let (Some(module), Some(operation)) = (text("module"), text("operation")) else {
                return false;
            };
            let timeout = message.get("timeoutMs").and_then(Value::as_u64).unwrap_or(30_000).clamp(1, 2_147_483_647);
            let timeout = Duration::from_millis(timeout);
            let failure = {
                let mut pending = requests.responder.pending.lock().unwrap();
                if id == 0 || id > 9_007_199_254_740_991 || pending.contains_key(&id) {
                    Some(("protocol", "Invalid native request ID", false))
                } else if pending.len() >= 256 {
                    Some(("busy", "Too many pending native requests", true))
                } else {
                    pending.insert(id, Instant::now() + timeout);
                    None
                }
            };
            if let Some((kind, message, retryable)) = failure {
                requests.responder.send_result(NativeResult::error(id, kind, message, retryable));
                return true;
            }
            let handled = requests.session.borrow_mut().call(NativeCall {
                id,
                module: module.to_owned(),
                operation: operation.to_owned(),
                payload: message["payload"].clone(),
                timeout,
            });
            if !handled { requests.responder.pending.lock().unwrap().remove(&id); }
            handled
        }
        _ => false,
    }
}
