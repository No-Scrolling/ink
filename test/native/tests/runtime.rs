use ink_runtime::{AppRuntime, Event};
use ink_test::{WAIT, command, compiled_runtime, message, next_event};
use serde_json::json;
use std::time::Instant;

#[test]
fn cancellation_rejects_once_and_ignores_a_late_native_reply() {
    let (runtime, events) = compiled_runtime("runtime", "bridge");
    command(&runtime, "call");
    let call = message(&events, |value| value["type"] == "call");
    assert_eq!(call["module"], "fixture");
    assert_eq!(call["payload"], json!({"name":"café"}));
    assert_eq!(call["timeoutMs"], 1234);
    command(&runtime, "abort");
    let cancel = message(&events, |value| value["type"] == "cancel");
    assert_eq!(cancel["id"], call["id"]);
    assert_eq!(
        message(&events, |value| value["label"] == "rejected")["value"],
        "user-cancelled"
    );
    runtime
        .send(json!({"type":"result", "id":call["id"], "value":"too late"}).to_string())
        .unwrap();
    runtime
        .send(json!({"type":"test", "command":"echo", "value":"after reply"}).to_string())
        .unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(&events, deadline) {
            Event::Message(source) => {
                let value: serde_json::Value = serde_json::from_str(&source).unwrap();
                assert_ne!(value["label"], "settled");
                assert_ne!(value["label"], "rejected");
                if value["label"] == "echo" {
                    assert_eq!(value["value"], "after reply");
                    break;
                }
            }
            Event::Error(error) => panic!("{error}"),
            _ => {}
        }
    }
}

#[test]
fn pre_aborted_requests_never_cross_the_native_bridge() {
    let (runtime, events) = compiled_runtime("runtime", "bridge");
    runtime
        .send(json!({"type":"test", "command":"call", "preAborted":true}).to_string())
        .unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(&events, deadline) {
            Event::Message(source) => {
                let value: serde_json::Value = serde_json::from_str(&source).unwrap();
                assert_ne!(value["type"], "call");
                if value["label"] == "rejected" {
                    assert_eq!(value["value"], "before-send");
                    break;
                }
            }
            Event::Error(error) => panic!("{error}"),
            _ => {}
        }
    }
}

#[test]
fn native_error_shape_survives_real_quickjs_delivery() {
    let (runtime, events) = compiled_runtime("runtime", "bridge");
    command(&runtime, "call");
    let call = message(&events, |value| value["type"] == "call");
    runtime.send(json!({"type":"result", "id":call["id"], "kind":"permission-denied", "message":"No access", "retryable":true}).to_string()).unwrap();
    assert_eq!(
        message(&events, |value| value["label"] == "rejected")["value"],
        json!(["permission-denied", "No access", true])
    );
    command(&runtime, "abort");
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(&events, deadline) {
            Event::Message(source) => {
                let value: serde_json::Value = serde_json::from_str(&source).unwrap();
                assert_ne!(
                    value["type"], "cancel",
                    "settled request retained its abort listener"
                );
                if value["label"] == "aborted" {
                    assert_eq!(value["value"], true);
                    break;
                }
            }
            Event::Error(error) => panic!("{error}"),
            _ => {}
        }
    }
}

#[test]
fn binary_requests_own_their_copy_and_js_results_outlive_subsequent_deliveries() {
    let (runtime, events) = compiled_runtime("runtime", "bridge");
    command(&runtime, "binary");
    let call = message(&events, |value| value["type"] == "call");
    let id = call["id"].as_u64().unwrap();
    assert_eq!(runtime.take_bytes(id), Some(vec![0, 127, 128, 255]));
    assert_eq!(runtime.take_bytes(id), None);
    runtime
        .send_bytes(
            json!({"type":"result", "id":id, "value":"received"}).to_string(),
            vec![255, 128, 0],
        )
        .unwrap();
    assert_eq!(
        message(&events, |value| value["label"] == "binary-result")["value"],
        json!(["received", [255, 128, 0]])
    );
    runtime
        .send_bytes(
            json!({"type":"result", "id":id, "value":"duplicate"}).to_string(),
            vec![7, 8, 9],
        )
        .unwrap();
    command(&runtime, "retained");
    assert_eq!(
        message(&events, |value| value["label"] == "retained")["value"],
        json!([255, 128, 0])
    );
}

