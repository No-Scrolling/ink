//! What the host functions do, for every engine.
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::TrySendError,
    },
    time::{Duration, Instant},
};

use ink_protocol::{ReactCommit, Value};

use crate::{Event, EventSink, MAX_MESSAGE_BYTES, TimerQueue, binary, host};

/// The JavaScript exception a host function throws.
pub(crate) enum Thrown {
    Error(Cow<'static, str>),
    Type(Cow<'static, str>),
    Range(Cow<'static, str>),
}

pub(crate) struct Bridge {
    events: EventSink,
    binary: binary::Buffers,
    started: Instant,
    commit_failed: Cell<bool>,
    pub(crate) timers: RefCell<TimerQueue>,
    pub(crate) requests: Option<host::Requests>,
}

impl Bridge {
    pub(crate) fn new(events: EventSink, binary: binary::Buffers, requests: Option<host::Requests>) -> Self {
        Self {
            events,
            binary,
            started: Instant::now(),
            commit_failed: Cell::new(false),
            timers: RefCell::default(),
            requests,
        }
    }

    /// `length` is the bytes the message arrived as.
    pub(crate) fn post(&self, message: Value, length: usize) -> Result<(), Thrown> {
        if length > MAX_MESSAGE_BYTES {
            return Err(Thrown::Range("native message is too large".into()));
        }
        if let Some(requests) = &self.requests
            && host::intercept(requests, &message)
        {
            return Ok(());
        }
        self.events.try_send_sized(Event::Message(message), length).map_err(|error| {
            Thrown::Error(match error {
                TrySendError::Full(_) => "busy: native event queue is full".into(),
                TrySendError::Disconnected(_) => "unavailable: native event queue is closed".into(),
            })
        })
    }

    /// `bytes` is None when the buffer is detached.
    pub(crate) fn post_bytes(&self, message: Value, length: usize, bytes: Option<&[u8]>) -> Result<(), Thrown> {
        self.binary.post(message, length, bytes, &self.events)
    }

    /// Checked before a commit is read, so nothing follows a lost one.
    pub(crate) fn ensure_commits_open(&self) -> Result<(), Thrown> {
        if self.commit_failed.get() {
            return Err(Thrown::Error("native commit delivery failed; reload the runtime".into()));
        }
        Ok(())
    }

    pub(crate) fn commit(&self, commit: ReactCommit, bytes: usize) -> Result<(), Thrown> {
        self.events.try_send_sized(Event::Commit(commit), bytes).map_err(|error| {
            self.commit_failed.set(true);
            Thrown::Error(match error {
                TrySendError::Full(_) => "busy: native event queue is full".into(),
                TrySendError::Disconnected(_) => "unavailable: native event queue is closed".into(),
            })
        })
    }

    pub(crate) fn commit_failed(&self) -> bool {
        self.commit_failed.get()
    }

    pub(crate) fn schedule(&self, id: u32, delay: u32) {
        self.timers.borrow_mut().insert(id, Instant::now() + Duration::from_millis(delay.into()));
    }

    pub(crate) fn cancel(&self, id: u32) {
        self.timers.borrow_mut().remove(id);
    }

    pub(crate) fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    pub(crate) fn next_id(&self) -> Result<f64, Thrown> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        if id > 9_007_199_254_740_991 {
            return Err(Thrown::Range("native identifier space is exhausted".into()));
        }
        Ok(id as f64)
    }
}
