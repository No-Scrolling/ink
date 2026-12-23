#[cfg(target_os = "android")]
pub mod cpu_affinity;
mod binary;
mod bridge;
mod commit;
mod compiled;
mod host;
#[cfg(feature = "network")]
mod idna;
#[cfg(feature = "network")]
mod url;
mod program;
mod jobs;
mod queue;
#[cfg(feature = "quickjs")]
mod quickjs;
mod script;
/// Receives runtime events and rearms wake notifications when the queue empties.
/// Nonblocking consumers must drain to empty or request a drain continuation.
pub struct EventReceiver {
    inner: queue::Receiver<Event>,
    wake_pending: Arc<AtomicBool>,
}

impl EventReceiver {
    pub fn recv(&self) -> std::result::Result<Event, std::sync::mpsc::RecvError> {
        self.wake_pending.store(false, Ordering::Release);
        self.inner.recv()
    }

    pub fn recv_timeout(&self, timeout: Duration) -> std::result::Result<Event, RecvTimeoutError> {
        self.wake_pending.store(false, Ordering::Release);
        self.inner.recv_timeout(timeout)
    }

    pub fn try_recv(&self) -> std::result::Result<Event, std::sync::mpsc::TryRecvError> {
        match self.inner.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                // Rearm before checking again: an enqueue racing with the first
                // empty check is either observed here or schedules another wake.
                self.wake_pending.store(false, Ordering::Release);
                self.inner.try_recv()
            }
            result => result,
        }
    }
}
pub use host::{NativeCall, NativeHost, NativeSession, Responder};
#[cfg(all(target_os = "android", feature = "network"))]
pub use idna::set_idna;
pub use jobs::Jobs;
pub use program::{Entry, Program};
#[cfg(feature = "quickjs")]
pub use quickjs::bytecode::compile;
pub use script::Script;
pub use ink_protocol::Value;

