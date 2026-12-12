use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use ink_runtime::{AppRuntime, Event};
use jni::{
    EnvUnowned,
    objects::{JByteArray, JClass, JObject, JString},
    sys::{jboolean, jlong},
};
use serde_json::json;

use super::{ANDROID_LOG_ERROR, android_log};

struct Worker {
    runtime: AppRuntime,
    events: Mutex<ink_runtime::EventReceiver>,
}

#[derive(Default)]
struct Workers {
    next_id: jlong,
    active: HashMap<jlong, Arc<Worker>>,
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
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    bundle: JByteArray<'_>,
    assets: JObject<'_>,
    store_path: JString<'_>,
    files_path: JString<'_>,
) -> jlong {
    let Some((bundle, assets, host, collections)) = env
        .with_env(|env| -> jni::errors::Result<_> {
            let assets = super::assets::BundleAssets::new(env, &assets)?;
            let development = cfg!(debug_assertions)
                .then(|| files_path.try_to_string(env)).transpose()?
                .map(|files| std::path::Path::new(&files).join("ink-dev"));
            let collections = assets.collection_loader(development);
            #[cfg(any(feature = "store", feature = "crypto"))]
            let host = Some(super::data::host(env, &assets, store_path.try_to_string(env)?, files_path.try_to_string(env)?)?);
            #[cfg(not(any(feature = "store", feature = "crypto")))]
            let host = { let _ = (store_path, files_path); None };
            Ok(Some((
                env.convert_byte_array(&bundle)?,
                assets,
                host,
                collections,
            )))
        })
        .resolve::<jni::errors::LogErrorAndDefault>()
    else {
        return 0;
    };
    let script = match ink_runtime::Script::from_bytes(bundle) {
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
    match AppRuntime::spawn_bundle(
        script,
        || {},
        Some(Box::new(move || assets.script("ink-assets/ink-web"))),
        host,
        None,
        Some(collections),
    ) {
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
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeReceive(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    message: JString<'_>,
) -> jboolean {
    let message = env
        .with_env(|env| message.try_to_string(env))
        .resolve::<jni::errors::LogErrorAndDefault>();
    worker(handle).is_some_and(|worker| worker.runtime.send(message).is_ok()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeNext<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JString<'local> {
    let event = worker(handle).and_then(|worker| {
        worker
            .events
            .lock()
            .ok()?
            .recv_timeout(Duration::from_secs(1))
            .ok()
    });
    let message = match event {
        Some(Event::Commit(_)) => json!({ "type": "worker-error", "message": "workers cannot render" }).to_string(),
        Some(Event::Message(message)) => message,
        Some(Event::Error(message)) => {
            json!({ "type": "worker-error", "message": message }).to_string()
        }
        Some(Event::Stopped) => json!({ "type": "worker-stopped" }).to_string(),
        Some(Event::Ready) | None => String::new(),
    };
    env.with_env(|env| env.new_string(message))
        .resolve::<jni::errors::LogErrorAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeStop(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    let worker = workers()
        .lock()
        .ok()
        .and_then(|mut workers| workers.active.remove(&handle));
    drop(worker);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeTakeJavaScriptBytes<'local>(
    mut env: EnvUnowned<'local>, _class: JClass<'local>, handle: jlong, id: jlong,
) -> JByteArray<'local> {
    let bytes = worker(handle).and_then(|worker| worker.runtime.take_bytes(id as u64));
    match bytes {
        Some(bytes) => env.with_env(|env| env.byte_array_from_slice(&bytes)).resolve::<jni::errors::LogErrorAndDefault>(),
        None => JByteArray::default(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkWorker_nativeJavaScriptReceiveBytes(
    mut env: EnvUnowned<'_>, _class: JClass<'_>, handle: jlong, message: JString<'_>, bytes: JByteArray<'_>,
) -> jboolean {
    let (message, bytes) = env.with_env(|env| -> jni::errors::Result<_> {
        Ok((message.try_to_string(env)?, env.convert_byte_array(&bytes)?))
    }).resolve::<jni::errors::LogErrorAndDefault>();
    (worker(handle).is_some_and(|worker| worker.runtime.send_bytes(message, bytes).is_ok())) as jboolean
}
