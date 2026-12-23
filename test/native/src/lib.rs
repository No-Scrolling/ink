use ink_core::{Engine, ReactTree};
use ink_protocol::json;
use ink_runtime::{AppRuntime, Entry, Event, EventReceiver, Program, Script};
use serde_json::{Value, json};
use std::{
    env::consts::DLL_EXTENSION,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

pub const WAIT: Duration = Duration::from_secs(10);

pub fn fixture_path(suite: &str, fixture: &str) -> PathBuf {
    let tests = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let suite = match suite {
        "packages" => tests.join("packages/apps"),
        suite => tests.join("fixtures").join(suite),
    };
    suite
        .join(fixture)
        .join(".ink/android/assets")
}

/// Whether the contracts run on compiled apps, as releases are. `INK_ENGINE=quickjs` runs them as development builds do.
pub fn compiled_engine() -> bool {
    std::env::var_os("INK_ENGINE").is_none_or(|engine| engine != "quickjs")
}

fn temporary_path(extension: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let name = format!("ink-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    std::env::temp_dir().join(name).with_extension(extension)
}

/// The app of a prepared fixture, for the selected engine.
pub fn fixture_script(suite: &str, fixture: &str) -> Script {
    let assets = fixture_path(suite, fixture);
    let path = if compiled_engine() {
        assets.join("../../program/app").with_extension(DLL_EXTENSION)
    } else {
        assets.join("app.js")
    };
    assert!(path.exists(), "{} is missing; run bun test/native/prepare.ts {suite}", path.display());
    if compiled_engine() {
        Script::Compiled(Program::open(&path).expect("prepared program"), Entry::App)
    } else {
        Script::Source(std::fs::read_to_string(path).unwrap())
    }
}

/// The prepared app in an asset directory, for the selected engine. A compiled app is loaded once,
/// as a phone loads it with the process.
pub fn asset_script(assets: &Path) -> Box<dyn Fn() -> Script> {
    if compiled_engine() {
        let library = assets.join("app").with_extension(DLL_EXTENSION);
        let program = Program::open(library).expect("prepared program");
        Box::new(move || Script::Compiled(program, Entry::App))
    } else {
        let source = std::fs::read_to_string(assets.join("app.js")).expect("prepared app.js");
        Box::new(move || Script::Source(source.clone()))
    }
}

/// Compile a bundle to a library, passing `options` on to `program.ts`.
pub fn compile_program(bundle: &Path, library: &Path, options: &[&str]) {
    let status = Command::new("bun")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("program.ts"))
        .args([bundle, library])
        .args(options)
        .stdout(std::process::Stdio::null())
        .status()
        .expect("could not run bun");
    assert!(status.success(), "could not compile {}", bundle.display());
}

/// A program written as source, for the selected engine.
pub fn source_script(source: &str) -> Script {
    if compiled_engine() {
        Script::Compiled(compile_source(source, &[]), Entry::App)
    } else {
        source.into()
    }
}

/// Compile source as a program of its own, passing `options` on to `program.ts`.
pub fn compile_source(source: &str, options: &[&str]) -> &'static Program {
    let bundle = temporary_path("js");
    std::fs::write(&bundle, source).unwrap();
    let program = load_compiled(&bundle, options);
    std::fs::remove_file(bundle).unwrap();
    program
}

/// Compile the app's source and that of other entries as one program.
pub fn compile_bundles(app: &str, others: &[(Entry, &str)]) -> &'static Program {
    let bundle = temporary_path("js");
    std::fs::write(&bundle, app).unwrap();
    let mut files = Vec::new();
    let mut options = Vec::new();
    for (entry, source) in others {
        let file = temporary_path("js");
        std::fs::write(&file, source).unwrap();
        options.push(format!("{}={}", format!("{entry:?}").to_lowercase(), file.display()));
        files.push(file);
    }
    let program = load_compiled(&bundle, &options.iter().map(String::as_str).collect::<Vec<_>>());
    for file in files.into_iter().chain([bundle]) {
        std::fs::remove_file(file).unwrap();
    }
    program
}

/// Link entries from their sources as a release does, and compile them as one program.
pub fn link_bundles(sources: &[(&str, &str)], entries: &[(Entry, &str)]) -> &'static Program {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // Any app of the repository gives the bundler its dependencies.
    let root = repository.join("examples/counter");
    let directory = temporary_path("linked");
    std::fs::create_dir_all(&directory).unwrap();
    for (name, source) in sources {
        std::fs::write(directory.join(name), source).unwrap();
    }
    let files: serde_json::Map<_, _> = entries
        .iter()
        .map(|(entry, name)| {
            (
                format!("{entry:?}").to_lowercase(),
                directory.join(name).to_str().unwrap().into(),
            )
        })
        .collect();
    let status = Command::new("bun")
        .current_dir(&root)
        .arg(repository.join("crates/ink-compiler/src/bundle-javascript.js"))
        .arg(&root)
        .arg(Value::Object(files).to_string())
        .arg(directory.join("linked"))
        .arg("program")
        .status()
        .expect("could not run bun");
    assert!(status.success(), "could not link the entries");
    let program = load_compiled(&directory.join("linked/program.json"), &[]);
    std::fs::remove_dir_all(directory).unwrap();
    program
}

fn load_compiled(bundle: &Path, options: &[&str]) -> &'static Program {
    let library = bundle.with_extension(DLL_EXTENSION);
    compile_program(bundle, &library, options);
    // The library stays loaded, so its file is not needed again.
    let program = Program::open(&library).unwrap();
    for path in [bundle.with_extension("c"), library] {
        std::fs::remove_file(path).unwrap();
    }
    program
}