#[test]
fn pending_request_capacity_recovers_after_native_completion() {
    let (runtime, events) = compiled_runtime("runtime", "bridge");
    let mut ids = Vec::new();
    let deadline = Instant::now() + WAIT;
    for round in 0..8 {
        runtime
            .send(
                json!({"type":"test", "command":"pending", "count":32, "round":round}).to_string(),
            )
            .unwrap();
        loop {
            match next_event(&events, deadline) {
                Event::Message(source) => {
                    let value: serde_json::Value = serde_json::from_str(&source).unwrap();
                    if value["type"] == "call" {
                        ids.push(value["id"].clone());
                    }
                    if value["label"] == "pending-sent" {
                        assert_eq!(value["value"], round);
                        break;
                    }
                }
                Event::Error(error) => panic!("{error}"),
                _ => {}
            }
        }
    }
    runtime
        .send(json!({"type":"test", "command":"pending", "count":1, "round":8}).to_string())
        .unwrap();
    loop {
        match next_event(&events, deadline) {
            Event::Message(source) => {
                let value: serde_json::Value = serde_json::from_str(&source).unwrap();
                if value["type"] == "call" {
                    ids.push(value["id"].clone());
                }
                if value["label"] == "capacity" {
                    assert_eq!(value["value"], json!(["busy", true]));
                    break;
                }
            }
            Event::Error(error) => panic!("{error}"),
            _ => {}
        }
    }
    assert_eq!(ids.len(), 256);
    runtime
        .send(json!({"type":"result", "id":ids[0], "value":"released"}).to_string())
        .unwrap();
    command(&runtime, "call");
    let call = message(&events, |value| value["type"] == "call");
    assert_eq!(call["operation"], "lookup");
    assert!(!ids.contains(&call["id"]));
}

#[test]
fn native_input_limits_reject_without_poisoning_the_runtime() {
    let (runtime, events) = compiled_runtime("runtime", "bridge");
    assert!(
        runtime
            .send("x".repeat(1024 * 1024 + 1))
            .unwrap_err()
            .to_string()
            .contains("exceeds")
    );
    assert!(
        runtime
            .send_bytes("{}".into(), vec![0; 512 * 1024 + 1])
            .is_err()
    );
    runtime
        .send(json!({"type":"test", "command":"echo", "value":"still alive"}).to_string())
        .unwrap();
    assert_eq!(
        message(&events, |value| value["label"] == "echo")["value"],
        "still alive"
    );
}

#[test]
fn draining_output_releases_its_shared_byte_budget() {
    let (runtime, events) = AppRuntime::spawn("__inkPost('é'.repeat(20000));".into()).unwrap();
    let deadline = Instant::now() + WAIT;
    let mut ready = false;
    let mut output = false;
    while !ready || !output {
        match next_event(&events, deadline) {
            Event::Message(value) => {
                assert_eq!(value.len(), 40000);
                output = true;
            }
            Event::Ready => ready = true,
            Event::Error(error) => panic!("{error}"),
            _ => {}
        }
    }
    assert_eq!(runtime.queue_metrics().0, 0);
    assert!(runtime.queue_metrics().1 >= 40000);
}

#[test]
fn canvas_path_queue_accounts_for_all_retained_coordinates() {
    let (runtime, events) = AppRuntime::spawn(
        "__inkCommit([{op:'canvaspath', id:1, create:true, props:{}, points:new Float32Array(280_000)}]);"
            .into(),
    )
    .unwrap();
    let deadline = Instant::now() + WAIT;
    assert!(matches!(next_event(&events, deadline), Event::Commit(_)));
    assert!(matches!(next_event(&events, deadline), Event::Ready));

    let (queued, high_water) = runtime.queue_metrics();
    assert_eq!(queued, 0);
    let coordinate_bytes = 280_000 * size_of::<f32>();
    assert!(
        high_water >= coordinate_bytes,
        "queue recorded {high_water} bytes for {coordinate_bytes} bytes of coordinates",
    );
}