use std::{
    collections::BTreeSet,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{RecvTimeoutError, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use ink_error::{Context as _, Error, Result, error};

use bridge::Bridge;

const CHANNEL_CAPACITY: usize = 256;
const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
type WebLoader = Box<dyn Fn() -> Result<Script> + Send>;

pub enum Event {
    Ready,
    Message(Value),
    Commit(ink_protocol::ReactCommit),
    Error(String),
    Stopped,
}

pub(crate) enum Command {
    #[cfg(all(debug_assertions, feature = "quickjs"))]
    EvaluateDevelopment(String),
    /// A value in its binary form, and bytes that go with it.
    Message(Vec<u8>, Option<Vec<u8>>),
    NativeResult(host::NativeResult),
    LatestMessage(u64),
    Stop,
}

pub struct AppRuntime {
    interrupt: compiled::Interrupt,
    commands: queue::Sender<Command>,
    stopped: Arc<AtomicBool>,
    delivery_failed: Arc<Mutex<Option<String>>>,
    latest_messages: Arc<Mutex<ink_protocol::SmallMap<u64, queue::Retained<Vec<u8>>>>>,
    thread: Option<JoinHandle<()>>,
    binary: binary::Buffers,
    budget: Arc<queue::Budget>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl AppRuntime {
    pub fn spawn(source: String) -> Result<(Self, EventReceiver)> {
        Self::spawn_with_waker(source, || {})
    }

    pub fn spawn_with_waker(
        source: String,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<(Self, EventReceiver)> {
        Self::spawn_with_options(source.into(), wake, None, None)
    }

    pub fn spawn_with_web_loader(
        source: String,
        wake: impl Fn() + Send + Sync + 'static,
        load_web: impl Fn() -> Result<String> + Send + 'static,
    ) -> Result<(Self, EventReceiver)> {
        Self::spawn_script(source.into(), wake, Some(move || load_web().map(Script::from)), None)
    }

    /// Start a runtime from source or bytecode, with an optional loader for the lazy web runtime
    /// and Rust native modules that answer calls before they reach the platform.
    pub fn spawn_script<L: Fn() -> Result<Script> + Send + 'static>(
        script: Script,
        wake: impl Fn() + Send + Sync + 'static,
        load_web: Option<L>,
        host: Option<Arc<dyn NativeHost>>,
    ) -> Result<(Self, EventReceiver)> {
        Self::spawn_with_options(script, wake, load_web.map(|load| Box::new(load) as WebLoader), host)
    }

    fn spawn_with_options(
        source: Script,
        wake: impl Fn() + Send + Sync + 'static,
        load_web: Option<WebLoader>,
        host: Option<Arc<dyn NativeHost>>,
    ) -> Result<(Self, EventReceiver)> {
        let budget = Arc::new(queue::Budget::default());
        let (commands, incoming) = queue::channel(CHANNEL_CAPACITY, budget.clone());
        let (outgoing, events) = queue::channel(CHANNEL_CAPACITY, budget.clone());
        let wake_pending = Arc::new(AtomicBool::new(false));
        let events = EventReceiver { inner: events, wake_pending: wake_pending.clone() };
        let outgoing = EventSink {
            sender: outgoing,
            wake: Arc::new(wake),
            wake_pending,
        };
        let wake = outgoing.wake.clone();
        let stopped = Arc::new(AtomicBool::new(false));
        let cancelled = stopped.clone();
        let interrupt = compiled::Interrupt::default();
        let running = interrupt.clone();
        let delivery_failed = Arc::new(Mutex::new(None));
        let failure = delivery_failed.clone();
        let latest_messages = Arc::new(Mutex::new(ink_protocol::SmallMap::new()));
        let pending_messages = latest_messages.clone();
        let binary = binary::Buffers::default();
        let binary_runtime = binary.clone();
        let responder = host.map(|host| (host, Responder::new(commands.clone(), stopped.clone(), delivery_failed.clone())));
        let thread = thread::Builder::new()
            .name("ink-js".into())
            .stack_size(2 * 1024 * 1024)
            .spawn(move || {
                let result = run(
                    source,
                    incoming,
                    outgoing.clone(),
                    cancelled.clone(),
                    failure,
                    pending_messages.clone(),
                    load_web,
                    binary_runtime,
                    responder,
                    running,
                );
                pending_messages.lock().unwrap().clear();
                if let Err(error) = result {
                    outgoing.send_terminal(Event::Error(format!("{error:#}")), &cancelled);
                }
                cancelled.store(true, Ordering::Release);
                let _ = outgoing.try_send(Event::Stopped);
            })
            .context("could not start the JavaScript thread")?;
        Ok((
            Self {
                interrupt,
                commands,
                stopped,
                delivery_failed,
                latest_messages,
                thread: Some(thread),
                binary,
                budget,
                wake,
            },
            events,
        ))
    }

    pub fn send(&self, message: impl Into<Value>) -> Result<()> {
        let message = self.encode(message.into())?;
        self.enqueue(Command::Message(message, None))
    }

    pub fn send_bytes(&self, message: impl Into<Value>, bytes: Vec<u8>) -> Result<()> {
        ink_error::ensure!(bytes.len() <= binary::MAX_BYTES, "native binary result is too large");
        let message = self.encode(message.into())?;
        self.enqueue(Command::Message(message, Some(bytes)))
    }

    pub fn take_bytes(&self, id: u64) -> Option<Vec<u8>> { self.binary.take(id) }

    /// Replace an undelivered message for this key, keeping a single queue entry.
    pub fn send_latest(&self, key: u64, message: impl Into<Value>) -> Result<()> {
        let message = self.encode(message.into())?;
        let mut pending = self.latest_messages.lock().map_err(|_| error!("JavaScript message queue is unavailable"))?;
        if let Some(previous) = pending.get_mut(&key) {
            let bytes = message.len();
            return previous.replace(message, bytes).map_err(|_| error!("JavaScript message byte budget is full"));
        }
        let bytes = message.len();
        let message = self.budget.retain(message, bytes).map_err(|_| error!("JavaScript message byte budget is full"))?;
        self.enqueue(Command::LatestMessage(key))?;
        pending.insert(key, message);
        Ok(())
    }

    fn encode(&self, message: Value) -> Result<Vec<u8>> {
        let message = ink_protocol::encode(&message);
        ink_error::ensure!(message.len() <= MAX_MESSAGE_BYTES, "native message exceeds {MAX_MESSAGE_BYTES} bytes");
        ink_error::ensure!(!self.stopped.load(Ordering::Acquire), "JavaScript runtime is closed");
        Ok(message)
    }

    fn enqueue(&self, command: Command) -> Result<()> {
        let bytes = match &command {
            Command::Message(message, bytes) => message.len() + bytes.as_ref().map_or(0, Vec::len),
            #[cfg(all(debug_assertions, feature = "quickjs"))]
            Command::EvaluateDevelopment(source) => source.len(),
            _ => 16,
        };
        self.commands
            .try_send(command, bytes)
            .map_err(|error| match error {
                TrySendError::Full(_) => {
                    let message = "JavaScript message queue is full; reload the runtime";
                    if let Ok(mut failure) = self.delivery_failed.lock() {
                        *failure = Some(message.into());
                    }
                    Error::new(message)
                }

                TrySendError::Disconnected(_) => error!("JavaScript runtime is closed"),
            })
    }

    /// Queue a source update in a development build. Release builds and builds without QuickJS
    /// return an error.
    pub fn evaluate_development(&self, source: String) -> Result<()> {
        #[cfg(not(feature = "quickjs"))]
        {
            let _ = source;
            Err(error!("development evaluation is unavailable without QuickJS"))
        }
        #[cfg(all(feature = "quickjs", not(debug_assertions)))]
        {
            let _ = source;
            Err(error!("development evaluation is unavailable in release runtimes; rebuild the app with precompiled Ink bytecode"))
        }
        #[cfg(all(feature = "quickjs", debug_assertions))]
        {
            if source.len() > 16 * 1024 * 1024 {
                return Err(error!("development update exceeds 16 MiB"));
            }
            self.enqueue(Command::EvaluateDevelopment(source))
        }
    }

    pub fn request_drain(&self) { (self.wake)(); }
    pub fn queue_metrics(&self) -> (usize, usize) { self.budget.metrics() }

    pub fn stop(&self) {
        // Compiled programs order their own load of this against the interrupt.
        self.stopped.store(true, Ordering::SeqCst);
        self.interrupt.interrupt();
        let _ = self.commands.try_send(Command::Stop, 0);
    }
}

impl Drop for AppRuntime {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Clone)]
pub(crate) struct EventSink {
    sender: queue::Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
    wake_pending: Arc<AtomicBool>,
}

impl EventSink {
    fn send_terminal(&self, mut event: Event, stopped: &AtomicBool) {
        if let Event::Error(message) = &mut event
            && message.len() > MAX_MESSAGE_BYTES
        {
            let suffix = "\n[error truncated]";
            let end = message.floor_char_boundary(MAX_MESSAGE_BYTES - suffix.len());
            *message = format!("{}{suffix}", &message[..end]);
        }
        loop {
            match self.try_send(event) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(returned)) => {
                    if stopped.load(Ordering::Acquire) {
                        return;
                    }
                    event = returned;
                    thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }

    fn try_send(&self, event: Event) -> std::result::Result<(), TrySendError<Event>> {
        let bytes = match &event { Event::Error(value) => value.len(), _ => 16 };
        self.try_send_sized(event, bytes)
    }

    fn try_send_sized(&self, event: Event, bytes: usize) -> std::result::Result<(), TrySendError<Event>> {
        let result = self.sender.try_send(event, bytes);
        if result.is_ok() && !self.wake_pending.swap(true, Ordering::AcqRel) {
            (self.wake)();
        }
        result
    }
}

#[derive(Default)]
pub(crate) struct TimerQueue {
    deadlines: BTreeSet<(Instant, u32)>,
    by_id: ink_protocol::SmallMap<u32, Instant>,
}

impl TimerQueue {
    fn insert(&mut self, id: u32, deadline: Instant) {
        self.remove(id);
        self.by_id.insert(id, deadline);
        self.deadlines.insert((deadline, id));
    }

    fn remove(&mut self, id: u32) {
        if let Some(deadline) = self.by_id.remove(&id) { self.deadlines.remove(&(deadline, id)); }
    }

    fn next(&self) -> Option<Instant> { self.deadlines.first().map(|&(deadline, _)| deadline) }

    fn pop_due(&mut self, now: Instant) -> Option<u32> {
        let &(deadline, id) = self.deadlines.first()?;
        if deadline > now { return None; }
        self.remove(id);
        Some(id)
    }
}

/// The JavaScript side of a runtime. Every call happens on the `ink-js` thread.
pub(crate) trait Engine {
    /// Run at most `limit` promise jobs and return whether more are pending. Fails once the queue
    /// is empty if a rejection was never handled.
    fn run_jobs(&mut self, limit: u32, stopped: &AtomicBool) -> Result<bool>;
    fn receive(&mut self, message: Vec<u8>, bytes: Option<Vec<u8>>) -> Result<()>;
    fn resolve(&mut self, result: host::NativeResult) -> Result<()>;
    fn fire_timer(&mut self, id: u32) -> Result<()>;
    /// Collect garbage and release memory. Returns whether jobs may be pending.
    fn collect(&mut self) -> bool;
    /// Do any housekeeping that is due and return how long until there may be more.
    fn idle(&mut self) -> Option<Duration> {
        None
    }
    #[cfg(all(debug_assertions, feature = "quickjs"))]
    fn evaluate_development(&mut self, source: String) -> Result<()>;
}

fn start(
    mut script: Script,
    bridge: Rc<Bridge>,
    stopped: &Arc<AtomicBool>,
    load_web: Option<WebLoader>,
    interrupt: compiled::Interrupt,
) -> Result<Box<dyn Engine>> {
    while let Script::Load(load) = script {
        script = load()?;
    }
    if let Script::Compiled(program, entry) = script {
        return Ok(Box::new(compiled::Compiled::start(program, entry, bridge, stopped, interrupt)?));
    }
    #[cfg(feature = "quickjs")]
    {
        let engine = quickjs::QuickJs::start(script, bridge, stopped.clone(), load_web)?;
        Ok(Box::new(engine))
    }
    #[cfg(not(feature = "quickjs"))]
    {
        let _ = load_web;
        Err(error!("this runtime was built without QuickJS and only runs compiled apps"))
    }
}

fn run(
    source: Script,
    commands: queue::Receiver<Command>,
    events: EventSink,
    stopped: Arc<AtomicBool>,
    delivery_failed: Arc<Mutex<Option<String>>>,
    latest_messages: Arc<Mutex<ink_protocol::SmallMap<u64, queue::Retained<Vec<u8>>>>>,
    load_web: Option<WebLoader>,
    binary: binary::Buffers,
    host: Option<(Arc<dyn NativeHost>, Responder)>,
    interrupt: compiled::Interrupt,
) -> Result<()> {
    #[cfg(target_os = "android")]
    let mut work_affinity = cpu_affinity::prefer_performance();
    let requests = host.map(|(host, responder)| host::Requests::new(host, responder));
    let bridge = Rc::new(Bridge::new(events.clone(), binary, requests));
    let mut engine = start(source, bridge.clone(), &stopped, load_web, interrupt)?;
    events
        .try_send(Event::Ready)
        .map_err(|_| error!("native event queue is unavailable"))?;

    // Reclaim temporary startup allocations once the initial render has settled.
    let mut startup_collection = Some(Instant::now() + Duration::from_secs(1));
    while !stopped.load(Ordering::Acquire) {
        if let Some(requests) = &bridge.requests { requests.expire(); }
        if let Ok(mut failure) = delivery_failed.lock()
            && let Some(message) = failure.take()
        {
            return Err(Error::new(message));
        }
        if bridge.commit_failed() {
            return Err(error!("Native commit queue is full; reload the runtime"));
        }
        // Bound each drain so messages and shutdown cannot be starved by promise chains.
        let mut pending = engine.run_jobs(256, &stopped)?;
        if stopped.load(Ordering::Acquire) {
            return Ok(());
        }
        #[cfg(target_os = "android")]
        if !pending {
            work_affinity = None;
        }
        if bridge.commit_failed() {
            return Err(error!("Native commit queue is full; reload the runtime"));
        }
        if !pending && startup_collection.is_some_and(|deadline| Instant::now() >= deadline) {
            pending = engine.collect();
            startup_collection = None;
        }
        let wait = if pending {
            Some(Duration::ZERO)
        } else {
            let idle = engine.idle();
            let deadlines = [
                bridge.timers.borrow().next(),
                startup_collection,
                bridge.requests.as_ref().and_then(|requests| requests.next_deadline()),
            ];
            let now = Instant::now();
            deadlines
                .into_iter()
                .flatten()
                .map(|deadline| deadline.saturating_duration_since(now))
                .chain(idle)
                .min()
        };
        let command = match wait {
            Some(wait) => commands.recv_timeout(wait),
            None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let message = match command {
            #[cfg(all(debug_assertions, feature = "quickjs"))]
            Ok(Command::EvaluateDevelopment(source)) => {
                engine.evaluate_development(source)?;
                None
            }
            Ok(command @ (Command::Message(..) | Command::NativeResult(..))) => Some(command),
            Ok(Command::LatestMessage(key)) => Some(latest_messages.lock()
                .map_err(|_| error!("JavaScript message queue is unavailable"))?
                .remove(&key).context("missing latest JavaScript message")?.take()).map(|message| Command::Message(message, None)),
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => None,
        };
        if let Some(message) = message {
            #[cfg(target_os = "android")]
            if work_affinity.is_none() {
                work_affinity = cpu_affinity::prefer_performance();
            }
            match message {
                Command::NativeResult(result) => engine.resolve(result)?,
                Command::Message(message, bytes) => engine.receive(message, bytes)?,
                _ => unreachable!(),
            }
        }
        if !stopped.load(Ordering::Acquire) {
            let now = Instant::now();
            let due = bridge.timers.borrow_mut().pop_due(now);
            if let Some(id) = due {
                #[cfg(target_os = "android")]
                if work_affinity.is_none() {
                    work_affinity = cpu_affinity::prefer_performance();
                }
                engine.fire_timer(id)?;
            }
        }
    }
    Ok(())
}
