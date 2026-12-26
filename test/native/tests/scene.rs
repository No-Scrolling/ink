use ink_protocol::Operation;
use ink_runtime::Event;
use ink_test::{SceneApp, WAIT, command, next_event};
use serde_json::{Value, json};
use std::time::Instant;

#[path = "support/canvas.rs"]
mod canvas;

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
        .send(ink_test::parsed(json!({"type":"test", "command":"prefix", "value":"B"})))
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
        .send(ink_test::parsed(json!({"type":"test", "command":"rename", "key":"1", "value":"Renamed"})))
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
        .send(ink_test::parsed(json!({"type":"test", "command":"remove", "key":"new"})))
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
            Operation::Update { props, .. } if props.contains_key(ink_protocol::prop!("keyField")) => Some(ink_test::object(props)),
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
            Operation::Update { props, .. } => ink_test::object(props).get("itemSplice").cloned(),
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
                Operation::Update { props, .. } if props.contains_key(ink_protocol::prop!("keyField")) => Some(ink_test::object(props)),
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
fn rows_that_change_come_and_go_in_one_update_end_in_the_order_of_the_items() {
    let mut app = list();
    let mut seed = 7_u32;
    let mut random = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % below
    };
    let mut items: Vec<(String, String)> = (0..40).map(|id| (format!("n{id}"), format!("Row {id}"))).collect();
    let mut made = items.len();
    let mut mixed = 0;
    for step in 0..300 {
        for _ in 0..random(3) {
            let at = random(items.len());
            items[at].1 = format!("Row {at} of step {step}");
        }
        for _ in 0..=random(2) {
            let at = [0, items.len(), random(items.len())][random(3)];
            let count = random(3) + 1;
            if random(2) == 0 && items.len() > 30 {
                items.drain(at.min(items.len() - count)..(at + count).min(items.len()));
            } else {
                items.splice(at..at, (made..made + count).map(|id| (format!("n{id}"), format!("Row {id}"))));
                made += count;
            }
        }
        if random(12) == 0 {
            let (from, to) = (random(items.len()), random(items.len()));
            items.swap(from, to);
        }
        items.truncate(60);
        app.runtime.send(ink_test::parsed(json!({"type":"test", "command":"show",
            "items":items.iter().map(|(id, label)| json!({"id":id, "label":label})).collect::<Vec<_>>()}))).unwrap();
        let Event::Commit(commit) = next_event(&app.events, Instant::now() + WAIT) else {
            panic!("expected a native commit for step {step}");
        };
        let sent = |field: &str| commit.0.iter().any(|op| match op {
            Operation::Update { props, .. } => ink_test::object(props).get(field)
                .is_some_and(|value| value.as_array().is_none_or(|rows| !rows.is_empty())),
            _ => false,
        });
        mixed += usize::from(sent("itemSplice") && sent("itemChanges"));
        app.tree.apply(commit, &mut app.engine).unwrap();

        let expected: Vec<_> = items.iter().map(|(_, label)| format!("A: {label}")).collect();
        let shown = |app: &SceneApp| app.labels().into_iter().filter(|label| label.starts_with("A: ")).collect::<Vec<_>>();
        app.engine.scroll_by(-f32::MAX);
        app.refresh();
        let labels = shown(&app);
        assert!(labels.len() > 5 && expected.starts_with(&labels), "step {step}: {labels:?} at the start of {expected:?}");
        app.engine.scroll_by(f32::MAX);
        app.refresh();
        let labels = shown(&app);
        assert!(labels.len() > 5 && expected.ends_with(&labels), "step {step}: {labels:?} at the end of {expected:?}");
        let (visible, x, y) = app.visible_label("A: ");
        let index = expected.iter().position(|label| *label == visible).unwrap();
        let (id, label) = &items[index];
        assert_eq!(app.tap(x, y), json!({"type":"selected", "key":id, "index":index, "prefix":"A", "label":label}));
    }
    assert!(mixed > 50, "only {mixed} updates sent insertions or removals together with changed rows");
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
        .send(ink_test::parsed(json!({"type":"test", "command":"prefix", "value":"B"})))
        .unwrap();
    app.pump_until(|app| app.labels().contains(&"B: Item 0".into()));
    assert!(app.engine.pointer_up(1, x, y).activated);
    let request = app.engine.take_native_request().unwrap();
    app.runtime
        .send(
            app.tree
                .route_native_message(request.event().expect("an event"))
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
        .send(ink_test::parsed(json!({"type":"test", "command":"remove", "key":"0"})))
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
    assert_eq!(ink_test::json_value(&first[0])["args"], json!(["first", 1]));
    app.runtime.send(first[0].clone()).unwrap();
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
    assert_eq!(ink_test::json_value(&second[0])["args"], json!(["first🙂", 2]));
    app.tree.apply(delayed_commit, &mut app.engine).unwrap();
    let context: serde_json::Value =
        serde_json::from_str(&app.engine.text_input_context()).unwrap();
    assert_eq!(context["text"], "first🙂");
    assert_eq!(context["cursor"], 7);
    app.runtime.send(second[0].clone()).unwrap();
    app.pump_until(|app| {
        app.labels()
            .iter()
            .any(|label| label.contains("Echo: first🙂"))
    });
    let submitted = app.tree.submit_event(&app.engine).unwrap();
    assert_eq!(ink_test::json_value(&submitted)["args"], json!(["first🙂"]));
    app.runtime.send(submitted).unwrap();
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

#[test]
fn a_password_draws_dots_and_keeps_the_cursor_on_its_characters() {
    let mut app = SceneApp::new("input");
    app.pump_until(|app| !app.engine.text_input_context().is_empty());
    let (_, x, y) = app.visible_label("Password");
    app.engine.pointer_down(1, x, y);
    app.engine.pointer_up(1, x, y);
    assert_eq!(app.engine.text_input_mode(), ink_core::TextInputMode::Password);
    assert!(edit(&mut app, "aé🙂b", 5));
    assert!(app.labels().contains(&"••••".into()));
    assert!(!app.labels().iter().any(|label| label.contains("é")));
    let caret = app.engine.text_input_caret().unwrap();
    // A tap past the text puts the cursor after the last character, and one on its left before the first.
    app.engine.pointer_down(1, caret.x + 60.0, y);
    app.engine.pointer_up(1, caret.x + 60.0, y);
    let cursor = |app: &SceneApp| serde_json::from_str::<serde_json::Value>(&app.engine.text_input_context()).unwrap()["cursor"].clone();
    assert_eq!(cursor(&app), 5);
    let (run, end) = (app.engine.scene().text.iter().find(|run| &*run.text == "••••").unwrap().rect, caret.x);
    let dot = (end - run.x) / 4.0;
    app.engine.pointer_down(1, run.x + dot * 3.0, y);
    app.engine.pointer_up(1, run.x + dot * 3.0, y);
    // Three characters in, of which the last takes two UTF-16 units.
    assert_eq!(cursor(&app), 4);
}

fn gestures() -> SceneApp {
    let mut app = SceneApp::new("gestures");
    app.engine.set_viewport_scale(1.0);
    app.pump_until(|app| app.labels().iter().any(|label| label == "Log:"));
    app
}

fn deliver(app: &mut SceneApp, expected: &str) {
    let request = app.engine.take_native_request().expect("gesture did not dispatch an event");
    let routed = app.tree.route_native_message(request.event().expect("an event")).unwrap();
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
fn text_with_gestures_can_change_thousands_of_times() {
    let mut app = gestures();
    for count in 1..=4000 {
        command(&app.runtime, "count");
        let label = format!("Count {count}");
        app.pump_until(|app| app.labels().contains(&label));
    }

    let (_, x, y) = app.visible_label("Count ");
    assert!(!tap(&mut app, (x, y)));
    assert!(tap(&mut app, (x, y)));
    deliver(&mut app, "tapped 4000");
    assert!(drag(&mut app, (x, y), (-60.0, 0.0)));
    deliver(&mut app, "tapped 4000, swiped left 4000");
    app.engine.pointer_down(1, x, y);
    assert!(app.engine.pointer_long_press(1, x, y).activated);
    app.engine.pointer_up(1, x, y);
    deliver(&mut app, "tapped 4000, swiped left 4000, held 4000");
}

struct Parts {
    seed: u32,
    made: usize,
}

impl Parts {
    fn random(&mut self, below: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as usize % below
    }

    fn make(&mut self, depth: usize) -> Value {
        self.made += 1;
        let kind = if depth == 0 { "stack" } else { ["stack", "text", "extra", "hidden"][self.random(4)] };
        let mut part = json!({"id":format!("p{}", self.made), "kind":kind, "label":format!("Part {}", self.made), "press":self.random(2) == 0});
        let children: Vec<_> = if kind == "stack" && depth < 4 { (0..self.random(4) + 1).map(|_| self.make(depth + 1)).collect() } else { Vec::new() };
        part["children"] = json!(children);
        for _ in 0..3 { self.change_property(&mut part); }
        part
    }

    fn change_property(&mut self, part: &mut Value) {
        let (name, values) = [
            ("gap", json!([null, 0, 12, 40])), ("size", json!([null, 20, 28, 45])), ("weight", json!([null, "light", "regular"])),
            ("align", json!([null, "start", "center", "end"])), ("lines", json!([null, 1, 2])), ("press", json!([true, false])),
            ("label", json!(["Short", "", "A longer label that needs more than one line of the screen when its text is large"])),
        ][self.random(7)].clone();
        let value = values[self.random(values.as_array().unwrap().len())].clone();
        if value.is_null() { part.as_object_mut().unwrap().remove(name); } else { part[name] = value; }
    }

    fn change(&mut self, part: &mut Value, depth: usize) {
        if self.random(3) == 0 { self.change_property(part); }
        if part["kind"] != "stack" { return; }
        let children = part["children"].as_array_mut().unwrap();
        match self.random(8) {
            0 if depth < 4 => { let at = self.random(children.len() + 1); children.insert(at, self.make(depth + 1)); }
            1 if !children.is_empty() => { children.remove(self.random(children.len())); }
            2 if !children.is_empty() => { let (from, to) = (self.random(children.len()), self.random(children.len())); children.swap(from, to); }
            _ => {}
        }
        for child in children { if self.random(2) == 0 { self.change(child, depth + 1); } }
    }
}

#[test]
fn an_updated_screen_is_the_one_that_its_last_state_makes_from_nothing() {
    let mut app = SceneApp::new("updates");
    let mut parts = Parts { seed: 11, made: 0 };
    let mut part = parts.make(0);
    let mut taps = 0;
    for step in 1..400 {
        parts.change(&mut part, 0);
        app.runtime.send(ink_test::parsed(json!({"type":"test", "command":"show", "part":part, "step":step}))).unwrap();
        let shown = |app: &mut SceneApp, fresh: usize| {
            let label = format!("Step {step} fresh {fresh}");
            app.pump_until(|app| app.labels().contains(&label));
            let scene = app.engine.scene();
            let text: Vec<_> = scene.text.iter().filter(|run| !run.text.starts_with("Step ")).cloned().collect();
            (text, scene.quads.clone(), scene.scroll_max)
        };
        let updated = shown(&mut app, step - 1);
        // What is pressed must know the newest step, whichever elements changed to bring it.
        let pressed = app.engine.scene().text.iter().filter(|run| run.text == "Short").map(|run| (run.rect.x + 1.0, run.rect.y + run.rect.height / 2.0)).next();
        if let Some((x, y)) = pressed.filter(|(_, y)| *y < 1100.0) {
            app.engine.tap(x, y);
            if let Some(request) = app.engine.take_native_request() {
                let routed = app.tree.route_native_message(request.event().expect("an event")).unwrap();
                app.runtime.send(routed).unwrap();
                assert_eq!(ink_test::message(&app.events, |value| value["type"] == "selected")["step"], step);
                taps += 1;
            }
        }
        command(&app.runtime, "again");
        assert_eq!(updated, shown(&mut app, step), "step {step} shows {part}");
    }
    assert!(taps > 20, "only {taps} presses reached a part");
}
