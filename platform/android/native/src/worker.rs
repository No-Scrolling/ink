use std::{
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use ink_error::Context as _;
use ink_runtime::{AppRuntime, Event, Script};
use crate::java::{Env, JByteArray, JClass, JObject, JString, jboolean, jlong};
use ink_protocol::{Value, json};

use super::{ANDROID_LOG_ERROR, android_log};

#[cfg(feature = "compiled")]
unsafe extern "C" {
    // The app's bundles, which the app crate's build script links into this library.
    static ink_program_app: ink_runtime::Program;
}

struct Worker {
    runtime: AppRuntime,
    events: Mutex<ink_runtime::EventReceiver>,
}

#[derive(Default)]
struct Workers {
    next_id: jlong,
    active: ink_protocol::SmallMap<jlong, Arc<Worker>>,
}

fn workers() -> &'static Mutex<Workers> {
    static WORKERS: OnceLock<Mutex<Workers>> = OnceLock::new();
    WORKERS.get_or_init(Mutex::default)
}

fn worker(handle: jlong) -> Option<Arc<Worker>> {
    workers().lock().ok()?.active.get(&handle).cloned()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeStart(
    env: Env<'_>,
    _class: JClass<'_>,
    bundle: JByteArray<'_>,
    assets: JObject<'_>,
    store_path: JString<'_>,
    files_path: JString<'_>,
) -> jlong {
    #[cfg(feature = "network")]
    super::idna::install(env);
    #[cfg(feature = "intl")]
    super::intl::install(env);
    // A compiled release passes no bundle: its worker is linked into this library.
    let Some((bundle, assets, host)) = (|| {
        let assets = super::assets::BundleAssets::new(env, assets)?;
        #[cfg(any(feature = "store", feature = "crypto"))]
        let host = Some(super::data::host(env, &assets, env.read_string(store_path)?, env.read_string(files_path)?)?);
        #[cfg(not(any(feature = "store", feature = "crypto")))]
        let host = { let _ = (store_path, files_path); None };
        let bundle = if bundle.is_null() { None } else { Some(env.read_bytes(bundle)?) };
        Some((bundle, assets, host))
    })() else {
        android_log(ANDROID_LOG_ERROR, "could not read the worker's Java objects");
        return 0;
    };
    #[cfg(feature = "compiled")]
    let (script, load_web) = {
        let _ = (bundle, assets);
        // The app may declare background work but have no worker entry.
        let program = unsafe { &ink_program_app };
        let script = program.has(ink_runtime::Entry::Worker).then_some(Script::Compiled(program, ink_runtime::Entry::Worker));
        (script.context("this app has no background worker"), None::<fn() -> ink_error::Result<Script>>)
    };
    #[cfg(not(feature = "compiled"))]
    let (script, load_web) = (
        bundle.context("no worker bundle").and_then(|bundle| {
            String::from_utf8(bundle).map(Script::Source).map_err(|_| ink_error::error!("the worker bundle is not UTF-8"))
        }),
        Some(move || assets.script("ink-assets/ink-web")),
    );
    let script = match script {
        Ok(script) => script,
        Err(error) => {
            android_log(ANDROID_LOG_ERROR, &format!("Could not read worker: {error:#}"));
            return 0;
        }
    };
    let Ok(mut workers) = workers().lock() else {
        return 0;
    };
    if workers.active.len() >= 8 || workers.next_id == jlong::MAX {
        return 0;
    }
    match AppRuntime::spawn_script(script, || {}, load_web, host) {
        Ok((runtime, events)) => {
            workers.next_id += 1;
            let id = workers.next_id;
            workers.active.insert(
                id,
                Arc::new(Worker {
                    runtime,
                    events: Mutex::new(events),
                }),
            );
            id
        }
        Err(error) => {
            android_log(
                ANDROID_LOG_ERROR,
                &format!("Could not start worker: {error:#}"),
            );
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeHasProgramWorker(
    _env: Env<'_>,
    _class: JClass<'_>,
) -> jboolean {
    #[cfg(feature = "compiled")]
    let worker = unsafe { &ink_program_app }.has(ink_runtime::Entry::Worker);
    #[cfg(not(feature = "compiled"))]
    let worker = false;
    worker as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeReceive(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    message: JString<'_>,
) -> jboolean {
    let Some(message) = super::javascript::parse(&env.string(message)) else { return false as jboolean };
    worker(handle).is_some_and(|worker| worker.runtime.send(message).is_ok()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeNext<'local>(
    env: Env<'local>,
    _class: JClass<'local>,
    handle: jlong,
    timeout_ms: jlong,
) -> JString<'local> {
    // A long timeout lets an idle runtime sleep; stopping it wakes this wait with `Stopped`.
    let timeout = Duration::from_millis(timeout_ms.clamp(1, 24 * 60 * 60 * 1000) as u64);
    let event = worker(handle).and_then(|worker| {
        worker.events.lock().ok()?.recv_timeout(timeout).ok()
    });
    let failed = |message: &str| {
        json::write(&Value::object([("type", "worker-error".into()), ("message", message.into())]))
    };
    let message = match event {
        Some(Event::Commit(_)) => failed("workers cannot render"),
        Some(Event::Message(message)) => json::write(&message),
        Some(Event::Error(message)) => failed(&message),
        Some(Event::Stopped) => json::write(&Value::object([("type", "worker-stopped".into())])),
        Some(Event::Ready) | None => String::new(),
    };
    env.new_string(message)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeStop(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    let worker = workers()
        .lock()
        .ok()
        .and_then(|mut workers| workers.active.remove(&handle));
    if let Some(worker) = &worker {
        worker.runtime.stop();
    }
    drop(worker);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeTakeJavaScriptBytes<'local>(
    env: Env<'local>, _class: JClass<'local>, handle: jlong, id: jlong,
) -> JByteArray<'local> {
    let bytes = worker(handle).and_then(|worker| worker.runtime.take_bytes(id as u64));
    match bytes {
        Some(bytes) => env.byte_array(&bytes),
        None => JByteArray::default(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeJavaScriptReceiveBytes(
    env: Env<'_>, _class: JClass<'_>, handle: jlong, message: JString<'_>, bytes: JByteArray<'_>,
) -> jboolean {
    let (Some(message), bytes) = (super::javascript::parse(&env.string(message)), env.bytes(bytes)) else { return false as jboolean };
    (worker(handle).is_some_and(|worker| worker.runtime.send_bytes(message, bytes).is_ok())) as jboolean
}
