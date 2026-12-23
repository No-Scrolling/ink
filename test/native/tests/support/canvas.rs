use std::{path::Path, process::Command, time::Instant};

use ink_core::{Colour, Engine, InvalidCanvasPathStyle, ReactTree};
use ink_protocol::{Operation, ReactCommit};
use ink_renderer_vulkan::Renderer;
use ink_runtime::{Event, EventReceiver};
use ink_test::{SceneApp, WAIT, command, fixture_path, next_event, source_script, spawn};
use serde_json::json;

fn next_commit(events: &EventReceiver) -> ReactCommit {
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(events, deadline) {
            Event::Commit(commit) => return commit,
            Event::Error(error) => panic!("runtime error: {error}"),
            Event::Stopped => panic!("runtime stopped before the expected commit"),
            _ => {}
        }
    }
}

fn apply(app: &mut SceneApp, commit: ReactCommit) {
    app.tree.apply(commit, &mut app.engine).unwrap();
}

#[test]
fn canvas_path_deltas_preserve_style_and_geometry_independently() {
    let mut app = SceneApp::new("canvas");
    app.engine.set_viewport_scale(1.0);
    let mount = next_commit(&app.events);
    let id = mount
        .0
        .iter()
        .find_map(|operation| match operation {
            Operation::CanvasPath {
                id,
                create: true,
                points: Some(points),
                ..
            } => {
                assert_eq!(points.as_ref(), &[[24.0, 32.0], [120.0, 32.0]]);
                Some(*id)
            }
            _ => None,
        })
        .expect("CanvasPath must mount with typed geometry");
    apply(&mut app, mount);
    let initial = app.engine.scene().lines[0].clone();
    assert_eq!(initial.colour, Colour::rgb(1.0, 0.0, 0.0));
    assert_eq!(initial.width, 8.0);
    assert_eq!(initial.to[0] - initial.from[0], 96.0);

    command(&app.runtime, "same");
    let same = next_commit(&app.events);
    assert!(matches!(same.0.as_slice(), [Operation::Text { .. }]));
    apply(&mut app, same);
    assert_eq!(app.visible_label("same").0, "same");
    assert_eq!(app.engine.scene().lines, [initial.clone()]);

    command(&app.runtime, "rounding");
    let rounding = next_commit(&app.events);
    assert!(matches!(rounding.0.as_slice(), [Operation::Text { .. }]));
    apply(&mut app, rounding);
    assert_eq!(app.visible_label("rounding").0, "rounding");
    assert_eq!(app.engine.scene().lines, [initial.clone()]);

    command(&app.runtime, "stroke");
    let stroke = next_commit(&app.events);
    let [
        Operation::CanvasPath {
            id: updated,
            create: false,
            points: None,
            props,
        },
    ] = stroke.0.as_slice()
    else {
        panic!("stroke update must omit geometry")
    };
    assert_eq!(*updated, id);
    assert_eq!(serde_json::Value::Object(ink_test::object(props)), json!({"stroke":"#00ff00"}));
    apply(&mut app, stroke);
    let green = Colour::rgb(0.0, 1.0, 0.0);
    assert_eq!(app.engine.scene().lines[0].colour, green);
    assert_eq!(app.engine.scene().lines[0].from, initial.from);
    assert_eq!(app.engine.scene().lines[0].width, 8.0);

    command(&app.runtime, "replace");
    let replacement = next_commit(&app.events);
    let [
        Operation::CanvasPath {
            id: updated,
            create: false,
            points: Some(points),
            props,
        },
    ] = replacement.0.as_slice()
    else {
        panic!("geometry replacement must send points")
    };
    assert_eq!(*updated, id);
    assert_eq!(points.as_ref(), &[[24.0, 80.0], [120.0, 80.0]]);
    assert_eq!(props.iter().count(), 0);
    apply(&mut app, replacement);
    let moved = &app.engine.scene().lines[0];
    assert_eq!(moved.from, [initial.from[0], initial.from[1] + 48.0]);
    assert_eq!(moved.to, [initial.to[0], initial.to[1] + 48.0]);
    assert_eq!(moved.colour, green);

    command(&app.runtime, "reset");
    app.pump_until(|app| app.engine.scene().lines[0].colour == Colour::WHITE);
    assert_eq!(app.engine.scene().lines[0].width, 1.0);

    app.runtime
        .send(ink_test::parsed(json!({"type":"test", "command":"generate", "value":20_000})))
        .unwrap();
    app.pump_until(|app| app.engine.scene().lines.len() == 9_999);
    command(&app.runtime, "stroke");
    let stroke = next_commit(&app.events);
    assert!(matches!(
        stroke.0.as_slice(),
        [Operation::CanvasPath { points: None, .. }]
    ));
    apply(&mut app, stroke);
    assert_eq!(app.engine.scene().lines.len(), 9_999);

    command(&app.runtime, "remove");
    app.pump_until(|app| app.engine.scene().lines.is_empty());
}

