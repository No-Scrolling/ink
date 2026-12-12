use ink_runtime::{AppRuntime, EventReceiver, Script, compile};
use ink_test::{command, fixture_path, message};
use serde_json::{Value, json};
use std::sync::Arc;

fn foreground() -> (AppRuntime, EventReceiver) {
    let assets = fixture_path("runtime", "foreground");
    let bundle =
        |name| compile(&std::fs::read_to_string(assets.join(name)).unwrap(), name).unwrap();
    let worker: Arc<[u8]> = bundle("worker.js").into();
    AppRuntime::spawn_with_worker(
        Script::Bytecode(bundle("app.js")),
        || {},
        || anyhow::bail!("Unexpected web request"),
        None,
        Arc::new(move || Ok(Script::SharedBytecode(worker.clone()))),
    )
    .unwrap()
}

fn result(events: &EventReceiver, name: &str) -> Value {
    message(events, |value| value["name"] == name)["value"].take()
}

#[test]
fn collection_pages_preserve_ties_and_invalidate_on_atomic_edits() {
    let (runtime, events) = foreground();
    command(&runtime, "catalogue");
    let page = |a: &str, year_a, b: &str, year_b| {
        json!({"total":2500, "items":[
            {"id":a, "artist":"Zürich", "year":year_a},
            {"id":b, "artist":"Zürich", "year":year_b}
        ]})
    };
    assert_eq!(result(&events, "first"), page("9", 2004, "19", 2004));
    assert_eq!(result(&events, "second"), page("29", 2004, "39", 2004));
    assert_eq!(result(&events, "after"), page("new", 2040, "7", 2030));
    assert_eq!(result(&events, "closed"), true);
}

#[test]
fn compute_does_not_block_input_and_cancellation_releases_the_lane() {
    let (runtime, events) = foreground();
    command(&runtime, "busy");
    assert_eq!(result(&events, "started"), true);
    command(&runtime, "echo");
    assert_eq!(result(&events, "echo"), 42);
    command(&runtime, "stop");
    assert_eq!(result(&events, "cancelled"), "stopped");
    command(&runtime, "timeout");
    assert_eq!(result(&events, "timeout"), "timeout");
    command(&runtime, "latest");
    assert_eq!(result(&events, "latest"), json!([null, null, {"total":6, "runs":1}]));
    for _ in 0..2 {
        command(&runtime, "sum");
        assert_eq!(result(&events, "sum"), json!({"total":500500,"runs":1}));
    }
}

#[test]
fn sliced_work_includes_the_last_short_batch_and_stops_on_abort() {
    let (runtime, events) = foreground();
    command(&runtime, "slice");
    assert_eq!(result(&events, "total"), 500_500);
    command(&runtime, "cancel-slice");
    assert_eq!(result(&events, "cancel-slice"), json!({"reason":"cancelled", "visited":32}));
}
