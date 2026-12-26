//! Runs the apps of `test/leave-out/prepare.ts` twice, once with what a release of each leaves out and once with
//! everything, and compares all that they draw and do.
use std::{collections::BTreeSet, path::PathBuf, time::Instant};

use ink_core::{Engine, ReactTree, ResourceError, ResourceErrorKind, Scene, TextInputMode, leave_out};
use ink_runtime::{AppRuntime, Event, EventReceiver, Script};
use ink_test::{WAIT, command, next_event, posted, spawn};
use serde_json::Value;

struct App {
    runtime: AppRuntime,
    events: EventReceiver,
    tree: ReactTree,
    engine: Engine,
    pictures: Vec<(u64, bool)>,
}

impl App {
    fn new(directory: &std::path::Path) -> Self {
        let source = std::fs::read_to_string(directory.join(".ink/bundle/app.js")).unwrap();
        let icons = std::fs::read(directory.join(".ink/android/assets/ink-icons-v1.bin")).unwrap();
        let (runtime, events) = spawn(Script::Source(source));
        let mut engine = Engine::new();
        engine.set_viewport(1080, 1240);
        Self { runtime, events, tree: ReactTree::with_icons(&icons).unwrap(), engine, pictures: Vec::new() }
    }

    /// Lets the app answer everything it was sent, and gives the calls that its handlers had.
    fn settle(&mut self) -> Result<Value, String> {
        let mut calls = Vec::new();
        for _ in 0..3 {
            for event in self.tree.viewport_events(&mut self.engine).map_err(|error| error.to_string())? {
                self.runtime.send(event).unwrap();
            }
            for event in self.tree.input_events(&self.engine) {
                self.runtime.send(event).unwrap();
            }
            command(&self.runtime, "settle");
            let deadline = Instant::now() + WAIT;
            loop {
                match next_event(&self.events, deadline) {
                    Event::Commit(commit) => self.tree.apply(commit, &mut self.engine).map_err(|error| error.to_string())?,
                    Event::Message(message) => {
                        let mut message = posted(&message);
                        if message["type"] == "settled" {
                            calls.extend(message["calls"].as_array().unwrap().clone());
                            break;
                        }
                        // The apps of one process count their calls together.
                        message.as_object_mut().unwrap().remove("id");
                        calls.push(message);
                    }
                    Event::Error(error) => return Err(error.to_string()),
                    Event::Stopped => return Err("the runtime stopped".into()),
                    _ => {}
                }
            }
        }
        Ok(calls.into())
    }

    fn gesture(&mut self, name: &str, (x, y): (f32, f32)) -> bool {
        let engine = &mut self.engine;
        engine.pointer_down(1, x, y);
        let outcome = match name {
            "hold" => engine.pointer_long_press(1, x, y).activated,
            "press" | "again" => false,
            direction => {
                let (dx, dy) = match direction { "left" => (-300.0, 0.0), "right" => (300.0, 0.0), "up" => (0.0, -300.0), _ => (0.0, 300.0) };
                for step in 1..=4 { engine.pointer_move(1, x + dx * step as f32 / 4.0, y + dy * step as f32 / 4.0); }
                return engine.pointer_up(1, x + dx, y + dy).activated;
            }
        };
        engine.pointer_up(1, x, y).activated | outcome
    }

    fn requests(&mut self) -> Vec<String> {
        let mut requests = Vec::new();
        while let Some(request) = self.engine.take_native_request() {
            if let Some(event) = request.event() {
                let routed = self.tree.route_native_message(event).unwrap();
                requests.push(format!("{routed:?}"));
                self.runtime.send(routed).unwrap();
            } else {
                let picture = self.engine.image_request_target(request.id());
                if picture.is_some() { self.pictures.push((request.id(), request.payload().contains("missing"))); }
                requests.push(format!("{} {} {picture:?}", request.module(), request.payload()));
            }
        }
        requests
    }
}

#[derive(Debug, PartialEq)]
struct Step {
    gesture: String,
    activated: bool,
    requests: Vec<String>,
    calls: Value,
    scene: Scene,
    keyboard: (String, TextInputMode),
}

