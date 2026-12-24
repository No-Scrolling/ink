//! Runs an app compiled to machine code.
use std::{
    borrow::Cow,
    cell::RefCell,
    ffi::c_void,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError, atomic::AtomicBool},
    time::Duration,
};

use ink_error::{Error, Result, ensure};
use ink_protocol::Value;

use crate::{
    Engine,
    bridge::{Bridge, Thrown},
    collation,
    commit,
    host::NativeResult,
    program::{self, ABI, Bytes, Entry, FAILED, Host, HostCalls, Instance, PENDING, Program},
};

/// The instance a runtime is running, which other threads may interrupt.
#[derive(Clone, Default)]
pub(crate) struct Interrupt(Arc<Mutex<Option<Running>>>);

struct Running(&'static Program, *mut Instance);

// SAFETY: `interrupt` is the one call a program takes from any thread, and the lock keeps the
// instance from being stopped during it.
unsafe impl Send for Running {}

impl Interrupt {
    /// End whatever the program is doing. The runtime's stop flag must be set.
    pub(crate) fn interrupt(&self) {
        if let Some(Running(program, instance)) = *self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            unsafe { (program.interrupt)(instance) }
        }
    }

    fn set(&self, running: Option<Running>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = running;
    }
}

/// What host calls reach. No host call runs JavaScript, so none of these borrows nest.
struct State {
    bridge: Rc<Bridge>,
    error: RefCell<Cow<'static, str>>,
    failure: RefCell<Option<String>>,
    /// The last text that a call returned.
    #[cfg(any(feature = "network", feature = "intl"))]
    text: RefCell<String>,
}

pub(crate) struct Compiled {
    program: &'static Program,
    instance: *mut Instance,
    // The instance holds a pointer to the host, which points to the state.
    _host: Box<Host>,
    state: Box<State>,
    interrupt: Interrupt,
}

impl Compiled {
    /// `stopped` must outlive the runtime, because the program reads it.
    pub(crate) fn start(
        program: &'static Program,
        entry: Entry,
        bridge: Rc<Bridge>,
        stopped: &AtomicBool,
        interrupt: Interrupt,
    ) -> Result<Self> {
        ensure!(
            program.abi == ABI,
            "compiled app uses program ABI {}, but this runtime needs {ABI}",
            program.abi
        );
        ensure!(program.has(entry), "the compiled app has no {entry:?} bundle");
        let state = Box::new(State {
            bridge,
            error: RefCell::default(),
            failure: RefCell::default(),
            #[cfg(any(feature = "network", feature = "intl"))]
            text: RefCell::default(),
        });
        let host = Box::new(Host {
            context: std::ptr::from_ref::<State>(&state).cast_mut().cast(),
            stopped: std::ptr::from_ref(stopped),
            calls: if cfg!(feature = "linked") { std::ptr::null() } else { &CALLS },
        });
        let instance = unsafe { (program.create)(&*host, entry as u32) };
        ensure!(!instance.is_null(), "there is no memory to run the compiled app");
        // Built before starting, so a failed start still stops the instance.
        interrupt.set(Some(Running(program, instance)));
        let engine = Self { program, instance, _host: host, state, interrupt };
        engine.check(unsafe { (program.start)(instance) })?;
        Ok(engine)
    }

    fn check(&self, status: i32) -> Result<i32> {
        if status != FAILED {
            return Ok(status);
        }
        let reason = self.state.failure.borrow_mut().take();
        Err(Error::new(reason.unwrap_or_else(|| "compiled app failed without a reason".into())))
    }
}

impl Drop for Compiled {
    fn drop(&mut self) {
        self.interrupt.set(None);
        unsafe { (self.program.stop)(self.instance) }
    }
}

impl Engine for Compiled {
    fn run_jobs(&mut self, limit: u32, _stopped: &AtomicBool) -> Result<bool> {
        Ok(self.check(unsafe { (self.program.run_jobs)(self.instance, limit) })? == PENDING)
    }

    fn receive(&mut self, message: Vec<u8>, bytes: Option<Vec<u8>>) -> Result<()> {
        let bytes = bytes.as_deref().map(borrow);
        let bytes = bytes.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        self.check(unsafe { (self.program.receive)(self.instance, borrow(&message), bytes) })?;
        Ok(())
    }

