//! Time the QuickJS-to-scene path. The Android compositor and GPU are excluded.
use ink_runtime::Event;
use ink_test::{SceneApp, command};
use serde_json::json;
use std::time::{Duration, Instant};

fn wait_for(app: &mut SceneApp, label: &str) {
    app.pump_until(|app| {
        app.engine.list_viewports_ready()
            && app.engine.scene().text.iter().any(|run| run.text == label)
    });
}

fn scroll(app: &mut SceneApp) -> serde_json::Value {
    let first = "Even 0 at 0";
    let (_, x, y) = app.visible_label(first);
    let stride = app.visible_label("Odd 1 at 1").2 - y;
    let before = app.tap(x, y)["rendered"].as_u64().unwrap();
    let mut windows = 0;
    let mut commits = 0;
    let mut late_frames = 0;
    for step in 0..240 {
        let deadline = Instant::now() + Duration::from_millis(8);
        assert!(
            app.engine
                .scroll_by(if step < 120 { stride } else { -stride })
        );
        loop {
            let events = app.tree.viewport_events(&mut app.engine).unwrap();
            if app.native_list_creates > 0 {
                assert!(events.is_empty(), "compiled scroll sent {events:?}");
            }
            for event in events {
                if event["name"] == "onWindow" {
                    windows += 1;
                }
                app.runtime.send(event.to_string()).unwrap();
            }
            match app
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(Event::Commit(commit)) => {
                    commits += 1;
                    app.tree.apply(commit, &mut app.engine).unwrap();
                }
                Ok(Event::Error(error)) => panic!("{error}"),
                Ok(Event::Stopped) => panic!("runtime stopped during the scroll"),
                Ok(_) => {}
                Err(_) => break,
            }
        }
        if !app.engine.list_viewports_ready() {
            late_frames += 1;
        }
        if step == 119 {
            app.visible_label("Even 120 at 120");
        }
    }
    wait_for(app, first);
    let selected = app.tap(x, y);
    assert_eq!(selected["key"], "0");
    json!({
        "steps": 240,
        "window_events": windows,
        "commits": commits,
        "render_calls": selected["rendered"].as_u64().unwrap() - before,
        "late_frames": late_frames,
    })
}

fn main() {
    let started = Instant::now();
    let mut app = SceneApp::new("collection");
    let mode = match std::env::args().nth(1).as_deref() {
        Some("--packed") => "packed",
        Some("--asset") => "asset",
        Some("--compiled") => "compiled",
        Some("--plain") => "plain",
        None => "variable",
        _ => panic!("expected --plain, --compiled, --packed or --asset"),
    };
    command(&app.runtime, mode);
    let first = "Even 0 at 0";
    let million = mode == "packed" && std::env::var("INK_BENCH_MILLION").as_deref() == Ok("1");
    // The six-digit index wraps onto a second line at the phone's width.
    let (last, last_index) = if million {
        ("Odd 999999 at", "999999")
    } else {
        ("Odd 99999 at 99999", "99999")
    };
    wait_for(&mut app, first);
    assert_eq!(
        app.native_list_creates,
        usize::from(matches!(mode, "compiled" | "asset" | "packed"))
    );
    let open_ns = started.elapsed().as_nanos();
    if std::env::args().any(|arg| arg == "--open-only") {
        println!("{}", json!({ "open_ns": open_ns }));
        return;
    }
    let (_, x, y) = app.visible_label(first);
    let initial = app.tap(x, y);
    assert_eq!(initial["key"], "0");
    let mut edits = Vec::new();
    for i in 0..24 {
        let started = Instant::now();
        let edit = i % 2 == 0;
        command(&app.runtime, if edit { "first" } else { "restore" });
        wait_for(&mut app, if edit { "Edited at 0" } else { first });
        if i >= 4 {
            edits.push(started.elapsed().as_nanos());
        }
    }
    let mut jumps = Vec::new();
    for i in 0..54 {
        let (delta, label, key) = if i % 2 == 0 {
            (f32::MAX, last, last_index)
        } else {
            (-f32::MAX, first, "0")
        };
        let started = Instant::now();
        assert!(app.engine.scroll_by(delta));
        wait_for(&mut app, label);
        let elapsed = started.elapsed().as_nanos();
        let (_, x, y) = app.visible_label(label);
        let selected = app.tap(x, y);
        assert_eq!(selected["key"], key);
        assert_eq!(selected["index"], key.parse::<usize>().unwrap());
        if i >= 4 {
            jumps.push(elapsed);
        }
    }
    println!(
        "{}",
        json!({
            "open_ns": open_ns,
            "native_lists": app.native_list_creates,
            "initial_render_calls": initial["rendered"],
            "edit_ns": edits,
            "jump_to_ready_ns": jumps,
            "scroll": scroll(&mut app),
        })
    );
}