/// What an app draws first and after every kind of gesture everywhere on the screen, until something fails.
fn run(directory: &std::path::Path) -> Result<Vec<Step>, String> {
    let mut app = App::new(directory);
    let mut steps = Vec::new();
    let mut take = |app: &mut App, gesture: String, activated: bool| -> Result<(), String> {
        let requests = app.requests();
        let calls = app.settle()?;
        let scene = app.engine.scene().clone();
        let keyboard = (app.engine.text_input_context(), app.engine.text_input_mode());
        steps.push(Step { gesture: gesture.clone(), activated, requests, calls, scene, keyboard });
        let pictures = std::mem::take(&mut app.pictures);
        if !pictures.is_empty() {
            for (id, missing) in pictures {
                if missing { app.engine.fail_native(id, ResourceError::new(ResourceErrorKind::Unavailable, "missing", false)); }
                else { app.engine.complete_native_image(id, 2, 1, vec![128; 8], None); }
            }
            let scene = app.engine.scene().clone();
            steps.push(Step { gesture: format!("pictures after {gesture}"), activated: false, requests: Vec::new(), calls: Value::Null, scene, keyboard: Default::default() });
        }
        Ok(())
    };
    take(&mut app, "start".into(), false)?;
    // The middle of everything drawn, and of what is around it.
    let mut places = BTreeSet::new();
    let scene = app.engine.scene();
    for rect in scene.text.iter().map(|run| run.rect).chain(scene.masks.iter().map(|run| run.rect)).chain(scene.quads.iter().map(|quad| quad.rect)) {
        places.insert(((rect.x + rect.width.min(400.0) / 2.0) as i32, (rect.y + rect.height.min(400.0) / 2.0) as i32));
    }
    for y in [60, 200, 620, 1190] { places.insert((540, y)); }
    let places: Vec<_> = places.into_iter().filter(|&(x, y)| (0..1080).contains(&x) && (0..1240).contains(&y)).take(16).collect();
    for (x, y) in places {
        for gesture in ["press", "again", "hold", "left", "right", "up", "down"] {
            let activated = app.gesture(gesture, (x as f32, y as f32));
            take(&mut app, format!("{gesture} at {x}, {y}"), activated)?;
        }
    }
    Ok(steps)
}

fn directories() -> Vec<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.test-output/leave-out");
    let mut found: Vec<_> = std::fs::read_dir(root).expect("run bun test/leave-out/prepare.ts").map(|entry| entry.unwrap().path()).collect();
    found.sort();
    found
}

fn left_out(directory: &std::path::Path) -> Vec<String> {
    let manifest: Value = serde_json::from_slice(&std::fs::read(directory.join(".ink/android/assets/ink-capabilities-v1.json")).unwrap()).unwrap();
    let names = |key: &str| -> Vec<String> { manifest[key].as_array().unwrap().iter().map(|name| name.as_str().unwrap().to_owned()).collect() };
    let capabilities = names("capabilities");
    let lacks = ["ui-messages", "ui-playing", "video"].into_iter().filter(|name| !capabilities.iter().any(|has| has == name));
    names("without").into_iter().chain(lacks.map(|name| format!("+{name}"))).collect()
}

#[test]
fn an_app_draws_and_does_the_same_without_what_its_release_leaves_out() {
    let mut wrong = Vec::new();
    for directory in directories() {
        let name = directory.file_name().unwrap().to_str().unwrap();
        leave_out::set([]);
        let whole = match run(&directory) {
            Ok(whole) => whole,
            Err(error) => { wrong.push(format!("{name} fails with everything: {error}")); continue; }
        };
        assert!(whole.iter().any(|step| step.scene != Scene::default()), "{name} draws nothing");
        leave_out::set(left_out(&directory));
        match run(&directory) {
            Err(error) => wrong.push(format!("{name}: {error}")),
            Ok(reduced) => if let Some((expected, found)) = whole.iter().zip(&reduced).find(|(whole, reduced)| whole != reduced) {
                let (expected, found) = (format!("{expected:#?}"), format!("{found:#?}"));
                let line = expected.lines().zip(found.lines()).find(|(one, other)| one != other);
                wrong.push(format!("{name}: {} differs: {line:?}", expected.lines().nth(1).unwrap()));
            },
        }
    }
    leave_out::set([]);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Without this, the comparison would also pass if nothing were ever left out, or if the check for it were gone.
#[test]
fn a_property_that_was_left_out_is_an_error_and_not_a_wrong_screen() {
    let directory = directories().into_iter().next().unwrap().with_file_name("textMaxLines");
    let names = left_out(&directory);
    assert!(names.contains(&".letterSpacing".into()) && !names.contains(&".maxLines".into()));
    leave_out::set(names.into_iter().chain([".maxLines".into()]));
    let error = run(&directory).err();
    leave_out::set([]);
    assert_eq!(error.as_deref(), Some("the property maxLines is not included in this build"));
}