#[test]
fn canvas_path_accepts_large_integer_geometry_on_quickjs() {
    let mut app = SceneApp::new("canvas");
    app.engine.set_viewport_scale(1.0);
    let mount = next_commit(&app.events);
    apply(&mut app, mount);

    command(&app.runtime, "large-integers");
    let large = next_commit(&app.events);
    apply(&mut app, large);
    let lines = &app.engine.scene().lines;
    assert_eq!(lines.len(), 139_999);
    let origin = lines[0].clip;
    assert_eq!(lines[0].from, [origin.x, origin.y]);
    assert_eq!(lines[0].to, [origin.x + 1.0, origin.y + 1.0]);
    assert_eq!(lines[139_998].from, [origin.x + 98.0, origin.y + 98.0]);
    assert_eq!(lines[139_998].to, [origin.x + 99.0, origin.y + 99.0]);

    command(&app.runtime, "stroke");
    let stroke = next_commit(&app.events);
    apply(&mut app, stroke);
    let lines = &app.engine.scene().lines;
    assert_eq!(lines.len(), 139_999);
    assert_eq!(lines[139_998].colour, Colour::rgb(0.0, 1.0, 0.0));
}

#[test]
fn canvas_path_repair_applies_a_pending_scroll_to_end_once() {
    let mut app = SceneApp::new("canvas");
    app.engine.set_viewport_scale(1.0);
    let mount = next_commit(&app.events);
    apply(&mut app, mount);
    assert_eq!(app.engine.scroll_offset(), 0.0);

    command(&app.runtime, "invalid-width-scroll");
    let rejected = next_commit(&app.events);
    let error = app.tree.apply(rejected, &mut app.engine).unwrap_err();
    assert!(matches!(
        error.downcast_ref(),
        Some(InvalidCanvasPathStyle::Width)
    ));
    assert_eq!(app.engine.scroll_offset(), 0.0);

    command(&app.runtime, "repair-width");
    let repair = next_commit(&app.events);
    apply(&mut app, repair);
    assert_eq!(app.engine.scroll_offset(), 735.0);
    assert_eq!(app.visible_label("Bottom sentinel").0, "Bottom sentinel");

    assert!(app.engine.scroll_by(-735.0));
    command(&app.runtime, "same");
    let unrelated = next_commit(&app.events);
    apply(&mut app, unrelated);
    assert_eq!(app.engine.scroll_offset(), 0.0);
}

const RECOVERY_COMMANDS: [&str; 7] = [
    "mount",
    "mutate",
    "invalid-width",
    "repair-width",
    "nan-width",
    "infinite-width",
    "reset",
];

