//! Runs an app compiled to machine code.
use std::{
    borrow::Cow,
    cell::RefCell,
    ffi::c_void,
    rc::Rc,
    sync::{
        Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, anyhow, ensure};

use crate::{
    Engine,
    bridge::{Bridge, Thrown},
    commit,
    host::NativeResult,
    program::{ABI, Bytes, FAILED, Host, PENDING, Program},
};

/// Programs with a running runtime. A program's state is static, so there is one at most.
static RUNNING: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static RELEASED: Condvar = Condvar::new();

/// Lets a runtime that is waiting for its program notice that it has been stopped.
pub(crate) fn wake_waiters() {
    // Taking the lock orders this after a waiter's check of its stop flag.
    drop(RUNNING.lock().unwrap_or_else(PoisonError::into_inner));
    RELEASED.notify_all();
}

struct Claim(usize);

impl Claim {
    fn wait(program: &'static Program, stopped: &AtomicBool) -> Option<Self> {
        let key = std::ptr::from_ref(program) as usize;
        let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
        while !stopped.load(Ordering::Acquire) {
            if !running.contains(&key) {
                running.push(key);
                return Some(Self(key));
            }
            running = RELEASED.wait(running).unwrap_or_else(PoisonError::into_inner);
        }
        None
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        RUNNING.lock().unwrap_or_else(PoisonError::into_inner).retain(|key| *key != self.0);
        RELEASED.notify_all();
    }
}

/// What host calls reach. No host call runs JavaScript, so none of these borrows nest.
struct State {
    bridge: Rc<Bridge>,
    error: RefCell<Cow<'static, str>>,
    failure: RefCell<Option<String>>,
    paths: RefCell<Vec<commit::Points>>,
    #[cfg(feature = "network")]
    url: RefCell<String>,
}

pub(crate) struct Compiled {
    program: &'static Program,
    host: Box<Host>,
    state: Box<State>,
    // Released after `drop` has stopped the program.
    _claim: Claim,
}

impl Compiled {
    /// Returns None if the runtime was stopped while another one still had the program.
    /// `stopped` must outlive the runtime, because the program reads it.
    pub(crate) fn start(program: &'static Program, bridge: Rc<Bridge>, stopped: &AtomicBool) -> Result<Option<Self>> {
        ensure!(
            program.abi == ABI,
            "compiled app uses program ABI {}, but this runtime needs {ABI}",
            program.abi
        );
        let Some(claim) = Claim::wait(program, stopped) else {
            return Ok(None);
        };
        let state = Box::new(State {
            bridge,
            error: RefCell::default(),
            failure: RefCell::default(),
            paths: RefCell::default(),
            #[cfg(feature = "network")]
            url: RefCell::default(),
        });
        let host = Box::new(Host {
            context: std::ptr::from_ref::<State>(&state).cast_mut().cast(),
            stopped: std::ptr::from_ref(stopped),
            error,
            fail,
            path,
            commit,
            post,
            post_bytes,
            next_id,
            schedule,
            cancel,
            now,
            url,
        });
        // Built before starting, so a failed start still stops the program.
        let engine = Self { program, host, state, _claim: claim };
        engine.check(unsafe { (program.start)(&*engine.host) })?;
        Ok(Some(engine))
    }

    fn check(&self, status: i32) -> Result<i32> {
        if status != FAILED {
            return Ok(status);
        }
        let reason = self.state.failure.borrow_mut().take();
        Err(anyhow!(reason.unwrap_or_else(|| "compiled app failed without a reason".into())))
    }
}

impl Drop for Compiled {
    fn drop(&mut self) {
        unsafe { (self.program.stop)() }
    }
}

impl Engine for Compiled {
    fn run_jobs(&mut self, limit: u32, _stopped: &AtomicBool) -> Result<bool> {
        Ok(self.check(unsafe { (self.program.run_jobs)(limit) })? == PENDING)
    }

    fn receive(&mut self, message: String, bytes: Option<Vec<u8>>) -> Result<()> {
        let bytes = bytes.as_deref().map(borrow);
        let bytes = bytes.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        self.check(unsafe { (self.program.receive)(borrow(message.as_bytes()), bytes) })?;
        Ok(())
    }

    fn resolve(&mut self, result: NativeResult) -> Result<()> {
        let [value, kind, message] = [&result.value, &result.kind, &result.message]
            .map(|field| field.as_ref().map(|field| borrow(field.as_bytes())));
        let pointer = |field: &Option<Bytes>| field.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        self.check(unsafe {
            (self.program.resolve)(
                result.id as f64,
                pointer(&value),
                pointer(&kind),
                pointer(&message),
                result.retryable.map_or(-1, i32::from),
            )
        })?;
        Ok(())
    }

    fn fire_timer(&mut self, id: u32) -> Result<()> {
        self.check(unsafe { (self.program.fire_timer)(id) })?;
        Ok(())
    }

    fn collect(&mut self) -> bool {
        unsafe { (self.program.collect)() };
        // Collection can queue finalisers, and only running jobs tells.
        true
    }

    fn idle(&mut self) -> Option<Duration> {
        u64::try_from(unsafe { (self.program.idle)() }).ok().map(Duration::from_millis)
    }

    #[cfg(all(debug_assertions, feature = "quickjs"))]
    fn evaluate_development(&mut self, _source: String) -> Result<()> {
        Err(anyhow!("development evaluation is unavailable for compiled apps"))
    }
}

fn borrow(bytes: &[u8]) -> Bytes {
    Bytes { data: bytes.as_ptr(), length: bytes.len() }
}

// The host callbacks. Each `context` is the `State` of a live `Compiled`.

unsafe fn state<'a>(context: *mut c_void) -> &'a State {
    unsafe { &*context.cast::<State>() }
}

unsafe fn slice<'a>(bytes: Bytes) -> &'a [u8] {
    if bytes.length == 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(bytes.data, bytes.length) }
}

