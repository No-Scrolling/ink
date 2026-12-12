use ink_test::{SceneApp, command};

fn expect_row(app: &mut SceneApp, label: &str, key: &str, index: usize) {
    app.pump_until(|app| {
        app.engine.list_viewports_ready() && app.labels().iter().any(|s| s == label)
    });
    let (_, x, y) = app.visible_label(label);
    let selected = app.tap(x, y);
    assert_eq!(selected["key"], key);
    assert_eq!(selected["index"], index);
    assert!(
        selected["rendered"].as_u64().unwrap() < 1000,
        "offscreen rows were rendered: {selected}"
    );
}

fn open_collection(mode: &str) -> SceneApp {
    let mut app = SceneApp::new("collection");
    command(&app.runtime, mode);
    expect_row(&mut app, "Even 0 at 0", "0", 0);
    assert_eq!(app.native_list_creates, usize::from(mode != "variable"));
    app
}

#[test]
fn collection_window_jumps_to_distant_rows_and_tracks_keyed_edits() {
    for mode in ["variable", "compiled", "asset", "packed"] {
        let mut app = open_collection(mode);
        assert!(app.engine.scroll_by(f32::MAX));
        if mode != "variable" {
            // No runtime messages are delivered between the jump and the new rows.
            assert!(
                app.tree
                    .viewport_events(&mut app.engine)
                    .unwrap()
                    .is_empty()
            );
            assert!(app.engine.list_viewports_ready());
        }
        expect_row(&mut app, "Odd 99999 at 99999", "99999", 99999);
        command(&app.runtime, "edit");
        expect_row(&mut app, "Changed at 99999", "99999", 99999);
        command(&app.runtime, "remove");
        expect_row(&mut app, "Changed at 99997", "99999", 99997);
        assert!(app.engine.scroll_by(-f32::MAX));
        expect_row(&mut app, "Even 0 at 0", "0", 0);
    }
}

#[test]
fn collection_window_replaces_search_results_and_recovers_from_an_empty_page() {
    for mode in ["variable", "compiled", "asset", "packed"] {
        let mut app = open_collection(mode);
        command(&app.runtime, "even");
        command(&app.runtime, "odd");
        expect_row(&mut app, "Odd 99999 at 0", "99999", 0);
        command(&app.runtime, "empty");
        app.pump_until(|app| {
            app.engine.scroll_max() == 0.0 && !app.labels().iter().any(|s| s.contains(" at "))
        });
        command(&app.runtime, "even");
        expect_row(&mut app, "Even 99998 at 0", "99998", 0);
        if mode != "variable" {
            command(&app.runtime, "numbered");
            app.pump_until(|app| app.labels().iter().any(|s| s == "1. Even 99998"));
            assert_eq!(app.native_list_creates, 2);
            expect_row(&mut app, "Even 99998", "99998", 0);
        }
        assert!(app.engine.scroll_by(f32::MAX));
        if mode != "variable" {
            assert!(app.tree.viewport_events(&mut app.engine).unwrap().is_empty());
            assert!(app.labels().iter().any(|s| s == "50000. Even 0"));
            expect_row(&mut app, "Even 0", "0", 49999);
        } else {
            expect_row(&mut app, "Even 0 at 49999", "0", 49999);
        }
    }
}

#[test]
fn collection_window_joins_large_records_from_separate_ingestion_batches() {
    for mode in ["variable", "compiled", "asset", "packed"] {
        let mut app = open_collection(mode);
        command(&app.runtime, "large");
        expect_row(&mut app, "Large 4032 at 0", "4032", 0);
        assert!(app.engine.scroll_by(f32::MAX));
        expect_row(&mut app, "Large 0 at 63", "0", 63);
    }
}

#[test]
fn collection_window_keeps_the_visible_row_when_surrounding_rows_disappear() {
    for mode in ["variable", "compiled", "asset", "packed"] {
        let mut app = open_collection(mode);
        let stride = app.visible_label("Odd 1 at 1").2 - app.visible_label("Even 0 at 0").2;
        assert!(app.engine.scroll_by(997.0 * stride + 4.0));
        expect_row(&mut app, "Odd 997 at 997", "997", 997);
        // Move inside the loaded page. The edit removes the previous anchor.
        assert!(app.engine.scroll_by(3.0 * stride));
        assert!(
            app.tree
                .viewport_events(&mut app.engine)
                .unwrap()
                .is_empty()
        );
        expect_row(&mut app, "Even 1000 at 1000", "1000", 1000);
        let y = app.visible_label("Even 1000 at 1000").2;
        command(&app.runtime, "prune");
        expect_row(&mut app, "Even 1000 at 800", "1000", 800);
        assert!((app.visible_label("Even 1000 at 800").2 - y).abs() < 1.0);
    }
}

#[test]
fn collection_window_opens_at_the_end_and_follows_new_records() {
    for mode in ["variable", "compiled", "asset", "packed"] {
        let mut app = open_collection(mode);
        command(&app.runtime, "remove");
        app.pump_until(|app| app.labels().iter().any(|s| s == "Odd 3 at 1"));
        command(&app.runtime, "open-end");
        expect_row(&mut app, "Odd 99999 at 99997", "99999", 99997);
        command(&app.runtime, "append");
        expect_row(&mut app, "New at 99998", "100000", 99998);
        command(&app.runtime, "reinsert");
        expect_row(&mut app, "Reinserted at 99999", "1", 99999);
    }
}