fn check_path_recovery(
    tree: &mut ReactTree,
    engine: &mut Engine,
    mut commit: impl FnMut(&str) -> ReactCommit,
) {
    engine.set_viewport_scale(1.0);
    tree.apply(commit("mount"), engine).unwrap();
    let origin = engine.scene().lines[0].clip;
    let check = |engine: &Engine, from_y, to_y, width, colour| {
        let [line] = engine.scene().lines.as_slice() else {
            panic!("expected one path segment");
        };
        assert_eq!(line.from, [origin.x + 24.0, origin.y + from_y]);
        assert_eq!(line.to, [origin.x + 120.0, origin.y + to_y]);
        assert_eq!(line.width, width);
        assert_eq!(line.colour, colour);
    };
    let red = Colour::rgb(1.0, 0.0, 0.0);
    let green = Colour::rgb(0.0, 1.0, 0.0);
    let blue = Colour::rgb(0.0, 0.0, 1.0);
    check(engine, 32.0, 32.0, 8.0, red);
    tree.apply(commit("mutate"), engine).unwrap();
    check(engine, 32.0, 80.0, 8.0, green);

    let error = tree.apply(commit("invalid-width"), engine).unwrap_err();
    assert!(matches!(
        error.downcast_ref(),
        Some(InvalidCanvasPathStyle::Width)
    ));
    check(engine, 32.0, 80.0, 8.0, green);
    assert_eq!(engine.scene().text[0].text.as_str(), "initial");

    let repair = commit("repair-width");
    assert!(
        matches!(repair.0.as_slice(), [Operation::CanvasPath { points: None, props, .. }]
        if serde_json::Value::Object(ink_test::object(props)) == json!({"strokeWidth": 12}))
    );
    tree.apply(repair, engine).unwrap();
    check(engine, 60.0, 60.0, 12.0, blue);
    assert_eq!(engine.scene().text[0].text.as_str(), "Pending path");

    for command in ["nan-width", "infinite-width"] {
        let error = tree.apply(commit(command), engine).unwrap_err();
        assert!(matches!(
            error.downcast_ref(),
            Some(InvalidCanvasPathStyle::Width)
        ));
        check(engine, 60.0, 60.0, 12.0, blue);
    }

    tree.apply(commit("reset"), engine).unwrap();
    check(engine, 60.0, 60.0, 1.0, Colour::WHITE);
}

#[test]
fn canvas_path_recovers_from_rejected_quickjs_updates() {
    let mut app = SceneApp::new("canvas");
    check_path_recovery(&mut app.tree, &mut app.engine, |stage| {
        if stage != "mount" {
            command(&app.runtime, stage);
        }
        next_commit(&app.events)
    });
}

#[test]
fn canvas_path_recovers_from_rejected_web_worker_updates() {
    let assets = fixture_path("scene", "canvas");
    let output = Command::new("bun")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/canvas-worker.ts"))
        .arg(assets.join("app.js"))
        .args(RECOVERY_COMMANDS)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let source = String::from_utf8(output.stdout).unwrap();
    let mut batches = source.lines();
    let mut tree =
        ReactTree::with_icons(&std::fs::read(assets.join("ink-icons-v1.bin")).unwrap()).unwrap();
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    check_path_recovery(&mut tree, &mut engine, |stage| {
        let batch = batches
            .next()
            .unwrap_or_else(|| panic!("missing {stage} commit"));
        ink_protocol::ReactCommit::from_value(ink_test::parsed(batch)).unwrap()
    });
    assert!(batches.next().is_none());
}

#[test]
fn canvas_path_bridge_rejects_invalid_batches_and_copies_only_the_view() {
    let (_runtime, events) = spawn(source_script(
        r#"
        const path = points => ({op: "canvaspath", id: 7, create: true, props: {}, points});
        const good = new Float32Array([99, 99, 1.25, -2.5, 8, 12, 99, 99]);
        const view = good.subarray(2, 6);
        const detached = new Float32Array([1, 2]);
        detached.buffer.transfer();
        for (const [points, error] of [
            [undefined, "TypeError"],
            [new Float64Array([1, 2]), "TypeError"],
            [new Float32Array([1, 2, 3]), "TypeError"],
            [new Float32Array([1, Infinity]), "TypeError"],
            [detached, "TypeError"],
            [new Float32Array(524288), "RangeError"],
        ]) {
            try {
                __inkCommit([path(view), path(points)]);
                throw new Error("invalid path was accepted");
            } catch (failure) {
                if (failure.name !== error) throw failure;
            }
        }
        __inkCommit([path(view), {...path(new Float32Array()), id: 8}]);
        good.fill(0);
        __inkPost("done");
    "#,
    ));

    let deadline = Instant::now() + WAIT;
    let mut commits = 0;
    loop {
        match next_event(&events, deadline) {
            Event::Ready => {}
            Event::Commit(commit) => {
                commits += 1;
                let [
                    Operation::CanvasPath {
                        id: 7,
                        create: true,
                        points: Some(points),
                        ..
                    },
                    Operation::CanvasPath {
                        id: 8,
                        create: true,
                        points: Some(empty),
                        ..
                    },
                ] = commit.0.as_slice()
                else {
                    panic!("invalid batch reached the event queue")
                };
                assert_eq!(points.as_ref(), &[[1.25, -2.5], [8.0, 12.0]]);
                assert!(empty.is_empty());
            }
            Event::Message(message) if message == "done" => break,
            Event::Error(error) => panic!("runtime error: {error}"),
            _ => panic!("unexpected runtime event"),
        }
    }
    assert_eq!(commits, 1);
}