#[test]
fn stopping_interrupts_an_infinite_microtask_chain_and_closes_delivery() {
    let (runtime, events) = AppRuntime::spawn(
        "Promise.resolve().then(function again() { return Promise.resolve().then(again); });"
            .into(),
    )
    .unwrap();
    let deadline = Instant::now() + WAIT;
    assert!(matches!(next_event(&events, deadline), Event::Ready));
    let started = Instant::now();
    runtime.stop();
    assert!(runtime.send("{}".into()).is_err());
    assert!(runtime.send_latest(1, "{}".into()).is_err());
    assert!(runtime.send_bytes("{}".into(), vec![]).is_err());
    loop {
        if matches!(next_event(&events, deadline), Event::Stopped) {
            break;
        }
    }
    drop(runtime);
    assert!(started.elapsed() < WAIT);
}

#[test]
fn unhandled_rejection_is_terminal_but_a_same_turn_handler_is_not() {
    let (runtime, events) = AppRuntime::spawn("Promise.reject(Error('handled')).catch(() => {}); Promise.reject(Error('terminal rejection'));".into()).unwrap();
    let deadline = Instant::now() + WAIT;
    let mut error = false;
    loop {
        match next_event(&events, deadline) {
            Event::Error(value) => {
                assert!(value.contains("terminal rejection"));
                assert!(!value.contains("handled"));
                error = true;
            }
            Event::Stopped => break,
            _ => {}
        }
    }
    assert!(error);
    assert!(runtime.send("{}".into()).is_err());
}

fn gated_runtime() -> (
    AppRuntime,
    ink_runtime::EventReceiver,
    std::sync::mpsc::Sender<()>,
) {
    let (entered, entering) = std::sync::mpsc::channel();
    let (release, waiting) = std::sync::mpsc::channel();
    let (runtime, events) = AppRuntime::spawn_with_web_loader(
        "__inkLoadWeb(); globalThis.__inkReceive = message => __inkPost(message);".into(),
        || {},
        move || {
            entered.send(()).unwrap();
            waiting
                .recv_timeout(WAIT)
                .expect("test did not release its startup gate");
            Ok(String::new())
        },
    )
    .unwrap();
    entering.recv_timeout(WAIT).unwrap();
    (runtime, events, release)
}

#[test]
fn latest_delivery_coalesces_by_key_and_releases_replaced_payload_bytes() {
    let (runtime, events, release) = gated_runtime();
    for index in 0..100 {
        runtime
            .send_latest(7, json!({"value":index}).to_string())
            .unwrap();
    }
    runtime
        .send_latest(8, json!({"value":"other"}).to_string())
        .unwrap();
    assert!(
        runtime.queue_metrics().0 < 100,
        "coalesced messages retained old payloads"
    );
    release.send(()).unwrap();
    assert_eq!(
        message(&events, |value| value["value"] == 99),
        json!({"value":99})
    );
    assert_eq!(
        message(&events, |value| value["value"] == "other"),
        json!({"value":"other"})
    );
    assert_eq!(runtime.queue_metrics().0, 0);
}

#[test]
fn aggregate_command_bytes_are_bounded_and_terminal_failure_reclaims_the_queue() {
    let (runtime, events, release) = gated_runtime();
    for _ in 0..16 {
        runtime.send("x".repeat(1024 * 1024)).unwrap();
    }
    assert_eq!(runtime.queue_metrics().0, 16 * 1024 * 1024);
    assert!(
        runtime
            .send("x".into())
            .unwrap_err()
            .to_string()
            .contains("queue is full")
    );
    release.send(()).unwrap();
    let deadline = Instant::now() + WAIT;
    let mut error = false;
    loop {
        match next_event(&events, deadline) {
            Event::Error(value) => {
                assert!(value.contains("queue"));
                error = true;
            }
            Event::Stopped => break,
            _ => {}
        }
    }
    assert!(error);
    assert_eq!(runtime.queue_metrics().0, 0);
    assert_eq!(runtime.queue_metrics().1, 16 * 1024 * 1024);
}

