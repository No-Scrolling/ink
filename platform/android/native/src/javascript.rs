use anyhow::{Result, bail};
use std::time::{Duration, Instant};
#[cfg(feature = "audio")]
use ink_core::StateValue;
use ink_core::{Engine, InvalidCanvasPathStyle, ReactCommit, ReactTree, TextEdit};
use ink_runtime::{AppBundle, AppRuntime, Event, Script};
use jni::objects::{JByteArray, JClass, JObject, JObjectArray, JString};
use jni::sys::{jboolean, jlong};
use jni::EnvUnowned;
use serde::Deserialize;
use serde_json::value::RawValue;
#[cfg(any(feature = "audio", feature = "memory-diagnostics"))]
use serde_json::Value;

use super::{ANDROID_LOG_ERROR, ANDROID_LOG_INFO, android_log, engine};

jni::bind_java_type! {
    InkActivity => com.vandam.ink.InkJavaScriptHost,
    methods {
        fn on_javascript_ready {
            sig = (),
            name = "onJavaScriptReady",
        },
    },
}

pub(super) struct ScriptRuntime {
    runtime: AppRuntime,
    events: ink_runtime::EventReceiver,
    tree: ReactTree,
    calls: Vec<PlatformCall>,
    #[cfg(feature = "presentation-timing")]
    first_commit_applied: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JavaScriptMessage<'a> {
    r#type: String,
    colour_scheme: Option<String>,
    level: Option<String>,
    message: Option<String>,
    #[serde(borrow)]
    payload: Option<&'a RawValue>,
}

/// A call for the platform: its envelope without the payload, and the payload's JSON text.
struct PlatformCall {
    envelope: String,
    payload: String,
}

impl PlatformCall {
    // The payload is cut out of the message text, so the platform reads it once.
    fn new(message: &str, payload: Option<&RawValue>) -> Self {
        let Some(payload) = payload else {
            return Self { envelope: message.to_owned(), payload: "null".to_owned() };
        };
        let text = payload.get();
        let start = text.as_ptr() as usize - message.as_ptr() as usize;
        let end = start + text.len();
        Self {
            envelope: format!("{}null{}", &message[..start], &message[end..]),
            payload: text.to_owned(),
        }
    }
}

impl ScriptRuntime {
    #[cfg(feature = "memory-diagnostics")]
    pub(super) fn memory_diagnostics(&self) -> Value {
        let mut value = self.tree.memory_diagnostics();
        let (bytes, high_water) = self.runtime.queue_metrics();
        if let Some(fields) = value.as_object_mut() {
            fields.insert("queuePayloadBytes".into(), Value::from(bytes));
            fields.insert("queuePayloadHighWaterBytes".into(), Value::from(high_water));
        }
        value
    }

    #[cfg(feature = "audio")]
    pub(super) fn notify_controller(&self, id: u64, value: Value) -> Result<()> {
        self.send(
            serde_json::json!({ "type": "controller", "id": id, "value": value })
                .to_string(),
        )
    }

    pub(super) fn send(&self, message: String) -> Result<()> {
        self.runtime.send(self.tree.route_native_message(message)?)
    }

    pub(super) fn notify_inputs(&mut self, engine: &mut Engine) -> Result<()> {
        if cfg!(feature = "text-input") {
            for event in self.tree.input_events(engine) {
                self.send(event.to_string())?;
            }
        }
        self.notify_viewports(engine)
    }

    pub(super) fn scroll_pending(&self, engine: &Engine) -> bool {
        self.tree.scroll_pending(engine)
    }

    fn notify_viewports(&mut self, engine: &mut Engine) -> Result<()> {
        for event in self.tree.viewport_events(engine)? {
            if event["name"] == "onWindow" {
                let id = event["id"].as_u64().expect("viewport event has a list ID");
                self.runtime.send_latest(id, event.to_string())?;
            } else {
                self.runtime.send(event.to_string())?;
            }
        }
        Ok(())
    }

