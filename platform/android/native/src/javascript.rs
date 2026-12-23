use anyhow::{Result, bail};
use std::time::{Duration, Instant};
#[cfg(feature = "audio")]
use ink_core::StateValue;
use ink_core::{Engine, InvalidCanvasPathStyle, ReactCommit, ReactTree, TextEdit};
use ink_runtime::{AppRuntime, Event, Script};
use crate::java::{Env, JByteArray, JClass, JObject, JObjectArray, JString, jboolean, jlong};
use serde::Deserialize;
use serde_json::value::RawValue;
#[cfg(any(feature = "audio", feature = "memory-diagnostics"))]
use serde_json::Value;

use super::{ANDROID_LOG_ERROR, ANDROID_LOG_INFO, android_log, engine};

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

/// A call for the platform: its envelope without the payload, and the payload as adapters read it,
/// which is text itself or the JSON of anything else.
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
            payload: serde_json::from_str(text).unwrap_or_else(|_| text.to_owned()),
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

fn javascript_ready(host: &crate::java::Global) -> Result<(), String> {
    host.vm().attach(|env| env.call_void(host.object(), c"onJavaScriptReady", c"()V", &[]))
}

#[cfg(feature = "compiled")]
unsafe extern "C" {
    /// The app's bundles, which the app crate's build script links into this library.
    static ink_program_app: ink_runtime::Program;
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeStartJavaScript(
    env: Env<'_>,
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
    let bundle = env.string(bundle);
    let result = (|| {
        let assets = super::assets::BundleAssets::new(env, assets)?;
        #[cfg(any(feature = "store", feature = "crypto"))]
        let host = Some(super::data::host(env, &assets, env.read_string(store_path)?, env.read_string(files_path)?)?);
        #[cfg(not(any(feature = "store", feature = "crypto")))]
        let host = { let _ = (store_path, files_path); None };
        let source = if source.is_null() { None } else { Some(env.read_string(source)?) };
        let icons = if icons.is_null() { None } else { Some(env.read_bytes(icons)?) };
        Some((source, icons, assets, host, env.global(activity)?))
    })();
    let Some((source, icons, assets, host, activity)) = result else {
        super::android_log(ANDROID_LOG_ERROR, "could not read the app's Java objects");
        return false as jboolean;
    };
    let icon_assets = assets.clone();
    let activity = std::sync::Arc::new(activity);
    #[cfg(feature = "audio")]
    let audio_activity = activity.clone();
    #[cfg(feature = "compiled")]
    let (script, load_web) = {
        // The programs are linked into this library, so there is no bundle to read.
        let _ = (source, &bundle, assets);
        let entry = if bundle == "overlay" { ink_runtime::Entry::Overlay } else { ink_runtime::Entry::App };
        (Script::Compiled(unsafe { &ink_program_app }, entry), None::<fn() -> Result<Script>>)
    };
    #[cfg(not(feature = "compiled"))]
    let (script, load_web) = {
        let script = match source {
            Some(source) => Script::Source(source),
            None => {
                let assets = assets.clone();
                Script::Load(Box::new(move || assets.script(&bundle)))
            }
        };
        (script, Some(move || assets.script("ink-assets/ink-web")))
    };
    let runtime = AppRuntime::spawn_script(
        script,
        move || {
            ink_renderer_vulkan::startup_marker("javascript_wake");
            #[cfg(feature = "bridge-timing")]
            android_log(
                ANDROID_LOG_INFO,
                &format!("ReactReady ns={}", super::benchmark_time_ns()),
            );
            if let Err(error) = javascript_ready(&activity) {
                android_log(ANDROID_LOG_ERROR, &error.to_string());
            }
        },
        load_web,
        host,
    );
    match runtime {
        Ok((runtime, events)) => {
            // The JS thread can initialise and evaluate while this thread prepares icons.
            // Install the tree before draining any queued commits.
            let tree = match icons.map_or_else(|| icon_assets.read(c"ink-icons-v1.bin"), Ok)
                .and_then(|icons| ReactTree::with_icons(&icons))
            {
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
                    let _ = javascript_ready(&audio_activity);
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
    _env: Env<'_>,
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
    env: Env<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JObjectArray<'local> {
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
    let texts: Vec<&str> = calls.iter().flat_map(|call| [call.envelope.as_str(), &call.payload]).collect();
    env.string_array(&texts)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeJavaScriptReceive(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    message: JString<'_>,
) {
    let message = env.string(message);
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
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jboolean {
    engine(handle)
        .map(|engine| engine.lock_arc().engine.scene().light)
        .unwrap_or(false) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeTakeJavaScriptError<'local>(
    env: Env<'local>, _class: JClass<'local>, handle: jlong,
) -> JString<'local> {
    let Some(error) = engine(handle).map(|engine| engine.lock_arc())
        .and_then(|mut engine| engine.javascript_error.take())
    else {
        return JString::default();
    };
    env.new_string(error)
}

#[cfg(debug_assertions)]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeRefreshJavaScript(
    env: Env<'_>, _class: JClass<'_>, handle: jlong, source: JString<'_>,
) -> jboolean {
    let source = env.string(source);
    let Some(engine) = engine(handle) else { return false as jboolean; };
    let engine = engine.lock_arc();
    engine.script.as_ref().is_some_and(|script| script.runtime.evaluate_development(source).is_ok()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeTakeJavaScriptBytes<'local>(
    env: Env<'local>, _class: JClass<'local>, handle: jlong, id: jlong,
) -> JByteArray<'local> {
    let bytes = engine(handle).map(|engine| engine.lock_arc()).and_then(|engine| engine.script.as_ref().and_then(|script| script.runtime.take_bytes(id as u64)));
    match bytes {
        Some(bytes) => env.byte_array(&bytes),
        None => JByteArray::default(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeJavaScriptReceiveBytes(
    env: Env<'_>, _class: JClass<'_>, handle: jlong, message: JString<'_>, bytes: JByteArray<'_>,
) -> jboolean {
    let (message, bytes) = (env.string(message), env.bytes(bytes));
    (engine(handle).map(|engine| engine.lock_arc()).is_some_and(|engine| engine.script.as_ref().is_some_and(|script| script.runtime.send_bytes(message, bytes).is_ok()))) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCaptureState(
    env: Env<'_>, _class: JClass<'_>, handle: jlong, controller: jlong, value: JString<'_>,
) -> jboolean {
    // Only an app which captures audio has readings to show.
    if !cfg!(feature = "audio-capture") { return false as jboolean; }
    let value = env.string(value);
    engine(handle).map(|engine| engine.lock_arc()).is_some_and(|mut engine| {
        if value.is_empty() { engine.engine.remove_capture_state(controller as u64); return false; }
        serde_json::from_str(&value).ok().is_some_and(|value| engine.engine.update_capture_state(controller as u64, &value))
    }) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativePlaybackClock(
    _env: Env<'_>, _class: JClass<'_>, handle: jlong, controller: jlong,
    position: f32, duration: f32, playing: jboolean, speed: f32,
) -> jboolean {
    engine(handle).map(|engine| engine.lock_arc()).is_some_and(|mut engine|
        engine.engine.update_playback_clock(controller as u64, position, duration, playing, speed)) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeRemovePlaybackClock(
    _env: Env<'_>, _class: JClass<'_>, handle: jlong, controller: jlong,
) {
    if let Some(mut engine) = engine(handle).map(|engine| engine.lock_arc()) {
        engine.engine.remove_playback_clock(controller as u64);
    }
}