#[test]
fn outbound_binary_byte_budget_recovers_after_consuming_an_owned_buffer() {
    let source = r#"
        for (let id = 1; id <= 16; id++) __inkPostBytes(JSON.stringify({type:'call', binary:true, id}), new Uint8Array(524288).fill(id));
        try { __inkPostBytes(JSON.stringify({type:'call', binary:true, id:17}), new Uint8Array([17])); }
        catch (error) { __inkPost(JSON.stringify({type:'full', message:error.message})); }
        globalThis.__inkReceive = () => __inkPostBytes(JSON.stringify({type:'call', binary:true, id:18}), new Uint8Array([18]));
    "#;
    let (runtime, events) = AppRuntime::spawn(source.into()).unwrap();
    let full = message(&events, |value| value["type"] == "full");
    assert!(
        full["message"]
            .as_str()
            .unwrap()
            .contains("binary queue is full")
    );
    assert_eq!(runtime.take_bytes(17), None);
    let first = runtime.take_bytes(1).unwrap();
    assert_eq!(first.len(), 512 * 1024);
    assert!(first.iter().all(|byte| *byte == 1));
    runtime.send("release".into()).unwrap();
    message(&events, |value| value["id"] == 18);
    assert_eq!(runtime.take_bytes(18), Some(vec![18]));
    assert_eq!(runtime.take_bytes(2).unwrap().len(), 512 * 1024);
}

fn first_message_or_error(events: &ink_runtime::EventReceiver) -> Result<String, String> {
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(events, deadline) {
            Event::Message(value) => return Ok(value),
            Event::Error(error) => return Err(error),
            _ => {}
        }
    }
}

#[test]
fn bytecode_runs_like_its_source_and_keeps_stack_positions() {
    let source = "const total = [1, 2, 3].reduce((sum, value) => sum + value, 0);\n__inkPost(JSON.stringify({ total, strict: (function () { return this; })() === undefined }));\nfunction fail() {\n  throw new Error('from line four');\n}\nPromise.resolve().then(fail);\n";
    let bytecode = ink_runtime::compile(source, "app.js").unwrap();
    assert!(!String::from_utf8_lossy(&bytecode).contains("sum + value"), "function source text must be stripped");
    let (_runtime, events) = AppRuntime::spawn_script(
        ink_runtime::Script::Bytecode(bytecode), || {}, None::<fn() -> anyhow::Result<ink_runtime::Script>>, None,
    ).unwrap();
    let posted: serde_json::Value = serde_json::from_str(&first_message_or_error(&events).unwrap()).unwrap();
    assert_eq!(posted, json!({"total": 6, "strict": true}));
    let deadline = Instant::now() + WAIT;
    let error = loop {
        if let Event::Error(error) = next_event(&events, deadline) { break error; }
    };
    assert!(error.contains("from line four"), "{error}");
    assert!(error.contains("app.js:4"), "{error}");
}

#[test]
fn bytecode_from_another_format_is_rejected_before_evaluation() {
    let (_runtime, events) = AppRuntime::spawn_script(
        ink_runtime::Script::Bytecode(b"__inkPost('ran')".to_vec()), || {}, None::<fn() -> anyhow::Result<ink_runtime::Script>>, None,
    ).unwrap();
    let error = first_message_or_error(&events).unwrap_err();
    assert!(error.contains("not Ink bytecode"), "{error}");
}

#[test]
fn deferred_loaders_supply_bytecode_for_the_app_and_web_runtime() {
    let web = ink_runtime::compile("globalThis.webValue = 'web ready';", "ink-web.js").unwrap();
    let app = ink_runtime::compile("__inkLoadWeb(); __inkPost(globalThis.webValue);", "app.js").unwrap();
    let (_runtime, events) = AppRuntime::spawn_script(
        ink_runtime::Script::Load(Box::new(move || Ok(ink_runtime::Script::Bytecode(app)))),
        || {},
        Some(move || Ok(ink_runtime::Script::Bytecode(web.clone()))),
        None,
    ).unwrap();
    assert_eq!(first_message_or_error(&events).unwrap(), "web ready");
}