    pub(super) fn edit_text(&mut self, engine: &mut Engine, edit: TextEdit) -> Result<bool> {
        let submit = if edit == TextEdit::Submit {
            self.tree.submit_event(engine)
        } else {
            None
        };
        let changed = if submit.is_some() {
            false
        } else {
            engine.edit_text(edit)
        };
        self.notify_inputs(engine)?;
        if let Some(event) = submit {
            self.send(event.to_string())?;
        }
        Ok(changed)
    }

    fn apply(&mut self, commit: ReactCommit, engine: &mut Engine) -> Result<()> {
        #[cfg(feature = "bridge-timing")]
        android_log(
            ANDROID_LOG_INFO,
            &format!("ReactApply ns={}", super::benchmark_time_ns()),
        );
        self.tree.apply(commit, engine)?;
        #[cfg(feature = "presentation-timing")]
        if !self.first_commit_applied {
            ink_renderer_vulkan::startup_marker("first_commit_applied");
            self.first_commit_applied = true;
        }
        #[cfg(feature = "bridge-timing")]
        android_log(
            ANDROID_LOG_INFO,
            &format!(
                "ReactCommit scene={} ns={}",
                engine.scene().revision,
                super::benchmark_time_ns(),
            ),
        );
        Ok(())
    }

    fn drain(&mut self, engine: &mut Engine) -> Result<bool> {
        let mut changed = false;
        let started = Instant::now();
        for index in 0..64 {
            let Ok(event) = self.events.try_recv() else {
                break;
            };
            match event {
                Event::Ready => android_log(ANDROID_LOG_INFO, "JavaScript app ready"),
                Event::Stopped => {}
                Event::Error(message) => bail!(message),
                Event::Commit(commit) => {
                    #[cfg(feature = "bridge-timing")]
                    {
                        let now = super::benchmark_time_ns();
                        android_log(
                            ANDROID_LOG_INFO,
                            &format!("ReactDecode bytes=0 ns={now} end_ns={now}"),
                        );
                    }
                    match self.apply(commit, engine) {
                        Ok(()) => changed = true,
                        Err(error) if error.is::<InvalidCanvasPathStyle>() => {
                            android_log(ANDROID_LOG_ERROR, &format!("React commit rejected: {error:#}"));
                        }
                        Err(error) => return Err(error),
                    }
                }
                Event::Message(message) => {
                    let decoded: JavaScriptMessage = serde_json::from_str(&message)?;
                    match decoded.r#type.as_str() {
                        "call" | "cancel" => self.calls.push(PlatformCall::new(&message, decoded.payload)),
                        "appearance" => {
                            let light = match decoded.colour_scheme.as_deref() {
                                Some("light") => true,
                                Some("dark") => false,
                                _ => bail!("invalid colour scheme"),
                            };
                            changed |= engine.set_colour_scheme(light);
                        }
                        "log" => android_log(
                            if decoded.level.as_deref() == Some("error") {
                                ANDROID_LOG_ERROR
                            } else {
                                ANDROID_LOG_INFO
                            },
                            decoded.message.as_deref().unwrap_or(""),
                        ),
                        "error" => {
                            bail!("{}", decoded.message.as_deref().unwrap_or("React failed"))
                        }
                        _ => bail!("unknown JavaScript message"),
                    }
                }
            }
            if index == 63 || started.elapsed() >= Duration::from_millis(4) {
                self.runtime.request_drain();
                break;
            }
        }
        self.notify_viewports(engine)?;
        Ok(changed)
    }
}

#[cfg(feature = "audio")]
pub(super) fn state_json(value: StateValue) -> Value {
    match value {
        StateValue::Null => Value::Null,
        StateValue::Number(value) => Value::from(value),
        StateValue::Bool(value) => Value::Bool(value),
        StateValue::String(value) => Value::String(value),
        StateValue::List(values) => Value::Array(values.into_iter().map(state_json).collect()),
        StateValue::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, state_json(value)))
                .collect(),
        ),
    }
}

// Only the installed app can consume this slot. An overlay or a development
// generation may start first and uses its own bundle.
struct AppPrewarm {
    claimed: bool,
    ready: Option<(AppBundle, Option<ReactTree>)>,
}

static APP: parking_lot::Mutex<AppPrewarm> = parking_lot::Mutex::new(AppPrewarm { claimed: false, ready: None });

