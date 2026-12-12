use ink_protocol::Operation;
use ink_runtime::Event;
use ink_test::{SceneApp, WAIT, command, next_event};
use serde_json::json;
use std::time::Instant;

#[path = "support/canvas.rs"]
mod canvas;

#[path = "support/collection.rs"]
mod collection;

fn list() -> SceneApp {
    let mut app = SceneApp::new("lists");
    app.pump_until(|app| app.labels().iter().any(|label| label == "A: Item 0"));
    assert_eq!(
        app.native_list_creates, 1,
        "fixture must exercise the compiler's native list transform"
    );
    app
}

#[test]
fn bulk_append_preserves_the_original_rows_and_new_indices() {
    let mut app = list();
    command(&app.runtime, "append-bulk");
    app.pump_until(|app| app.native_list_update.is_some());
    let patch = app.native_list_update.as_ref().unwrap();
    assert_eq!(patch["itemSplice"]["index"], 2000);
    assert_eq!(patch["itemSplice"]["items"].as_array().unwrap().len(), 2000);
    assert!(app.labels().contains(&"A: Item 0".into()));
    assert!(app.engine.scroll_by(10_000_000.0));
    app.refresh();
    let (_, x, y) = app.visible_label("A: Extra 1999");
    assert_eq!(app.tap(x, y), json!({"type":"selected","index":3999,"key":"extra-1999",
            "prefix":"A","label":"Extra 1999"}));
}

#[test]
fn bulk_refresh_over_one_mib_publishes_one_consistent_list_and_live_actions() {
    let mut app = list();
    command(&app.runtime, "bulk");
    app.pump_until(|app| app.labels().iter().any(|label| label == "A: Bulk 0"));
    let patch = app.native_list_update.as_ref().unwrap();
    assert_eq!(patch["itemChanges"].as_array().unwrap().len(), 2000);
    assert_eq!(patch["itemIndices"][1999], 1999);
    assert_eq!(patch["itemChanges"][1999]["key"], "1999");
    assert!(app.engine.scroll_by(10_000_000.0));
    app.refresh();
    let (_, x, y) = app.visible_label("A: Bulk 1999");
    assert_eq!(
        app.tap(x, y),
        json!({"type":"selected","index":1999,"key":"1999","prefix":"A",
               "label":"Bulk 1999"})
    );
}

#[test]
fn compiled_list_scrolls_thousands_of_rows_with_bounded_scene_and_no_js_window_events() {
    let mut app = list();
    for _ in 0..50 {
        assert!(app.engine.scroll_by(1800.0));
        assert!(
            app.tree
                .viewport_events(&mut app.engine)
                .unwrap()
                .is_empty()
        );
        assert!(app.engine.list_viewports_ready());
        assert!(
            app.labels().len() < 100,
            "offscreen rows leaked into the scene"
        );
        assert!(
            app.tree.memory_diagnostics()["host_nodes"]
                .as_u64()
                .unwrap()
                < 250
        );
    }
    let (label, x, y) = app.visible_label("A: Item ");
    let index: usize = label.strip_prefix("A: Item ").unwrap().parse().unwrap();
    assert!(index > 500);
    assert_eq!(
        app.tap(x, y),
        json!({"type":"selected", "key":index.to_string(), "index":index, "prefix":"A", "label":format!("Item {index}")})
    );
}

#[test]
fn changed_captured_state_updates_native_rows_and_their_event_closures() {
    let mut app = list();
    app.runtime
        .send(json!({"type":"test", "command":"prefix", "value":"B"}).to_string())
        .unwrap();
    app.pump_until(|app| app.labels().iter().any(|label| label == "B: Item 0"));
    let (_, x, y) = app.visible_label("B: Item 0");
    assert_eq!(
        app.tap(x, y),
        json!({"type":"selected", "key":"0", "index":0, "prefix":"B", "label":"Item 0"})
    );
    assert_eq!(app.native_list_creates, 1);
}