#[test]
fn flat_row_validation_never_executes_accessors_or_proxy_traps() {
    let (_runtime, events) = AppRuntime::spawn(r#"
        const fail = () => { throw Error("validation executed user code") };
        const hidden = Object.defineProperty({id: 1}, Symbol(), {get: fail});
        const proxy = new Proxy({}, { ownKeys: fail, getOwnPropertyDescriptor: fail });
        const values = [{}, {id: "x", title: null, value: 3, enabled: false}, hidden,
                        {get id() { fail() }}, proxy, {child: hidden}, {action: fail}];
        __inkPost(JSON.stringify({results: values.map(v => __inkFlatRecord(v))}));
    "#.into()).unwrap();
    assert_eq!(
        message(&events, |v| v["results"].is_array())["results"],
        json!([true, true, false, false, false, false, false])
    );
}

#[path = "support/foreground.rs"]
mod foreground;

#[test]
fn a_bad_second_page_cannot_publish_a_partial_list() {
    let (_runtime, events) = AppRuntime::spawn(r#"
        const good = {keys:["first"], values:[["First"]]};
        const bad = {keys:["second"], values:[]};
        try {
            __inkCommit([{op:"list", create:true, id:1, measurement:null,
                props:{}, pages:[good, bad]}]);
            __inkPost("accepted");
        } catch (error) {
            __inkPost(error.message);
        }
    "#.into()).unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(&events, deadline) {
            Event::Ready => continue,
            Event::Message(error) => {
                assert_eq!(error, "List page keys and values differ");
                break;
            }
            Event::Commit(_) => panic!("partial list reached the host"),
            Event::Error(error) => panic!("{error}"),
            Event::Stopped => panic!("runtime stopped without rejecting the list"),
        }
    }
}

#[test]
fn failed_refresh_cannot_leak_staged_rows_into_another_list() {
    let (_runtime, events) = AppRuntime::spawn(r#"
        const start = key => __inkStageList(undefined, {keys:[key], values:[[key]], measurement:"large"});
        const publish = pages => __inkCommit([{op:"list", id:7, create:false, props:{},
            measurement:"large", pages, indices:new Uint32Array([2, 5])}]);
        const stale = start("discard");
        const fresh = start("left");
        try {
            __inkStageList(stale, {keys:["valid", null], values:[[1], [2]]});
            throw Error("accepted invalid key");
        } catch (error) {
            if (error.message === "accepted invalid key") throw error;
        }
        try {
            publish(stale);
            throw Error("published a partial list");
        } catch (error) {
            if (error.message !== "List batch already consumed") throw error;
        }
        publish(__inkStageList(fresh, {keys:["right"], values:[["right"]]}));
    "#.into()).unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(&events, deadline) {
            Event::Ready => continue,
            Event::Commit(commit) => {
                assert_eq!(serde_json::to_value(commit).unwrap(), json!([{
                    "op":"update", "id":7, "props":{"itemIndices":[2, 5], "itemChanges":[
                        {"key":"left", "values":["left"], "measurementKey":"large"},
                        {"key":"right", "values":["right"], "measurementKey":"large"}
                    ]}
                }]));
                break;
            }
            Event::Error(error) => panic!("{error}"),
            _ => panic!("expected a complete list"),
        }
    }
}