pub(super) fn prewarm_app(assets: super::assets::BundleAssets) {
    if APP.lock().claimed { return; }
    let _span = ink_renderer_vulkan::StartupSpan::new("app_assets");
    // Keep all IO and decoding outside the lock. A racing launch always has
    // the normal loader available, including its original error reporting.
    let Ok(script) = assets.script("app") else { return; };
    if APP.lock().claimed { return; }
    let Ok(bundle) = AppBundle::prepare(script) else { return; };
    // A launch during icon loading can already use the JavaScript thread.
    {
        let mut app = APP.lock();
        if app.claimed { return; }
        app.ready = Some((bundle, None));
    }
    let Ok(tree) = assets.read(c"ink-icons-v1.bin").and_then(|icons| ReactTree::with_icons(&icons)) else { return; };
    if let Some((_, icons)) = &mut APP.lock().ready { *icons = Some(tree); }
}

pub(super) fn take_prewarmed_app() -> Option<(AppBundle, Option<ReactTree>)> {
    let mut app = APP.lock();
    app.claimed = true;
    app.ready.take()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeStartJavaScript(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    source: JString<'_>,
    icons: JByteArray<'_>,
    assets: JObject<'_>,
    store_path: JString<'_>,
    files_path: JString<'_>,
    activity: JObject<'_>,
    bundle: JString<'_>,
) -> jboolean {
    let bundle = env.with_env(|env| bundle.try_to_string(env)).resolve::<jni::errors::LogErrorAndDefault>();
    let result = env
        .with_env(|env| -> jni::errors::Result<_> {
            let assets = super::assets::BundleAssets::new(env, &assets)?;
            // Installed apps load worker bytecode. Development sessions follow
            // the same active generation as Android's scheduled workers.
            let development = (!source.is_null())
                .then(|| files_path.try_to_string(env)).transpose()?
                .map(|files| std::path::Path::new(&files).join("ink-dev"));
            #[cfg(any(feature = "store", feature = "crypto"))]
            let host = Some(super::data::host(env, &assets, store_path.try_to_string(env)?, files_path.try_to_string(env)?)?);
            #[cfg(not(any(feature = "store", feature = "crypto")))]
            let host = { let _ = (store_path, files_path); None };
            Ok(Some((
                development,
                (!source.is_null()).then(|| source.try_to_string(env)).transpose()?,
                (!icons.is_null()).then(|| env.convert_byte_array(&icons)).transpose()?,
                assets,
                host,
                env.get_java_vm()?,
                env.new_global_ref(env.cast_local::<InkActivity>(activity)?)?,
            )))
        })
        .resolve::<jni::errors::LogErrorAndDefault>();
    let Some((development, source, icons, assets, host, vm, activity)) = result else {
        return false as jboolean;
    };
    let icon_assets = assets.clone();
    let activity = std::sync::Arc::new(activity);
    #[cfg(feature = "audio")]
    let (audio_vm, audio_activity) = (vm.clone(), activity.clone());
    let prepared = (bundle == "app" && source.is_none() && icons.is_none())
        .then(take_prewarmed_app).flatten();
    let (script, prepared_tree) = if let Some(prepared) = prepared {
        ink_renderer_vulkan::startup_marker("app_assets_reused");
        prepared
    } else {
        let script = match source {
            Some(source) => Script::Source(source),
            None => {
                let assets = assets.clone();
                Script::Load(Box::new(move || assets.script(&bundle)))
            }
        };
        (script.into(), None)
    };
    let workers = assets.clone();
    let worker_code = std::sync::OnceLock::<std::sync::Arc<[u8]>>::new();
    let collections = assets.collection_loader(development.clone());
    let runtime = AppRuntime::start_bundle(
        script,
        move || {
            ink_renderer_vulkan::startup_marker("javascript_wake");
            #[cfg(feature = "bridge-timing")]
            android_log(
                ANDROID_LOG_INFO,
                &format!("ReactReady ns={}", super::benchmark_time_ns()),
            );
            if let Err(error) = vm.attach_current_thread(|env| activity.on_javascript_ready(env)) {
                android_log(ANDROID_LOG_ERROR, &error.to_string());
            }
        },
        Some(Box::new(move || assets.script("ink-assets/ink-web"))),
        host,
        Some(std::sync::Arc::new(move || {
            if let Some(path) = super::assets::development_file(development.as_deref(), "worker.js") {
                return Ok(Script::Source(std::fs::read_to_string(path)?));
            }
            if let Some(bytes) = worker_code.get() {
                return Ok(Script::SharedBytecode(bytes.clone()));
            }
            match workers.script("worker")? {
                Script::Bytecode(bytes) => Ok(Script::SharedBytecode(worker_code.get_or_init(|| bytes.into()).clone())),
                script => Ok(script),
            }
        })),
        Some(collections),
    );
    match runtime {
        Ok((runtime, events)) => {
            // The JS thread can initialise and evaluate while this thread prepares icons.
            // Install the tree before draining any queued commits.
            let tree = match prepared_tree.map_or_else(|| {
                icons.map_or_else(|| icon_assets.read(c"ink-icons-v1.bin"), Ok)
                    .and_then(|icons| ReactTree::with_icons(&icons))
            }, Ok) {
                Ok(tree) => tree,
                Err(error) => {
                    android_log(ANDROID_LOG_ERROR, &format!("could not prepare icon assets: {error:#}"));
                    return false as jboolean;
                }
            };
            let Some(engine) = engine(handle) else {
                return false as jboolean;
            };
            let mut engine = engine.lock_arc();
            engine.javascript_error = None;
            engine.engine.reset_session();
            engine.sent_camera_portal = None;
            engine.sent_map_portal = None;
            engine.sent_video_portal = None;
            #[cfg(feature = "audio")]
            {
                engine.audio.reset();
                engine.audio.set_waker(move || {
                    let _ = audio_vm.attach_current_thread(|env| audio_activity.on_javascript_ready(env));
                });
            }
            engine.script = Some(ScriptRuntime {
                runtime,
                events,
                tree,
                calls: Vec::new(),
                #[cfg(feature = "presentation-timing")]
                first_commit_applied: false,
            });
            true as jboolean
        }
        Err(error) => {
            android_log(
                ANDROID_LOG_ERROR,
                &format!("could not start JavaScript: {error}"),
            );
            false as jboolean
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeDrainJavaScript(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jboolean {
    let Some(engine) = engine(handle) else {
        return false as jboolean;
    };
    let mut engine = engine.lock_arc();
    #[cfg(feature = "audio")]
    let audio_changed = engine.publish_audio();
    #[cfg(not(feature = "audio"))]
    let audio_changed = false;
    let Some(mut script) = engine.script.take() else {
        return false as jboolean;
    };
    let _affinity = ink_runtime::cpu_affinity::prefer_performance();
    match script.drain(&mut engine.engine) {
        Ok(changed) => {
            engine.script = Some(script);
            (changed || audio_changed) as jboolean
        }
        Err(error) => {
            android_log(
                ANDROID_LOG_ERROR,
                &format!("JavaScript app failed: {error:#}"),
            );
            engine.javascript_error = Some(format!("{error:#}"));
            false as jboolean
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeTakeJavaScriptCalls<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JObjectArray<'local, JString<'local>> {
    let calls = engine(handle)
        .map(|engine| engine.lock_arc())
        .and_then(|mut engine| {
            engine
                .script
                .as_mut()
                .map(|script| std::mem::take(&mut script.calls))
        })
        .unwrap_or_default();
    if calls.is_empty() {
        return JObjectArray::default();
    }
    // Envelopes and payloads alternate.
    env.with_env(|env| -> jni::errors::Result<_> {
        let array = JObjectArray::<JString>::new(env, calls.len() * 2, JString::default())?;
        for (index, text) in calls.iter().flat_map(|call| [&call.envelope, &call.payload]).enumerate() {
            let element = env.new_string(text)?;
            array.set_element(env, index, &element)?;
            env.delete_local_ref(element);
        }
        Ok(array)
    })
    .resolve::<jni::errors::LogErrorAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeJavaScriptReceive(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    message: JString<'_>,
) {
    let message = env
        .with_env(|env| message.try_to_string(env))
        .resolve::<jni::errors::LogErrorAndDefault>();
    if let Some(engine) = engine(handle)
        && let engine = engine.lock_arc()
        && let Some(script) = &engine.script
        && let Err(error) = script.send(message)
    {
        android_log(ANDROID_LOG_ERROR, &error.to_string());
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeIsLightAppearance(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jboolean {
    engine(handle)
        .map(|engine| engine.lock_arc().engine.scene().light)
        .unwrap_or(false) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeTakeJavaScriptError<'local>(
    mut env: EnvUnowned<'local>, _class: JClass<'local>, handle: jlong,
) -> JString<'local> {
    let Some(error) = engine(handle).map(|engine| engine.lock_arc())
        .and_then(|mut engine| engine.javascript_error.take())
    else {
        return JString::default();
    };
    env.with_env(|env| env.new_string(error)).resolve::<jni::errors::LogErrorAndDefault>()
}

#[cfg(debug_assertions)]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeRefreshJavaScript(
    mut env: EnvUnowned<'_>, _class: JClass<'_>, handle: jlong, source: JString<'_>,
) -> jboolean {
    let source = env.with_env(|env| source.try_to_string(env))
        .resolve::<jni::errors::LogErrorAndDefault>();
    let Some(engine) = engine(handle) else { return false as jboolean; };
    let engine = engine.lock_arc();
    engine.script.as_ref().is_some_and(|script| script.runtime.evaluate_development(source).is_ok()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeTakeJavaScriptBytes<'local>(
    mut env: EnvUnowned<'local>, _class: JClass<'local>, handle: jlong, id: jlong,
) -> JByteArray<'local> {
    let bytes = engine(handle).map(|engine| engine.lock_arc()).and_then(|engine| engine.script.as_ref().and_then(|script| script.runtime.take_bytes(id as u64)));
    match bytes {
        Some(bytes) => env.with_env(|env| env.byte_array_from_slice(&bytes)).resolve::<jni::errors::LogErrorAndDefault>(),
        None => JByteArray::default(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeJavaScriptReceiveBytes(
    mut env: EnvUnowned<'_>, _class: JClass<'_>, handle: jlong, message: JString<'_>, bytes: JByteArray<'_>,
) -> jboolean {
    let (message, bytes) = env.with_env(|env| -> jni::errors::Result<_> {
        Ok((message.try_to_string(env)?, env.convert_byte_array(&bytes)?))
    }).resolve::<jni::errors::LogErrorAndDefault>();
    (engine(handle).map(|engine| engine.lock_arc()).is_some_and(|engine| engine.script.as_ref().is_some_and(|script| script.runtime.send_bytes(message, bytes).is_ok()))) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCaptureState(
    mut env: EnvUnowned<'_>, _class: JClass<'_>, handle: jlong, controller: jlong, value: JString<'_>,
) -> jboolean {
    let value = env.with_env(|env| value.try_to_string(env)).resolve::<jni::errors::LogErrorAndDefault>();
    engine(handle).map(|engine| engine.lock_arc()).is_some_and(|mut engine| {
        if value.is_empty() { engine.engine.remove_capture_state(controller as u64); return false; }
        serde_json::from_str(&value).ok().is_some_and(|value| engine.engine.update_capture_state(controller as u64, &value))
    }) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativePlaybackClock(
    _env: EnvUnowned<'_>, _class: JClass<'_>, handle: jlong, controller: jlong,
    position: f32, duration: f32, playing: jboolean, speed: f32,
) -> jboolean {
    engine(handle).map(|engine| engine.lock_arc()).is_some_and(|mut engine|
        engine.engine.update_playback_clock(controller as u64, position, duration, playing, speed)) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeRemovePlaybackClock(
    _env: EnvUnowned<'_>, _class: JClass<'_>, handle: jlong, controller: jlong,
) {
    if let Some(mut engine) = engine(handle).map(|engine| engine.lock_arc()) {
        engine.engine.remove_playback_clock(controller as u64);
    }
}