#[test]
fn replacing_an_item_in_place_updates_its_row_and_press_without_touching_neighbours() {
    let mut app = list();
    let revision = app.engine.scene().revision;
    app.runtime
        .send(json!({"type":"test", "command":"rename", "key":"1", "value":"Renamed"}).to_string())
        .unwrap();
    app.pump_until(|app| app.engine.scene().revision > revision);
    let labels = app.labels();
    assert!(labels.iter().any(|label| label == "A: Renamed"), "{labels:?}");
    assert!(!labels.iter().any(|label| label == "A: Item 1"), "{labels:?}");
    assert!(labels.iter().any(|label| label == "A: Item 0") && labels.iter().any(|label| label == "A: Item 2"));
    let (_, x, y) = app.visible_label("A: Renamed");
    assert_eq!(
        app.tap(x, y),
        json!({"type":"selected", "key":"1", "index":1, "prefix":"A", "label":"Renamed"})
    );
    let (_, x, y) = app.visible_label("A: Item 2");
    assert_eq!(
        app.tap(x, y),
        json!({"type":"selected", "key":"2", "index":2, "prefix":"A", "label":"Item 2"})
    );
    assert_eq!(app.native_list_creates, 1);
}

#[test]
fn prepending_and_deleting_above_the_viewport_preserve_the_visible_anchor() {
    let mut app = list();
    app.engine.scroll_by(25000.0);
    app.refresh();
    let (label, _, before_y) = app.visible_label("A: Item ");
    let index: usize = label.strip_prefix("A: Item ").unwrap().parse().unwrap();
    let previous_commits = app.engine.scene().revision;
    command(&app.runtime, "prepend");
    app.pump_until(|app| app.engine.scene().revision > previous_commits);
    let patch = app.native_list_update.as_ref().unwrap();
    assert_eq!(patch["itemSplice"]["index"], 0);
    assert_eq!(patch["itemSplice"]["remove"], 0);
    assert_eq!(patch["itemSplice"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(patch["itemSplice"]["items"][0]["key"], "new");
    assert!(!patch.contains_key("itemKeys") && !patch.contains_key("items"));
    let (after, x, after_y) = app.visible_label(&label);
    assert_eq!(after, label);
    assert!(
        (before_y - after_y).abs() <= 1.0,
        "visible anchor moved from {before_y} to {after_y}"
    );
    assert_eq!(
        app.tap(x, after_y),
        json!({"type":"selected", "key":index.to_string(), "index":index+1, "prefix":"A", "label":format!("Item {index}")})
    );
    let revision = app.engine.scene().revision;
    app.runtime
        .send(json!({"type":"test", "command":"remove", "key":"new"}).to_string())
        .unwrap();
    app.pump_until(|app| app.engine.scene().revision > revision);
    let patch = app.native_list_update.as_ref().unwrap();
    assert_eq!(patch["itemSplice"], json!({"index":0, "remove":1, "items":[]}));
    assert!(!patch.contains_key("itemKeys") && !patch.contains_key("items"));
    let (_, x, restored_y) = app.visible_label(&label);
    assert!((before_y - restored_y).abs() <= 1.0);
    assert!(app.engine.list_viewports_ready());
    assert!(app.labels().len() < 100);
    assert_eq!(
        app.tap(x, restored_y),
        json!({"type":"selected", "key":index.to_string(), "index":index, "prefix":"A", "label":format!("Item {index}")})
    );
}

#[test]
fn shifting_rows_between_list_edges_preserves_the_visible_anchor_in_one_commit() {
    let mut app = list();
    app.engine.scroll_by(25000.0);
    app.refresh();
    let (anchor, _, before_y) = app.visible_label("A: Item ");

    command(&app.runtime, "slide");
    let Event::Commit(commit) = next_event(&app.events, Instant::now() + WAIT) else {
        panic!("expected a native commit for the edge edits");
    };
    let updates: Vec<_> = commit.0.iter()
        .filter_map(|op| match op {
            Operation::Update { props, .. } if props.contains_key("keyField") => Some(props),
            _ => None,
        })
        .collect();
    assert_eq!(updates.len(), 2);
    assert_eq!(updates[0]["itemSplice"], json!({"index":1999,"remove":1,"items":[]}));
    assert_eq!(updates[1]["itemSplice"]["index"], 0);
    assert_eq!(updates[1]["itemSplice"]["remove"], 0);
    assert_eq!(updates[1]["itemSplice"]["items"][0]["key"], "new");
    assert!(updates.iter().all(|props| !props.contains_key("itemKeys") && !props.contains_key("items")));
    app.tree.apply(commit, &mut app.engine).unwrap();
    app.refresh();
    let (_, _, after_y) = app.visible_label(&anchor);
    assert!((after_y - before_y).abs() <= 1.0);

    app.engine.scroll_by(f32::MAX);
    app.refresh();
    assert!(app.labels().iter().any(|label| label == "A: Item 1998"));
    assert!(!app.labels().iter().any(|label| label == "A: Item 1999"));
    command(&app.runtime, "restore");
    app.pump_until(|app| app.labels().iter().any(|label| label == "A: Item 1999"));
    app.engine.scroll_by(-f32::MAX);
    app.refresh();
    assert!(app.labels().iter().any(|label| label == "A: Item 0"));
    assert!(!app.labels().iter().any(|label| label == "A: New item"));
}

#[test]
fn shifting_rows_toward_the_list_head_removes_before_inserting() {
    let mut app = list();
    command(&app.runtime, "rotate");
    let Event::Commit(commit) = next_event(&app.events, Instant::now() + WAIT) else {
        panic!("expected a native commit for the edge edits");
    };
    let splices: Vec<_> = commit.0.iter()
        .filter_map(|op| match op {
            Operation::Update { props, .. } => props.get("itemSplice").cloned(),
            _ => None,
        })
        .collect();
    // A full list must shrink before it grows, so the head removal comes first.
    assert_eq!(splices.len(), 2);
    assert_eq!(splices[0], json!({"index":0,"remove":1,"items":[]}));
    assert_eq!(splices[1]["index"], 1999);
    assert_eq!(splices[1]["remove"], 0);
    assert_eq!(splices[1]["items"][0]["key"], "new");
    app.tree.apply(commit, &mut app.engine).unwrap();
    app.refresh();
    assert!(app.labels().iter().any(|label| label == "A: Item 1"));
    assert!(!app.labels().iter().any(|label| label == "A: Item 0"));
    app.engine.scroll_by(f32::MAX);
    app.refresh();
    let labels = app.labels();
    assert!(labels.iter().any(|label| label == "A: Item 1999"));
    assert!(labels.iter().any(|label| label == "A: New item"));
}

#[test]
fn shifting_list_edges_reconciles_a_changed_row_in_the_shared_range() {
    let mut app = list();
    command(&app.runtime, "slide-with-rename");
    app.pump_until(|app| app.labels().iter().any(|label| label == "A: Renamed"));
    let labels = app.labels();
    assert!(labels.iter().any(|label| label == "A: New item"));
    assert!(labels.iter().any(|label| label == "A: Item 0"));
    assert!(!labels.iter().any(|label| label == "A: Item 1"));
    let (_, x, y) = app.visible_label("A: Renamed");
    assert_eq!(app.tap(x, y), json!({"type":"selected", "key":"1", "index":2, "prefix":"A", "label":"Renamed"}));
}

#[test]
fn shifting_list_edges_rejects_a_duplicate_key_in_the_shared_range() {
    let app = list();
    command(&app.runtime, "slide-with-duplicate");
    match next_event(&app.events, Instant::now() + WAIT) {
        Event::Error(error) => assert!(error.contains("List keys must be unique strings"), "{error}"),
        Event::Commit(_) => panic!("duplicate key reached the native tree"),
        _ => panic!("expected a duplicate key error"),
    }
}

#[test]
fn moving_the_visible_anchor_in_one_splice_batch_matches_full_reconciliation() {
    let move_anchor = |batched| {
        let mut app = list();
        let (_, _, first_y) = app.visible_label("A: Item 0");
        let (_, _, second_y) = app.visible_label("A: Item 1");
        let viewport_top = app.engine.scene().scroll_clip.unwrap().y;
        app.engine
            .scroll_by(20.0 * (second_y - first_y) + first_y - viewport_top - 6.0);
        app.refresh();
        let label = "A: Item 20";
        let (before, _, before_y) = app.visible_label(label);
        assert_eq!(before, label);
        assert_eq!(app.visible_label("A: Item ").0, label);

        command(&app.runtime, if batched { "move-batched" } else { "move" });
        let Event::Commit(commit) = next_event(&app.events, Instant::now() + WAIT) else {
            panic!("expected a native commit for the move");
        };
        let updates: Vec<_> = commit.0.iter()
            .filter_map(|op| match op {
                Operation::Update { props, .. } if props.contains_key("keyField") => Some(props),
                _ => None,
            })
            .collect();
        if batched {
            assert_eq!(updates.len(), 2, "both splices must reach one native commit");
            assert_eq!(updates[0]["itemSplice"], json!({"index":20,"remove":1,"items":[]}));
            let insert = &updates[1]["itemSplice"];
            assert_eq!(insert["index"], 10);
            assert_eq!(insert["remove"], 0);
            assert_eq!(insert["items"][0]["key"], "20");
        } else {
            assert_eq!(updates.len(), 1);
            assert_eq!(updates[0]["itemKeys"][10], "20");
        }
        app.tree.apply(commit, &mut app.engine).unwrap();
        app.refresh();
        assert!(app.engine.list_viewports_ready());
        let scene = app.engine.scene();
        let run = scene.text.iter().find(|run| run.text == label).unwrap();
        let after_y = run.rect.y + run.rect.height / 2.0 + scene.scroll_origin - scene.scroll_offset;
        assert!((after_y - before_y).abs() <= 1.0, "anchor moved from {before_y} to {after_y}");
        let selected = app.tap(run.rect.x + run.rect.width / 2.0, after_y);
        assert_eq!(selected["key"], "20");
        assert_eq!(selected["index"], 10);
        after_y
    };
    let full_y = move_anchor(false);
    let delta_y = move_anchor(true);
    assert!((full_y - delta_y).abs() <= 1.0);
}

#[test]
fn inserting_between_rows_sends_only_the_insert_and_updates_visible_order() {
    let mut app = list();
    app.engine.scroll_by(app.engine.scroll_max() / 2.0);
    app.refresh();
    command(&app.runtime, "insert");
    app.pump_until(|app| app.labels().iter().any(|label| label == "A: Middle item"));
    let patch = app.native_list_update.as_ref().unwrap();
    assert_eq!(patch["itemSplice"]["index"], 1000);
    assert_eq!(patch["itemSplice"]["remove"], 0);
    assert_eq!(patch["itemSplice"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(patch["itemSplice"]["items"][0]["key"], "middle");
    assert!(!patch.contains_key("itemKeys") && !patch.contains_key("items"));
    let labels = app.labels();
    let start = labels.iter().position(|label| label == "A: Item 998").unwrap();
    assert_eq!(
        &labels[start..start + 5],
        ["A: Item 998", "A: Item 999", "A: Middle item", "A: Item 1000", "A: Item 1001"],
    );
    let (_, x, y) = app.visible_label("A: Item 1000");
    assert_eq!(
        app.tap(x, y),
        json!({"type":"selected", "key":"1000", "index":1001, "prefix":"A", "label":"Item 1000"})
    );
}

#[test]
fn reversed_rows_dispatch_the_current_item_and_index() {
    let mut app = list();
    let revision = app.engine.scene().revision;
    command(&app.runtime, "reverse");
    app.pump_until(|app| app.engine.scene().revision > revision);
    let patch = app.native_list_update.as_ref().unwrap();
    let keys = patch["itemKeys"].as_array().unwrap();
    assert_eq!(keys.len(), 2000);
    assert_eq!(keys[0], "1999");
    assert_eq!(keys[1999], "0");
    assert!(!patch.contains_key("itemSplice"));
    app.engine.scroll_by(-f32::MAX);
    app.refresh();
    assert!(app.labels().iter().any(|label| label == "A: Item 1999"));
    let (_, x, y) = app.visible_label("A: Item 1999");
    assert_eq!(
        app.tap(x, y),
        json!({"type":"selected", "key":"1999", "index":0, "prefix":"A", "label":"Item 1999"})
    );
}

#[test]
fn emptying_a_native_list_releases_rows_actions_and_scroll_extent() {
    let mut app = list();
    command(&app.runtime, "empty");
    app.pump_until(|app| {
        !app.labels()
            .iter()
            .any(|label| label.starts_with("A: Item "))
    });
    assert_eq!(app.engine.scene().scroll_max, 0.0);
    assert!(app.engine.list_viewports_ready());
    assert!(
        app.tree.memory_diagnostics()["host_nodes"]
            .as_u64()
            .unwrap()
            < 10
    );
    assert!(!app.engine.tap(100.0, 200.0));
    assert!(app.engine.take_native_request().is_none());
}

#[test]
fn quickjs_proxy_items_fall_back_to_react_and_remain_interactive() {
    let mut app = list();
    command(&app.runtime, "proxy");
    app.pump_until(|app| app.labels().iter().any(|label| label == "A: Proxy item"));
    let (_, x, y) = app.visible_label("A: Proxy item");
    assert_eq!(
        app.tap(x, y),
        json!({"type":"selected", "key":"proxy", "index":0, "prefix":"A", "label":"Proxy item"})
    );
    assert_eq!(
        app.native_list_creates, 1,
        "Proxy input should replace the existing NativeList with React List"
    );
}

#[test]
fn updating_a_held_rows_closure_preserves_its_press_identity() {
    let mut app = list();
    let (_, x, y) = app.visible_label("A: Item 0");
    app.engine.pointer_down(1, x, y);
    app.runtime
        .send(json!({"type":"test", "command":"prefix", "value":"B"}).to_string())
        .unwrap();
    app.pump_until(|app| app.labels().contains(&"B: Item 0".into()));
    assert!(app.engine.pointer_up(1, x, y).activated);
    let request = app.engine.take_native_request().unwrap();
    app.runtime
        .send(
            app.tree
                .route_native_message(request.payload().to_owned())
                .unwrap(),
        )
        .unwrap();
    assert_eq!(
        ink_test::message(&app.events, |value| value["type"] == "selected"),
        json!({"type":"selected", "key":"0", "index":0, "prefix":"B", "label":"Item 0"})
    );
}

#[test]
fn removing_a_held_row_does_not_activate_its_replacement() {
    let mut app = list();
    let (_, x, y) = app.visible_label("A: Item 0");
    app.engine.pointer_down(1, x, y);
    app.runtime
        .send(json!({"type":"test", "command":"remove", "key":"0"}).to_string())
        .unwrap();
    app.pump_until(|app| !app.labels().contains(&"A: Item 0".into()));
    assert!(!app.engine.pointer_up(1, x, y).activated);
    assert!(app.engine.take_native_request().is_none());
    let (_, x, y) = app.visible_label("A: Item 1");
    assert_eq!(
        app.tap(x, y),
        json!({"type":"selected", "key":"1", "index":0, "prefix":"A", "label":"Item 1"})
    );
}

fn edit(app: &mut SceneApp, value: &str, selection: usize) -> bool {
    let context: serde_json::Value =
        serde_json::from_str(&app.engine.text_input_context()).unwrap();
    app.engine.edit_text(ink_core::TextEdit::Update(
        json!({"id":context["id"], "text":context["text"], "value":value, "selection":selection})
            .to_string(),
    ))
}

#[test]
fn delayed_react_input_commits_cannot_overwrite_newer_native_keystrokes() {
    let mut app = SceneApp::new("input");
    app.pump_until(|app| !app.engine.text_input_context().is_empty());
    assert!(edit(&mut app, "first", 5));
    let first = app.tree.input_events(&app.engine);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["args"], json!(["first", 1]));
    app.runtime.send(first[0].to_string()).unwrap();
    let deadline = std::time::Instant::now() + ink_test::WAIT;
    let delayed_commit = loop {
        match ink_test::next_event(&app.events, deadline) {
            ink_runtime::Event::Commit(commit) => break commit,
            ink_runtime::Event::Error(error) => panic!("{error}"),
            _ => {}
        }
    };
    assert!(edit(&mut app, "first🙂", 7));
    let second = app.tree.input_events(&app.engine);
    assert_eq!(second[0]["args"], json!(["first🙂", 2]));
    app.tree.apply(delayed_commit, &mut app.engine).unwrap();
    let context: serde_json::Value =
        serde_json::from_str(&app.engine.text_input_context()).unwrap();
    assert_eq!(context["text"], "first🙂");
    assert_eq!(context["cursor"], 7);
    app.runtime.send(second[0].to_string()).unwrap();
    app.pump_until(|app| {
        app.labels()
            .iter()
            .any(|label| label.contains("Echo: first🙂"))
    });
    let submitted = app.tree.submit_event(&app.engine).unwrap();
    assert_eq!(submitted["args"], json!(["first🙂"]));
    app.runtime.send(submitted.to_string()).unwrap();
    assert_eq!(
        ink_test::message(&app.events, |value| value["type"] == "submitted")["value"],
        "first🙂"
    );
}

#[test]
fn native_editor_rejects_a_cursor_inside_a_surrogate_pair_without_mutating_text() {
    let mut app = SceneApp::new("input");
    app.pump_until(|app| !app.engine.text_input_context().is_empty());
    assert!(!edit(&mut app, "🙂", 1));
    let context: serde_json::Value =
        serde_json::from_str(&app.engine.text_input_context()).unwrap();
    assert_eq!(context["text"], "");
    assert!(edit(&mut app, "🙂", 2));
    let context: serde_json::Value =
        serde_json::from_str(&app.engine.text_input_context()).unwrap();
    assert_eq!(context["text"], "🙂");
    assert_eq!(context["cursor"], 2);
}

fn gestures() -> SceneApp {
    let mut app = SceneApp::new("gestures");
    app.engine.set_viewport_scale(1.0);
    app.pump_until(|app| app.labels().iter().any(|label| label == "Log:"));
    app
}

fn deliver(app: &mut SceneApp, expected: &str) {
    let request = app.engine.take_native_request().expect("gesture did not dispatch an event");
    let routed = app.tree.route_native_message(request.payload().to_owned()).unwrap();
    app.runtime.send(routed).unwrap();
    let label = format!("Log: {expected}");
    app.pump_until(|app| app.labels().contains(&label));
}

fn tap(app: &mut SceneApp, (x, y): (f32, f32)) -> bool {
    app.engine.pointer_down(1, x, y);
    app.engine.pointer_up(1, x, y).activated
}

fn drag(app: &mut SceneApp, (x, y): (f32, f32), (dx, dy): (f32, f32)) -> bool {
    app.engine.pointer_down(1, x, y);
    for step in 1..=4 {
        let fraction = step as f32 / 4.0;
        app.engine.pointer_move(1, x + dx * fraction, y + dy * fraction);
    }
    app.engine.pointer_up(1, x + dx, y + dy).activated
}

#[test]
fn a_root_stack_receives_swipes_anywhere_in_the_window_in_their_main_direction() {
    let mut app = gestures();
    // Corners are far from the centred content, so this needs the Stack to fill the window.
    assert!(drag(&mut app, (1000.0, 60.0), (-60.0, 10.0)));
    deliver(&mut app, "swipe left");
    assert!(drag(&mut app, (60.0, 1180.0), (8.0, -70.0)));
    deliver(&mut app, "swipe left, swipe up");
    assert!(drag(&mut app, (60.0, 60.0), (0.0, 55.0)));
    deliver(&mut app, "swipe left, swipe up, swipe down");
    assert!(drag(&mut app, (60.0, 600.0), (45.0, 0.0)));
    deliver(&mut app, "swipe left, swipe up, swipe down, swipe right");
    // Movement past the tap slop but short of the swipe distance is neither a swipe nor a press.
    assert!(!drag(&mut app, (60.0, 600.0), (-25.0, 0.0)));
    assert!(app.engine.take_native_request().is_none());
}

#[test]
fn canvas_rectangles_take_swipes_before_the_stack_around_them() {
    let mut app = gestures();
    let rectangle = app.engine.scene().quads.iter()
        .find(|quad| quad.rect.width == 200.0 && quad.rect.height == 100.0)
        .map(|quad| (quad.rect.x + 100.0, quad.rect.y + 50.0))
        .expect("fixture draws the rectangle");
    assert!(drag(&mut app, rectangle, (0.0, -60.0)));
    deliver(&mut app, "rectangle up");
}

#[test]
fn a_second_tap_calls_on_double_tap_instead_of_on_press() {
    let mut app = gestures();
    let corner = (60.0, 60.0);
    assert!(tap(&mut app, corner));
    deliver(&mut app, "press");
    assert!(tap(&mut app, (corner.0 + 10.0, corner.1)));
    deliver(&mut app, "press, double");
    // The pair is consumed, so the next tap starts a new one.
    assert!(tap(&mut app, corner));
    deliver(&mut app, "press, double, press");

    // Text with only onDoubleTap ignores a single tap and takes it before the Stack.
    let (_, x, y) = app.visible_label("Double tap text");
    assert!(!tap(&mut app, (x, y)));
    assert!(app.engine.take_native_request().is_none());
    assert!(tap(&mut app, (x, y)));
    deliver(&mut app, "press, double, press, text double");

    // With both handlers, the second tap on the text is a double tap rather than another press.
    let (_, x, y) = app.visible_label("Press or double tap");
    assert!(tap(&mut app, (x, y)));
    deliver(&mut app, "press, double, press, text double, both press");
    assert!(tap(&mut app, (x, y)));
    deliver(&mut app, "press, double, press, text double, both press, both double");
    let (_, x, y) = app.visible_label("Double tap text");

    // Taps further apart than the double-tap timeout stay single taps.
    assert!(!tap(&mut app, (x, y)));
    std::thread::sleep(std::time::Duration::from_millis(350));
    assert!(!tap(&mut app, (x, y)));
    assert!(app.engine.take_native_request().is_none());
}

#[test]
fn switching_label_styles_restores_width_alignment_and_number_spacing() {
    let mut app = SceneApp::new("live");
    app.pump_until(|app| app.labels().contains(&"12:03".into()));
    let run = |app: &SceneApp, label: &str| {
        app.engine.scene().text.iter().find(|run| run.text == label).unwrap().clone()
    };
    let first = run(&app, "12:03");
    assert_eq!(first.align, ink_core::TextAlign::Start);
    assert!(first.style.tabular_numbers);
    command(&app.runtime, "hide");
    app.pump_until(|app| app.labels().contains(&"Later".into()));
    let other = run(&app, "Later");
    assert_eq!(other.align, ink_core::TextAlign::End);
    assert!(!other.style.tabular_numbers);
    assert!(other.font_size < first.font_size);
    command(&app.runtime, "show");
    app.pump_until(|app| app.labels().contains(&"12:03".into()));
    assert_eq!(run(&app, "12:03"), first);
}

#[test]
fn playback_expressions_follow_both_inputs_and_clamp_at_safe_integer_limits() {
    let mut app = SceneApp::new("live");
    app.pump_until(|app| app.labels().contains(&"Left 1:58".into()));
    command(&app.runtime, "shorten");
    app.pump_until(|app| app.labels().contains(&"Left 1:03".into()));
    assert!(app.labels().contains(&"0 over".into()));
    assert!(app.labels().contains(&"Double 140".into()));
    command(&app.runtime, "seek");
    app.pump_until(|app| app.labels().contains(&"Left -0:01".into()));
    assert!(app.labels().contains(&"1 over".into()));
    command(&app.runtime, "large");
    app.pump_until(|app| app.labels().join(" ").contains("Double 9007199254740991"));
    assert!(app.labels().contains(&"Renders 1".into()));
}

#[test]
fn packaged_counter_opens_with_a_small_native_screen_and_accepts_input() {
    let source = std::fs::read_to_string(ink_test::fixture_path("scene", "native-action").join("app.js")).unwrap();
    let bytes = ink_runtime::compile(&source, "app.js").unwrap();
    assert!(bytes.len() < 4096, "counter should not carry the React runtime");
    let script = ink_runtime::Script::Load(Box::new(move || ink_runtime::Script::from_bytes(bytes)));
    let (runtime, events) = ink_runtime::AppRuntime::spawn_bundle(script, || {}, None, None, None, None).unwrap();
    let deadline = Instant::now() + WAIT;
    let Event::Commit(commit) = next_event(&events, deadline) else { panic!("expected initial screen"); };
    let mut tree = ink_core::ReactTree::default();
    let mut engine = ink_core::Engine::new();
    engine.set_viewport(1080, 1240);
    tree.apply(commit, &mut engine).unwrap();
    assert!(matches!(next_event(&events, deadline), Event::Ready));
    runtime.send(r#"{"type":"resume"}"#.into()).unwrap();
    assert!(engine.scene().text.iter().any(|run| run.text == "Count: 0"));
    let rect = engine.scene().text.iter().find(|run| run.text == "Increase").unwrap().rect;
    assert!(engine.tap(rect.x + rect.width / 2., rect.y + rect.height / 2.));
    assert!(tree.viewport_events(&mut engine).unwrap().is_empty());
    assert!(engine.scene().text.iter().any(|run| run.text == "Count: 1"));
    assert!(engine.scene().text.iter().any(|run| run.text == "Total: 7"));
    assert!(engine.scene().text.iter().any(|run| run.text == "1 × 4 = 4"));
    let rect = engine.scene().text.iter().find(|run| run.text == "Discount").unwrap().rect;
    assert!(engine.tap(rect.x + rect.width / 2., rect.y + rect.height / 2.));
    assert!(tree.viewport_events(&mut engine).unwrap().is_empty());
    assert!(engine.scene().text.iter().any(|run| run.text == "Total: 6"));
    assert!(engine.scene().text.iter().any(|run| run.text == "1 × 3 = 3"));
}

#[test]
fn compiled_counter_does_not_wait_for_a_javascript_callback() {
    let mut app = SceneApp::new("native-action");
    app.pump_until(|app| app.labels().contains(&"Count: 0".into()));
    app.runtime.stop();
    for expected in ["Count: 1", "Count: 2"] {
        let (_, x, y) = app.visible_label("Increase");
        app.engine.pointer_down(1, x, y);
        assert!(app.engine.pointer_up(1, x, y).changed);
        app.refresh();
        assert!(app.engine.take_native_request().is_none());
        assert!(app.labels().contains(&expected.into()));
    }
}

#[test]
fn ordinary_counter_preserves_javascript_number_rounding_and_formatting() {
    let mut app = SceneApp::new("native-action");
    app.pump_until(|app| app.labels().contains(&"9007199254740991".into()));
    app.runtime.stop();
    // At 2^53 a second increment rounds back to the same representable number.
    for _ in 0..2 {
        let (_, x, y) = app.visible_label("Add one");
        assert!(app.engine.tap(x, y));
        app.refresh();
        assert!(app.labels().contains(&"9007199254740992".into()));
        assert!(app.labels().contains(&"9.007199254740992e+21".into()));
    }
}

#[test]
fn compiled_toggles_keep_labels_in_sync_with_javascript_stopped() {
    let mut app = SceneApp::new("native-toggle");
    app.pump_until(|app| app.labels().contains(&"Library: Missing".into()));
    app.runtime.stop();
    for (press, library, like, mute) in [
        ("Like", "Library: Saved", "Unlike", "Unmute"),
        ("Unmute", "Library: Saved", "Unlike", "Mute"),
        ("Unlike", "Library: Missing", "Like", "Mute"),
        ("Like", "Library: Saved", "Unlike", "Mute"),
        ("Remove", "Library: Missing", "Like", "Mute"),
        ("Mute", "Library: Missing", "Like", "Unmute"),
    ] {
        let (_, x, y) = app.visible_label(press);
        assert!(app.engine.tap(x, y), "tap {press} ({x},{y})");
        app.refresh();
        assert!(app.engine.take_native_request().is_none());
        let labels = app.labels();
        for expected in [library, like, mute] {
            assert!(labels.iter().any(|s| s == expected), "after {press}: {labels:?}");
        }
    }
}

#[test]
fn native_buttons_update_the_scene_with_javascript_stopped() {
    let mut app = SceneApp::new("live");
    app.pump_until(|app| app.labels().contains(&"Back two".into()));
    command(&app.runtime, "seek");
    app.pump_until(|app| app.labels().contains(&"Current 71".into()));
    app.runtime.stop();
    let (_, x, y) = app.visible_label("Disabled");
    app.engine.pointer_down(1, x, y);
    assert!(!app.engine.pointer_up(1, x, y).activated);
    for expected in ["Current 69", "Current 67"] {
        let (_, x, y) = app.visible_label("Back two");
        app.engine.pointer_down(1, x, y);
        let outcome = app.engine.pointer_up(1, x, y);
        assert!(outcome.changed && outcome.activated);
        app.refresh();
        assert!(app.engine.take_native_request().is_none());
        assert!(app.labels().contains(&expected.into()));
    }
    assert!(app.labels().contains(&"Left 0:58".into()));
    assert!(app.labels().contains(&"Renders 1".into()));
}

#[test]
fn live_text_updates_all_subscribers_without_rendering_and_survives_remount() {
    let mut app = SceneApp::new("live");
    app.pump_until(|app| app.labels().iter().any(|s| s == "7 tracks"));
    command(&app.runtime, "change");
    app.pump_until(|app| app.labels().iter().any(|s| s == "Current -42"));
    assert!(app.labels().contains(&"-42 tracks".into()));
    assert!(app.labels().contains(&"Renders 1".into()));
    command(&app.runtime, "hide");
    app.pump_until(|app| !app.labels().contains(&"-42 tracks".into()));
    command(&app.runtime, "show");
    app.pump_until(|app| app.labels().contains(&"-42 tracks".into()));
    assert!(app.labels().contains(&"Current -42".into()));
}