unsafe fn text<'a>(bytes: Bytes) -> Result<&'a str, Thrown> {
    std::str::from_utf8(unsafe { slice(bytes) }).map_err(|_| Thrown::Type("string is not valid UTF-8".into()))
}

fn status(state: &State, result: Result<(), Thrown>) -> i32 {
    let (status, message) = match result {
        Ok(()) => return 0,
        Err(Thrown::Error(message)) => (1, message),
        Err(Thrown::Type(message)) => (2, message),
        Err(Thrown::Range(message)) => (3, message),
    };
    *state.error.borrow_mut() = message;
    status
}

unsafe extern "C" fn error(context: *mut c_void) -> Bytes {
    borrow(unsafe { state(context) }.error.borrow().as_bytes())
}

unsafe extern "C" fn fail(context: *mut c_void, message: Bytes) {
    let message = String::from_utf8_lossy(unsafe { slice(message) }).into_owned();
    *unsafe { state(context) }.failure.borrow_mut() = Some(message);
}

unsafe extern "C" fn path(context: *mut c_void, points: *const f32, count: usize) -> i32 {
    let state = unsafe { state(context) };
    let coordinates = if count == 0 { &[] } else { unsafe { std::slice::from_raw_parts(points, count) } };
    let result = state.bridge.ensure_commits_open().and_then(|()| {
        state.paths.borrow_mut().push(commit::points(coordinates)?);
        Ok(())
    });
    // The batch these belonged to will not be committed.
    if result.is_err() {
        state.paths.borrow_mut().clear();
    }
    status(state, result)
}

unsafe extern "C" fn commit(context: *mut c_void, operations: Bytes) -> i32 {
    let state = unsafe { state(context) };
    let paths = state.paths.take();
    let result = state.bridge.ensure_commits_open().and_then(|()| {
        let (commit, bytes) = commit::decode(unsafe { text(operations) }?, paths)?;
        state.bridge.commit(commit, bytes)
    });
    status(state, result)
}

unsafe extern "C" fn post(context: *mut c_void, message: Bytes) -> i32 {
    let state = unsafe { state(context) };
    let result = unsafe { text(message) }.and_then(|message| state.bridge.post(message.to_owned()));
    status(state, result)
}

unsafe extern "C" fn post_bytes(context: *mut c_void, message: Bytes, bytes: Bytes) -> i32 {
    let state = unsafe { state(context) };
    let result = unsafe { text(message) }
        .and_then(|message| state.bridge.post_bytes(message.to_owned(), Some(unsafe { slice(bytes) })));
    status(state, result)
}

unsafe extern "C" fn next_id(context: *mut c_void, id: *mut f64) -> i32 {
    let state = unsafe { state(context) };
    let result = state.bridge.next_id().map(|next| unsafe { *id = next });
    status(state, result)
}

unsafe extern "C" fn schedule(context: *mut c_void, id: u32, delay: u32) {
    unsafe { state(context) }.bridge.schedule(id, delay);
}

unsafe extern "C" fn cancel(context: *mut c_void, id: u32) {
    unsafe { state(context) }.bridge.cancel(id);
}

unsafe extern "C" fn now(context: *mut c_void) -> f64 {
    unsafe { state(context) }.bridge.now()
}

unsafe extern "C" fn url(context: *mut c_void, operation: u32, input: Bytes, base: *const Bytes) -> Bytes {
    let invalid = Bytes { data: std::ptr::null(), length: 0 };
    #[cfg(feature = "network")]
    {
        let base = unsafe { base.as_ref() }.map(|&base| unsafe { text(base) }).transpose();
        if let Ok(base) = base
            && let Ok(input) = unsafe { text(input) }
            && let Some(href) = crate::url::url(operation, input, base)
        {
            let mut result = unsafe { state(context) }.url.borrow_mut();
            *result = href;
            return borrow(result.as_bytes());
        }
    }
    #[cfg(not(feature = "network"))]
    let _ = (context, operation, input, base);
    invalid
}