#[test]
fn staged_lists_share_a_limit_and_release_it_on_cancellation() {
    let (_runtime, events) = AppRuntime::spawn(r#"
        const page = {keys:["large"], values:["x".repeat(950000)], measurement:null};
        const pending = Array.from({length:8}, () => __inkStageList(undefined, page));
        const full = __inkStageList(undefined, page);
        void pending.pop();
        const retry = __inkStageList(undefined, page);
        __inkPost(JSON.stringify([pending.every(Boolean), !full, !!retry]));
    "#.into()).unwrap();
    assert_eq!(first_message_or_error(&events).unwrap(), "[true,true,true]");
}

#[test]
fn invalid_tree_edit_positions_reject_the_entire_commit() {
    let (_runtime, events) = AppRuntime::spawn(r#"
        try {
            // The second insert refers to a position past the last create.
            __inkCommit([{op:"create", id:1, type:"Text", props:{}}],
                new Uint32Array([1,0,1,0,0, 2,0,2,1,0]));
            __inkPost("accepted");
        } catch (error) {
            __inkPost(error.message);
        }
    "#.into()).unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(&events, deadline) {
            Event::Ready => continue,
            Event::Message(error) => {
                assert_eq!(error, "invalid tree edit position");
                break;
            }
            _ => panic!("expected a validation error before any commit"),
        }
    }
}

#[test]
fn a_queued_input_can_interrupt_a_costly_promise_chain() {
    let (runtime, events) = AppRuntime::spawn(r#"
        globalThis.__inkReceive = () => __inkPost("input");
        let remaining = 100;
        function step() {
            const end = performance.now() + 0.25;
            while (performance.now() < end) {}
            if (--remaining) Promise.resolve().then(step);
            else __inkPost("complete");
        }
        Promise.resolve().then(step);
    "#.into()).unwrap();
    runtime.send("{}".into()).unwrap();
    let deadline = Instant::now() + WAIT;
    assert!(matches!(next_event(&events, deadline), Event::Ready));
    for expected in ["input", "complete"] {
        assert!(matches!(next_event(&events, deadline), Event::Message(value) if value == expected));
    }
}

#[test]
fn compiled_views_preserve_unicode_order_stable_ties_and_row_identity() {
    // Observe the real native calls so silently dropping a compiler transform
    // cannot pass by producing identical results through the JS fallback.
    let assets = ink_test::fixture_path("runtime", "bridge");
    let bundle = std::fs::read_to_string(assets.join("app.js")).unwrap();
    let observed = bundle
        .replace("__inkOrderRows", "__observeOrder")
        .replace("__inkPrepareDataSearch", "__observeWarm")
        .replace("__inkDataSearch", "__observeSearch");
    let observer = r#"
        function watch(fn, label, applied) {
            return (...args) => {
                const out = fn(...args);
                if (applied(out)) __inkPost(JSON.stringify({label}));
                return out;
            };
        }
        const __observeOrder = watch(__inkOrderRows, "ordered", out => !!out);
        const __observeWarm = watch(__inkPrepareDataSearch, "ready", out => out?.complete);
        const __observeSearch = watch(__inkDataSearch, "filtered", out => !!out?.items);
    "#;
    let (runtime, events) = AppRuntime::spawn_bundle(
        format!("{observer}\n{observed}").into(),
        || {},
        None,
        None,
        None,
        None,
    )
    .unwrap();
    for _ in 0..2 {
        command(&runtime, "views");
        message(&events, |value| value["label"] == "views");
    }
    message(&events, |value| value["label"] == "ready");
    command(&runtime, "views");
    for expected in ["ordered", "filtered", "ordered"] {
        assert_eq!(message(&events, |_| true)["label"], expected);
    }
    // Lowercased NFC makes the two spellings of é equal. The private-use
    // character precedes emoji in QuickJS localeCompare, unlike UTF-16 order.
    assert_eq!(
        message(&events, |value| value["label"] == "views")["value"],
        json!({
            "ordered": [15,21,3,9, 13,19,1,7, 12,14,18,20,0,2,6,8, 17,23,5,11, 16,22,4,10],
            "matching": [19,13,7,1], "original": true, "inPlace": true
        })
    );
}

#[test]
fn compiled_views_respect_overridden_methods_and_preserve_sparse_holes() {
    let (runtime, events) = compiled_runtime("runtime", "bridge");
    command(&runtime, "custom-views");
    assert_eq!(
        message(&events, |value| value["label"] == "views")["value"],
        json!({"reads": 1, "custom": [4], "sparse": [23, 0, false], "stable": true})
    );
}
