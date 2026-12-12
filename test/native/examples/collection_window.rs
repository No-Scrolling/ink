//! Time the QuickJS-to-scene path. The Android compositor and GPU are excluded.
use ink_test::SceneApp;
use serde_json::json;
use std::time::Instant;

fn wait_for(app: &mut SceneApp, label: &str) {
    app.pump_until(|app| {
        app.engine.list_viewports_ready()
            && app.engine.scene().text.iter().any(|run| run.text == label)
    });
}

fn main() {
    let started = Instant::now();
    let mut app = SceneApp::new("collection");
    let first = "Even 0 at 0";
    let last = "Odd 99999 at 99999";
    wait_for(&mut app, first);
    let open_ns = started.elapsed().as_nanos();
    let (_, x, y) = app.visible_label(first);
    let initial = app.tap(x, y);
    assert_eq!(initial["key"], "0");
    let mut jumps = Vec::new();
    for i in 0..54 {
        let (delta, label, key) = if i % 2 == 0 {
            (f32::MAX, last, "99999")
        } else {
            (-f32::MAX, first, "0")
        };
        let started = Instant::now();
        assert!(app.engine.scroll_by(delta));
        wait_for(&mut app, label);
        let elapsed = started.elapsed().as_nanos();
        let (_, x, y) = app.visible_label(label);
        assert_eq!(app.tap(x, y)["key"], key);
        if i >= 4 {
            jumps.push(elapsed);
        }
    }
    println!(
        "{}",
        json!({
            "open_ns": open_ns,
            "initial_render_calls": initial["rendered"],
            "jump_to_ready_ns": jumps,
        })
    );
}