pub fn spawn(script: Script) -> (AppRuntime, EventReceiver) {
    AppRuntime::spawn_script(script, || {}, None::<fn() -> ink_error::Result<Script>>, None).unwrap()
}

pub fn compiled_runtime(suite: &str, fixture: &str) -> (AppRuntime, EventReceiver) {
    spawn(fixture_script(suite, fixture))
}

pub fn next_event(events: &EventReceiver, deadline: Instant) -> Event {
    events
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .expect("runtime did not produce the expected event before the deadline")
}

/// What an app receives for this JSON.
pub fn parsed(source: impl std::fmt::Display) -> ink_runtime::Value {
    json::parse(&source.to_string()).expect("JSON")
}

/// What the app posted as text, or else its JSON.
pub fn text(value: &ink_runtime::Value) -> String {
    value.as_str().map_or_else(|| json::write(value), str::to_owned)
}

pub fn json_value(value: &ink_runtime::Value) -> Value {
    serde_json::from_str(&json::write(value)).expect("JSON")
}

/// Commit properties, for assertions written against JSON.
pub fn object(map: &ink_protocol::Map) -> serde_json::Map<String, Value> {
    map.iter().map(|(key, value)| (key.to_string(), json_value(value))).collect()
}

/// A message the app posted. Fixtures post objects, or JSON text of their own.
pub fn posted(value: &ink_runtime::Value) -> Value {
    serde_json::from_str(&text(value)).expect("JSON message")
}

pub fn message(events: &EventReceiver, predicate: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(events, deadline) {
            Event::Message(source) => {
                let value = posted(&source);
                if predicate(&value) {
                    return value;
                }
            }
            Event::Error(error) => panic!("runtime error: {error}"),
            Event::Stopped => panic!("runtime stopped before the expected message"),
            _ => {}
        }
    }
}

pub fn command(runtime: &AppRuntime, command: &str) {
    runtime
        .send(parsed(json!({"type":"test", "command":command})))
        .unwrap();
}

pub struct SceneApp {
    pub runtime: AppRuntime,
    pub events: EventReceiver,
    pub tree: ReactTree,
    pub engine: Engine,
    pub native_list_creates: usize,
    native_list_id: Option<usize>,
    pub native_list_update: Option<serde_json::Map<String, Value>>,
}

impl SceneApp {
    pub fn new(fixture: &str) -> Self {
        let assets = fixture_path("scene", fixture);
        let icons = std::fs::read(assets.join("ink-icons-v1.bin")).unwrap();
        let (runtime, events) = compiled_runtime("scene", fixture);
        let mut engine = Engine::new();
        engine.set_viewport(1080, 1240);
        Self {
            runtime,
            events,
            tree: ReactTree::with_icons(&icons).unwrap(),
            engine,
            native_list_creates: 0,
            native_list_id: None,
            native_list_update: None,
        }
    }

    pub fn pump_until(&mut self, predicate: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            self.refresh();
            if predicate(self) {
                return;
            }
            match self
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|_| {
                    panic!(
                        "scene did not reach the expected state; visible labels: {:?}",
                        self.labels()
                    )
                }) {
                Event::Commit(commit) => {
                    for operation in &commit.0 {
                        match operation {
                            ink_protocol::Operation::Create { id, r#type: ink_protocol::HostKind::NativeList, .. } => {
                                self.native_list_creates += 1;
                                self.native_list_id = Some(*id);
                            }
                            ink_protocol::Operation::Update { id, props } if Some(*id) == self.native_list_id => {
                                self.native_list_update = Some(object(props));
                            }
                            _ => {}
                        }
                    }
                    self.tree.apply(commit, &mut self.engine).unwrap();
                }
                Event::Error(error) => panic!("runtime error: {error}"),
                Event::Stopped => panic!("runtime stopped while waiting for scene"),
                _ => {}
            }
        }
    }

    pub fn refresh(&mut self) {
        for event in self.tree.viewport_events(&mut self.engine).unwrap() {
            self.runtime.send(event).unwrap();
        }
    }

    pub fn labels(&self) -> Vec<String> {
        self.engine
            .scene()
            .text
            .iter()
            .map(|run| run.text.to_string())
            .collect()
    }

    pub fn visible_label(&self, prefix: &str) -> (String, f32, f32) {
        let scene = self.engine.scene();
        scene
            .text
            .iter()
            .find_map(|run| {
                if !run.text.starts_with(prefix) {
                    return None;
                }
                let y = run.rect.y
                    + if run.scrolling {
                        scene.scroll_origin - scene.scroll_offset
                    } else {
                        0.0
                    };
                let x = run.rect.x + run.rect.width / 2.0;
                let centre = y + run.rect.height / 2.0;
                let clip = if run.scrolling {
                    scene.scroll_clip.unwrap()
                } else {
                    run.clip
                };
                (centre >= clip.y
                    && centre < clip.y + clip.height
                    && centre >= run.clip.y
                    && centre < run.clip.y + run.clip.height)
                    .then(|| (run.text.to_string(), x, centre))
            })
            .expect("expected a visible matching label")
    }

    pub fn tap(&mut self, x: f32, y: f32) -> Value {
        self.engine.tap(x, y);
        let request = self
            .engine
            .take_native_request()
            .unwrap_or_else(|| panic!("tap at ({x}, {y}) did not dispatch an action"));
        assert_eq!(request.module(), "ink");
        let routed = self
            .tree
            .route_native_message(request.event().expect("an event").clone())
            .unwrap();
        self.runtime.send(routed).unwrap();
        message(&self.events, |value| value["type"] == "selected")
    }
}