    fn resolve(&mut self, result: NativeResult) -> Result<()> {
        let [value, kind, message] = [&result.value, &result.kind, &result.message]
            .map(|field| field.as_ref().map(|field| borrow(field.as_bytes())));
        let pointer = |field: &Option<Bytes>| field.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        self.check(unsafe {
            (self.program.resolve)(
                self.instance,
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
        self.check(unsafe { (self.program.fire_timer)(self.instance, id) })?;
        Ok(())
    }

    fn collect(&mut self) -> bool {
        unsafe { (self.program.collect)(self.instance) };
        // Collection can queue finalisers, and only running jobs tells.
        true
    }

    fn idle(&mut self) -> Option<Duration> {
        u64::try_from(unsafe { (self.program.idle)(self.instance) }).ok().map(Duration::from_millis)
    }

    #[cfg(all(debug_assertions, feature = "quickjs"))]
    fn evaluate_development(&mut self, _source: String) -> Result<()> {
        Err(Error::new("development evaluation is unavailable for compiled apps"))
    }
}

fn borrow(bytes: &[u8]) -> Bytes {
    Bytes { data: bytes.as_ptr(), length: bytes.len() }
}

/// For programs in a library of their own.
static CALLS: HostCalls = HostCalls {
    error: ink_host_error,
    fail: ink_host_fail,
    commit: ink_host_commit,
    post: ink_host_post,
    post_bytes: ink_host_post_bytes,
    next_id: ink_host_next_id,
    schedule: ink_host_schedule,
    cancel: ink_host_cancel,
    now: ink_host_now,
    url: ink_host_url,
    intl: ink_host_intl,
    locale: ink_host_locale,
    collator: ink_host_collator,
    compare: ink_host_compare,
};

// The host calls. Each `context` is the `State` of a live `Compiled`. A program linked with the
// runtime finds them by name.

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

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_error(context: *mut c_void) -> Bytes {
    borrow(unsafe { state(context) }.error.borrow().as_bytes())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_fail(context: *mut c_void, message: Bytes) {
    let message = String::from_utf8_lossy(unsafe { slice(message) }).into_owned();
    *unsafe { state(context) }.failure.borrow_mut() = Some(message);
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_commit(context: *mut c_void, operations: Bytes) -> i32 {
    let state = unsafe { state(context) };
    let result = state.bridge.ensure_commits_open().and_then(|()| {
        let (commit, bytes) = commit::decode(unsafe { slice(operations) })?;
        state.bridge.commit(commit, bytes)
    });
    status(state, result)
}

/// The value a program wrote, unless it is too large to read.
fn message(bytes: &[u8]) -> Result<Value, Thrown> {
    commit::check_size(bytes.len())?;
    ink_protocol::decode(bytes).map_err(commit::refused)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_post(context: *mut c_void, value: Bytes) -> i32 {
    let state = unsafe { state(context) };
    let bytes = unsafe { slice(value) };
    let result = message(bytes).and_then(|value| state.bridge.post(value, bytes.len()));
    status(state, result)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_post_bytes(context: *mut c_void, value: Bytes, payload: Bytes) -> i32 {
    let state = unsafe { state(context) };
    let bytes = unsafe { slice(value) };
    let result = message(bytes)
        .and_then(|value| state.bridge.post_bytes(value, bytes.len(), Some(unsafe { slice(payload) })));
    status(state, result)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_next_id(context: *mut c_void, id: *mut f64) -> i32 {
    let state = unsafe { state(context) };
    let result = state.bridge.next_id().map(|next| unsafe { *id = next });
    status(state, result)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_schedule(context: *mut c_void, id: u32, delay: u32) {
    unsafe { state(context) }.bridge.schedule(id, delay);
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_cancel(context: *mut c_void, id: u32) {
    unsafe { state(context) }.bridge.cancel(id);
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_now(context: *mut c_void) -> f64 {
    unsafe { state(context) }.bridge.now()
}

/// Null data for no result.
fn answer(_context: *mut c_void, result: Option<String>) -> Bytes {
    #[cfg(any(feature = "network", feature = "intl"))]
    if let Some(result) = result {
        let mut text = unsafe { state(_context) }.text.borrow_mut();
        *text = result;
        return borrow(text.as_bytes());
    }
    #[cfg(not(any(feature = "network", feature = "intl")))]
    let _ = result;
    Bytes { data: std::ptr::null(), length: 0 }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_url(context: *mut c_void, operation: u32, input: Bytes, base: *const Bytes) -> Bytes {
    #[cfg(feature = "network")]
    let href = (|| {
        let input = unsafe { text(input) }.ok()?;
        let base = unsafe { base.as_ref() }.map(|&base| unsafe { text(base) }).transpose().ok()?;
        crate::url::url(operation, input, base)
    })();
    #[cfg(not(feature = "network"))]
    let href = { let _ = (operation, input, base); None };
    answer(context, href)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_intl(context: *mut c_void, operation: u32, request: Bytes, value: *const Bytes) -> Bytes {
    #[cfg(feature = "intl")]
    let result = (|| crate::intl::intl(operation, unsafe { text(request) }.ok()?, unsafe { text(*value) }.ok()?))();
    #[cfg(not(feature = "intl"))]
    let result = { let _ = (operation, request, value); None };
    answer(context, result)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_locale(_context: *mut c_void, question: u32, tag: Bytes) -> Bytes {
    thread_local!(static ANSWER: RefCell<String> = const { RefCell::new(String::new()) });
    match unsafe { text(tag) }.ok().and_then(|tag| collation::ask(question, tag)) {
        Some(answer) => ANSWER.with_borrow_mut(|result| {
            *result = answer;
            borrow(result.as_bytes())
        }),
        None => Bytes { data: std::ptr::null(), length: 0 },
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_collator(_context: *mut c_void, tag: Bytes) -> u32 {
    collation::open(unsafe { text(tag) }.unwrap_or_default())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ink_host_compare(
    _context: *mut c_void,
    collator: u32,
    a: *const program::Text,
    b: *const program::Text,
) -> i32 {
    let [a, b] = [a, b].map(|text| unsafe {
        let program::Text { units, length, wide } = *text;
        if wide {
            collation::Text::Wide(std::slice::from_raw_parts(units.cast(), length))
        } else {
            collation::Text::Latin1(std::slice::from_raw_parts(units.cast(), length))
        }
    });
    collation::compare(collator, a, b) as i32
}