#[test]
#[ignore = "requires the offscreen Vulkan runtime from scripts/setup-design-renderer"]
fn canvas_path_updates_and_rejections_change_saved_pixels() {
    let mut app = SceneApp::new("canvas");
    app.engine.set_viewport_scale(1.0);
    app.pump_until(|app| !app.engine.scene().lines.is_empty());

    let mut renderer = Renderer::offscreen(1080, 1240).unwrap();
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.test-output/canvas-geometry/pixels");
    std::fs::create_dir_all(&directory).unwrap();
    let mut capture = |name: &str, app: &SceneApp| {
        renderer.render(app.engine.scene()).unwrap();
        let path = directory.join(format!("{name}.png"));
        image::save_buffer(
            &path,
            &renderer.pixels().unwrap(),
            1080,
            1240,
            image::ColorType::Rgba8,
        )
        .unwrap();
        image::open(path).unwrap().into_rgba8()
    };
    let clip = app.engine.scene().lines[0].clip;
    let x = clip.x as u32 + 48;
    let old_y = clip.y as u32 + 32;
    let diagonal_y = clip.y as u32 + 44;
    let repaired_y = clip.y as u32 + 60;
    let check = |image: &image::RgbaImage, y: u32, colour: [u8; 4]| {
        for row in y - 1..=y + 1 {
            for column in x - 2..=x + 2 {
                assert_eq!(
                    image.get_pixel(column, row).0,
                    colour,
                    "pixel at {column},{row}"
                );
            }
        }
    };
    let black = [0, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let blue = [0, 0, 255, 255];

    let initial = capture("initial", &app);
    check(&initial, old_y, [255, 0, 0, 255]);
    check(&initial, diagonal_y, black);

    command(&app.runtime, "mutate");
    let commit = next_commit(&app.events);
    apply(&mut app, commit);
    let moved = capture("mutated", &app);
    check(&moved, old_y, black);
    check(&moved, diagonal_y, green);

    command(&app.runtime, "invalid-width");
    let commit = next_commit(&app.events);
    assert!(app.tree.apply(commit, &mut app.engine).is_err());
    let rejected = capture("rejected-width", &app);
    check(&rejected, diagonal_y, green);
    check(&rejected, repaired_y, black);

    command(&app.runtime, "repair-width");
    let commit = next_commit(&app.events);
    apply(&mut app, commit);
    let repaired = capture("repaired", &app);
    check(&repaired, diagonal_y, black);
    check(&repaired, repaired_y + 3, blue);

    for stage in ["nan-width", "infinite-width"] {
        command(&app.runtime, stage);
        let commit = next_commit(&app.events);
        assert!(app.tree.apply(commit, &mut app.engine).is_err());
        let rejected = capture(stage, &app);
        check(&rejected, repaired_y + 3, blue);
    }

    command(&app.runtime, "remove");
    app.pump_until(|app| app.engine.scene().lines.is_empty());
    let removed = capture("removed", &app);
    check(&removed, old_y, black);
    check(&removed, repaired_y, black);
}
