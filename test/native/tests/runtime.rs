use ink_runtime::{AppRuntime, Entry, Event, Script, Value};
use ink_test::{WAIT, command, compile_bundles, link_bundles, compile_source, compiled_engine, compiled_runtime, message, next_event, parsed, source_script, spawn};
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
        .send(parsed(json!({"type":"result", "id":call["id"], "value":"too late"})))
        .unwrap();
    runtime
        .send(parsed(json!({"type":"test", "command":"echo", "value":"after reply"})))
        .unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(&events, deadline) {
            Event::Message(source) => {
                let value = ink_test::posted(&source);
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
        .send(parsed(json!({"type":"test", "command":"call", "preAborted":true})))
        .unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(&events, deadline) {
            Event::Message(source) => {
                let value = ink_test::posted(&source);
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
    runtime.send(parsed(json!({"type":"result", "id":call["id"], "kind":"permission-denied", "message":"No access", "retryable":true}))).unwrap();
    assert_eq!(
        message(&events, |value| value["label"] == "rejected")["value"],
        json!(["permission-denied", "No access", true])
    );
    command(&runtime, "abort");
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(&events, deadline) {
            Event::Message(source) => {
                let value = ink_test::posted(&source);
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
            parsed(json!({"type":"result", "id":id, "value":"received"})),
            vec![255, 128, 0],
        )
        .unwrap();
    assert_eq!(
        message(&events, |value| value["label"] == "binary-result")["value"],
        json!(["received", [255, 128, 0]])
    );
    runtime
        .send_bytes(
            parsed(json!({"type":"result", "id":id, "value":"duplicate"})),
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
                parsed(json!({"type":"test", "command":"pending", "count":32, "round":round})),
            )
            .unwrap();
        loop {
            match next_event(&events, deadline) {
                Event::Message(source) => {
                    let value = ink_test::posted(&source);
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
        .send(parsed(json!({"type":"test", "command":"pending", "count":1, "round":8})))
        .unwrap();
    loop {
        match next_event(&events, deadline) {
            Event::Message(source) => {
                let value = ink_test::posted(&source);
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
        .send(parsed(json!({"type":"result", "id":ids[0], "value":"released"})))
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
            .send_bytes("{}", vec![0; 512 * 1024 + 1])
            .is_err()
    );
    runtime
        .send(parsed(json!({"type":"test", "command":"echo", "value":"still alive"})))
        .unwrap();
    assert_eq!(
        message(&events, |value| value["label"] == "echo")["value"],
        "still alive"
    );
}

#[test]
fn draining_output_releases_its_shared_byte_budget() {
    let (runtime, events) = spawn(source_script("__inkPost('é'.repeat(20000));"));
    let deadline = Instant::now() + WAIT;
    let mut ready = false;
    let mut output = false;
    while !ready || !output {
        match next_event(&events, deadline) {
            Event::Message(value) => {
                assert_eq!(value.as_str().unwrap().len(), 40000);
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
    let (runtime, events) = spawn(source_script(
        "__inkCommit([{op:'canvaspath', id:1, create:true, props:{}, points:new Float32Array(280_000)}]);",
    ));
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
fn an_endless_loop_of_effects_leaves_room_for_input() {
    let (runtime, events) = compiled_runtime("runtime", "bridge");
    runtime.send(parsed(json!({"type":"test", "command":"loop", "value":true}))).unwrap();
    message(&events, |value| value["label"] == "looping");
    runtime.send(parsed(json!({"type":"test", "command":"echo", "value":"during"}))).unwrap();
    assert_eq!(message(&events, |value| value["label"] == "echo")["value"], "during");
    runtime.send(parsed(json!({"type":"test", "command":"loop", "value":false}))).unwrap();
    runtime.send(parsed(json!({"type":"test", "command":"echo", "value":"after"}))).unwrap();
    assert_eq!(message(&events, |value| value["label"] == "echo")["value"], "after");
}

#[test]
fn stopping_interrupts_an_infinite_microtask_chain_and_closes_delivery() {
    let (runtime, events) = spawn(source_script(
        "Promise.resolve().then(function again() { return Promise.resolve().then(again); });",
    ));
    let deadline = Instant::now() + WAIT;
    assert!(matches!(next_event(&events, deadline), Event::Ready));
    let started = Instant::now();
    runtime.stop();
    assert!(runtime.send("{}").is_err());
    assert!(runtime.send_latest(1, "{}").is_err());
    assert!(runtime.send_bytes("{}", vec![]).is_err());
    loop {
        if matches!(next_event(&events, deadline), Event::Stopped) {
            break;
        }
    }
    drop(runtime);
    assert!(started.elapsed() < WAIT);
}

#[test]
fn stopping_a_program_which_never_yields_releases_it() {
    let source = r#"
        const branch = depth => depth && branch(depth - 1) + branch(depth - 1);
        globalThis.__inkReceive = command => {
            __inkPost(command);
            if (command === "loop") for (;;) {}
            if (command === "recurse") branch(60);
            if (command === "match") /^(?:(a)|(a)|(a)|(a)|(a)|(a)|(a)|(a)|(a))*\1\2\3\4\5\6\7\8\9!$/.test("a".repeat(4000));
        };
    "#;
    let program = compiled_engine().then(|| compile_source(source));
    let script = || program.map_or_else(|| source.into(), |program| Script::Compiled(program, Entry::App));
    for command in ["loop", "recurse", "match", "return"] {
        let (runtime, events) = spawn(script());
        runtime.send(command).unwrap();
        loop {
            match next_event(&events, Instant::now() + WAIT) {
                Event::Message(message) => break assert_eq!(message, command),
                Event::Ready => {}
                _ => panic!("the runtime failed before running {command}"),
            }
        }
        let (stopped, done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(runtime);
            stopped.send(())
        });
        done.recv_timeout(WAIT).unwrap_or_else(|_| panic!("could not stop a program in {command}"));
    }

    // The app is still being evaluated, so it has not reported that it is ready.
    let (runtime, events) = spawn(source_script("__inkPost('evaluating'); for (;;) {}"));
    assert!(matches!(next_event(&events, Instant::now() + WAIT), Event::Message(message) if message == "evaluating"));
    let (stopped, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        drop(runtime);
        stopped.send(())
    });
    done.recv_timeout(WAIT).expect("could not stop a program that is still being evaluated");
}

#[test]
fn runtimes_of_one_program_share_nothing_while_they_run_at_once() {
    let source = r#"
        const kept = [];
        globalThis.__inkReceive = message => {
            if (message === "loop") { __inkPost(message); for (;;) {} }
            // Enough short-lived objects to make each collector run while the other one works.
            for (let i = 0; i < 30000; i++) ({ text: message + i, list: [i] });
            kept.push({ message });
            __inkPost(kept.map(entry => entry.message).join());
        };
    "#;
    let program = compiled_engine().then(|| compile_source(source));
    let script = || program.map_or_else(|| source.into(), |program| Script::Compiled(program, Entry::App));
    let posted = |events: &ink_runtime::EventReceiver| loop {
        match next_event(events, Instant::now() + WAIT) {
            Event::Message(message) => break message,
            Event::Ready => {}
            _ => panic!("a runtime failed"),
        }
    };
    let (first, first_events) = spawn(script());
    let (second, second_events) = spawn(script());
    let rounds: Vec<usize> = (0..20).collect();
    for round in &rounds {
        first.send(format!("a{round}")).unwrap();
        second.send(format!("b{round}")).unwrap();
    }
    for round in 1..=rounds.len() {
        let expected = |name: &str| (0..round).map(|round| format!("{name}{round}")).collect::<Vec<_>>().join(",");
        assert_eq!(posted(&first_events), Value::from(expected("a")));
        assert_eq!(posted(&second_events), Value::from(expected("b")));
    }

    first.send("loop").unwrap();
    assert_eq!(posted(&first_events), Value::from("loop"));
    second.send("on").unwrap();
    assert!(posted(&second_events).as_str().unwrap().ends_with("b19,on"));
    let (stopped, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        drop(first);
        stopped.send(())
    });
    done.recv_timeout(WAIT).expect("could not stop a runtime in a loop");
    second.send("still").unwrap();
    assert!(posted(&second_events).as_str().unwrap().ends_with("b19,on,still"));

    let (restarted, events) = spawn(script());
    restarted.send("new").unwrap();
    assert_eq!(posted(&events), Value::from("new"));
}

#[test]
fn an_instance_evaluates_only_its_own_bundle_of_a_program() {
    if !compiled_engine() {
        return;
    }
    // The same names in every bundle, as bundlers make them.
    let bundle = |name: &str| {
        format!(
            "const shared = []; shared.push('{name}'); __inkPost(shared.join()); \
             globalThis.__inkReceive = message => __inkPost(shared.join() + message);"
        )
    };
    let program = compile_bundles(&bundle("app"), &[(Entry::Worker, &bundle("worker"))]);
    assert!(program.has(Entry::App) && program.has(Entry::Worker) && !program.has(Entry::Overlay));
    let (app, app_events) = spawn(Script::Compiled(program, Entry::App));
    let (worker, worker_events) = spawn(Script::Compiled(program, Entry::Worker));
    app.send("?").unwrap();
    worker.send("!").unwrap();
    for (events, expected) in [(app_events, ["app", "app?"]), (worker_events, ["worker", "worker!"])] {
        let posted: Vec<Value> = std::iter::from_fn(|| Some(next_event(&events, Instant::now() + WAIT)))
            .filter_map(|event| match event {
                Event::Message(message) => Some(message),
                Event::Ready => None,
                _ => panic!("a runtime failed"),
            })
            .take(2)
            .collect();
        assert_eq!(posted, expected.map(Value::from));
    }

    let (_missing, events) = spawn(Script::Compiled(program, Entry::Overlay));
    assert!(matches!(next_event(&events, Instant::now() + WAIT), Event::Error(_)));
}

#[test]
fn entries_of_a_linked_program_evaluate_modules_in_their_own_order() {
    if !compiled_engine() {
        return;
    }
    // The shared module comes second in one entry and first in the other, which no order of
    // chunks alone gives both.
    let program = link_bundles(
        &[
            (
                "shared.ts",
                "__inkPost('shared'); export const name = 'shared';",
            ),
            ("first.ts", "__inkPost('first');"),
            ("second.ts", "__inkPost('second');"),
            (
                "app.ts",
                "import './first'; import * as shared from './shared'; __inkPost(Object.keys(shared).join());",
            ),
            (
                "worker.ts",
                "import { name } from './shared'; import './second'; __inkPost(name + ' worker');",
            ),
        ],
        &[(Entry::App, "app.ts"), (Entry::Worker, "worker.ts")],
    );
    for (entry, expected) in [
        (Entry::App, ["first", "shared", "name"]),
        (Entry::Worker, ["shared", "second", "shared worker"]),
    ] {
        let (_runtime, events) = spawn(Script::Compiled(program, entry));
        let posted: Vec<Value> =
            std::iter::from_fn(|| Some(next_event(&events, Instant::now() + WAIT)))
                .filter_map(|event| match event {
                    Event::Message(message) => Some(message),
                    Event::Ready => None,
                    _ => panic!("a runtime failed"),
                })
                .take(3)
                .collect();
        assert_eq!(posted, expected.map(Value::from));
    }
}

#[test]
fn an_entry_of_a_linked_program_evaluates_what_its_modules_extend() {
    if !compiled_engine() {
        return;
    }
    // Alone, the worker would leave out both classes. The app keeps them, one in a module the worker also has.
    let program = link_bundles(
        &[
            ("rows.ts", "export class Rows { count = 2; }"),
            (
                "data.ts",
                "import { Rows } from './rows'; export class Data extends Rows {} export const label = 'data';",
            ),
            (
                "app.ts",
                "import { Data } from './data'; __inkPost(String(new Data().count));",
            ),
            ("worker.ts", "import { label } from './data'; __inkPost(label);"),
        ],
        &[(Entry::App, "app.ts"), (Entry::Worker, "worker.ts")],
    );
    for (entry, expected) in [(Entry::App, "2"), (Entry::Worker, "data")] {
        let (_runtime, events) = spawn(Script::Compiled(program, entry));
        assert_eq!(first_message_or_error(&events).unwrap(), Value::from(expected));
    }
}

#[test]
fn an_entry_of_a_linked_program_only_has_what_it_did_itself() {
    if !compiled_engine() {
        return;
    }
    // Each entry leaves something of the shared module unset that the other sets, in functions and as it starts.
    let program = link_bundles(
        &[
            (
                "shared.ts",
                "export const settings: { size?: number } = {}; let format: ((value: string) => string) | undefined;
                export function setFormat(next: typeof format) { format = next; }
                export const show = (value: string, mark?: string) =>
                    [format ? format(value) : value, settings.size ?? 'no size', mark ?? 'no mark'].join();",
            ),
            ("size.ts", "import { settings } from './shared'; settings.size = 7;"),
            (
                "app.ts",
                "import { setFormat, show } from './shared'; setFormat(value => value.toUpperCase()); __inkPost(show('app'));",
            ),
            (
                "worker.ts",
                "import './size'; import { show } from './shared'; __inkPost(show('worker', 'marked'));",
            ),
            ("overlay.ts", "import { show } from './shared'; __inkPost(show('overlay'));"),
        ],
        &[(Entry::App, "app.ts"), (Entry::Worker, "worker.ts"), (Entry::Overlay, "overlay.ts")],
    );
    for (entry, expected) in [
        (Entry::App, "APP,no size,no mark"),
        (Entry::Worker, "worker,7,marked"),
        (Entry::Overlay, "overlay,no size,no mark"),
    ] {
        let (_runtime, events) = spawn(Script::Compiled(program, entry));
        assert_eq!(first_message_or_error(&events).unwrap(), Value::from(expected));
    }
}

#[test]
fn unhandled_rejection_is_terminal_but_a_same_turn_handler_is_not() {
    let (runtime, events) = spawn(source_script(
        "Promise.reject(Error('handled')).catch(() => {}); Promise.reject(Error('terminal rejection'));",
    ));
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
    assert!(runtime.send("{}").is_err());
}

#[test]
fn a_regular_expression_source_escapes_slashes_around_wide_characters() {
    // Libraries build patterns from each other's source, as linkify-it does.
    let (_runtime, events) = spawn(source_script(
        r#"__inkPost(JSON.stringify({type: "source", value: new RegExp("(?:/|\uff5c)[/]").source}));"#,
    ));
    let source = message(&events, |value| value["type"] == "source");
    assert_eq!(source["value"], "(?:\\/|\u{ff5c})[/]");
}

/// What a script posts first, on either engine.
fn posted(source: &str) -> serde_json::Value {
    let (_runtime, events) = spawn(source_script(source));
    ink_test::posted(&first_message_or_error(&events).unwrap())
}

#[test]
fn console_shows_what_values_hold() {
    let cases = [
        (r#""text", 1, 2n, null, undefined, true"#, "text 1 2n null undefined true"),
        (r#"{ a: 1, b: "two", c: [1, "x", [null]], d: {} }"#, r#"{ a: 1, b: "two", c: [1, "x", [null]], d: {} }"#),
        (r#"new Map([["k", { v: 1 }]]), new Set([1, "s"]), new Map()"#, r#"Map { "k" => { v: 1 } } Set { 1, "s" } Map {}"#),
        ("new Date(0), /a+/g, Symbol('s'), function named() {}", "1970-01-01T00:00:00.000Z /a+/g Symbol(s) [Function named]"),
        ("(() => { const loop = { name: 'loop' }; loop.self = loop; return loop; })()", r#"{ name: "loop", self: [Circular] }"#),
        ("{ get trap() { throw 1; } }", "{ trap: [Getter] }"),
        ("[[[[[[1]]]]]]", "[[[[[[Array]]]]]]"),
    ];
    for (values, expected) in cases {
        let (_runtime, events) = spawn(source_script(&format!("console.warn({values});")));
        let entry = message(&events, |value| value["type"] == "log");
        assert_eq!(entry["level"], "warn");
        assert_eq!(entry["message"], expected, "{values}");
    }
}

#[test]
fn console_ends_a_long_list() {
    let (_runtime, events) = spawn(source_script("console.log(Array(100000).fill(1));"));
    let entry = message(&events, |value| value["type"] == "log");
    let text = entry["message"].as_str().unwrap();
    assert!(text.len() < 10_000 && text.contains("..."), "{}", text.len());
}

#[test]
fn an_error_in_the_log_has_its_stack_its_properties_and_its_cause() {
    let (_runtime, events) = spawn(source_script(
        "class LoadError extends Error { name = 'LoadError'; code = 7; }\nfunction load() { return new LoadError('no file', { cause: new TypeError('disk') }); }\nconsole.error('Failed:', load());",
    ));
    let entry = message(&events, |value| value["type"] == "log");
    let text = entry["message"].as_str().unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines[0], "Failed: LoadError: no file");
    assert!(lines[1].starts_with("    at "), "{text}");
    let own = lines.iter().position(|line| *line == "    code: 7").expect(text);
    assert_eq!(lines[own + 1], "Caused by: TypeError: disk");
    assert!(lines[own + 2].starts_with("    at "), "{text}");
    if !compiled_engine() {
        assert!(lines[1].contains("LoadError") || lines[1].contains("load"), "{text}");
    }
}

#[test]
fn what_nothing_catches_is_told_whatever_it_is() {
    for (source, expected) in [
        ("throw 'late';", "Uncaught \"late\""),
        ("throw Symbol('late');", "Uncaught Symbol(late)"),
        ("throw { code: 7 };", "Uncaught "),
        ("Promise.reject('late');", "Unhandled promise rejection: \"late\""),
        ("Promise.reject(new RangeError('far'));", "RangeError: far"),
        ("throw undefined;", "Uncaught undefined"),
    ] {
        let (_runtime, events) = spawn(source_script(source));
        let told = first_message_or_error(&events).unwrap_err();
        assert!(told.contains(expected), "{source}: {told}");
    }
}

#[test]
fn a_posted_value_holds_what_its_json_would() {
    let report = posted(
        r#"
        const shared = { n: 1 };
        const inherited = Object.create({ above: 1 });
        inherited.own = 2;
        Object.defineProperty(inherited, "hidden", { value: 3, enumerable: false });
        const named = { toJSON(name) { return name; } };
        __inkPost({
            gone: undefined, f: () => 1, s: Symbol("s"), [Symbol("key")]: 1, dropped: { toJSON() {} },
            items: [undefined, () => 1, Symbol("s"), NaN, Infinity, -Infinity, , null, true, false],
            numbers: [0, -0, 7, -7, 1.5, -2.25, 2 ** 53, -(2 ** 53), 1e300],
            text: "é \ud83d\ude00 \ud800x\udc00 \u0000",
            date: new Date(0), named, list: [named], boxed: [new Number(3), new String("s"), new Boolean(false)],
            inherited, views: [new Uint8Array([1, 2]), new Map([[1, 2]]), new Set([1])],
            twice: [shared, shared], get computed() { return "got"; },
            ["__proto__"]: "a key like any other", "é": 1, "": 2,
        });
    "#,
    );
    assert_eq!(
        report,
        json!({
            "items": [null, null, null, null, null, null, null, null, true, false],
            "numbers": [0, 0, 7, -7, 1.5, -2.25, 9007199254740992_i64, -9007199254740992_i64, 1e300],
            "text": "é 😀 \u{fffd}x\u{fffd} \u{0}",
            "date": "1970-01-01T00:00:00.000Z", "named": "named", "list": ["0"], "boxed": [3, "s", false],
            "inherited": {"own": 2}, "views": [{"0": 1, "1": 2}, {}, {}],
            "twice": [{"n": 1}, {"n": 1}], "computed": "got",
            "__proto__": "a key like any other", "é": 1, "": 2
        })
    );
}

#[test]
fn a_value_without_a_json_form_is_refused_and_leaves_nothing_behind() {
    let report = posted(
        r#"
        const failure = value => { try { __inkPost(value); return "sent"; } catch (error) { return error.name; } };
        const cycle = { a: [] };
        cycle.a.push(cycle);
        let deep = [];
        for (let i = 0; i < 100000; i++) deep = [deep];
        const names = [undefined, () => 1, { big: 1n }, [1, cycle], deep, { get x() { throw new SyntaxError("no"); } }].map(failure);
        __inkPost(names);
    "#,
    );
    assert_eq!(
        report,
        json!(["TypeError", "TypeError", "TypeError", "TypeError", "RangeError", "SyntaxError"])
    );
}

#[test]
fn an_app_receives_what_the_host_sent() {
    let (runtime, events) = spawn(source_script(
        r#"
        globalThis.__inkReceive = value => __inkPost([Object.keys(value), Object.getPrototypeOf(value) === Object.prototype, value]);
        __inkPost("ready");
    "#,
    ));
    first_message_or_error(&events).unwrap();
    let sent = json!({"__proto__": {"a": 1}, "list": [[], {}, null, -3, 0.5, 9007199254740991_i64], "text": "é 😀 \u{0}"});
    runtime.send(parsed(&sent)).unwrap();
    let echoed = ink_test::posted(&first_message_or_error(&events).unwrap());
    assert_eq!(echoed[1], true);
    assert_eq!(echoed[2], sent);
    let mut keys: Vec<_> = echoed[0].as_array().unwrap().clone();
    keys.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    assert_eq!(keys, [json!("__proto__"), json!("list"), json!("text")]);
}

#[test]
fn text_keeps_each_character_wherever_it_falls() {
    // Text is read eight bytes at a time, so what needs care must be found at every place among them.
    let (runtime, events) = spawn(source_script(
        r#"
        const refuses = text => { try { JSON.parse(text); return false; } catch { return true; } };
        globalThis.__inkReceive = texts => __inkPost({
            texts, parsed: JSON.parse(JSON.stringify(texts)), keys: Object.keys(JSON.parse(JSON.stringify(Object.fromEntries(texts.map(text => [text, 1]))))),
            refused: texts.map(text => refuses('"' + text.slice(0, -1) + '\u0001 and more"')),
        });
        __inkPost("ready");
    "#,
    ));
    first_message_or_error(&events).unwrap();
    let texts: Vec<_> = ["\"", "\\", "\u{1f}", "\u{7f}", "é", "ÿ\"", "漢", "漢\\", "😀", "\u{0}"].iter()
        .flat_map(|special| (0..18).map(move |before| format!("{}{special}{}", "x".repeat(before), "y".repeat(17 - before))))
        .collect();
    runtime.send(parsed(json!(texts))).unwrap();
    let echoed = ink_test::posted(&first_message_or_error(&events).unwrap());
    assert_eq!(echoed["texts"], json!(texts));
    assert_eq!(echoed["parsed"], json!(texts));
    assert_eq!(echoed["keys"], json!(texts));
    assert_eq!(echoed["refused"], json!(vec![true; texts.len()]));
}

#[test]
fn a_bundle_runs_in_strict_mode() {
    // Modules are strict, and libraries rely on it to reject writes, as Zod does for `_def`.
    let report = posted(
        r#"
        const failure = write => { try { write(); return "silent"; } catch (error) { return error.name; } };
        __inkPost(JSON.stringify([
            (function () { return this; })() === undefined,
            failure(() => { Object.freeze({ a: 1 }).a = 2; }),
            failure(() => { undeclared = 1; }),
        ]));
    "#,
    );
    assert_eq!(report, json!([true, "TypeError", "ReferenceError"]));
}

#[test]
fn arithmetic_on_values_of_unknown_type_keeps_bigints() {
    // Curve arithmetic keeps remainders in locals and passes them on.
    let report = posted(
        r#"
        function kind(value) { return typeof value; }
        function remainder(value) { const modulus = BigInt(3); const result = value % modulus; return kind(result); }
        function negation(value) { const result = -value; return kind(result); }
        __inkPost(JSON.stringify([remainder(BigInt(5), BigInt(3)), negation(BigInt(5))]));
    "#,
    );
    assert_eq!(report, json!(["bigint", "bigint"]));
}

// Hosts format as `en-US` does unless they are told otherwise.
#[test]
fn dates_have_numeric_locale_formats() {
    let report = posted(
        r#"
        const night = new Date(2026, 0, 5, 0, 7, 9), noon = new Date(2026, 10, 25, 12, 30, 0);
        __inkPost(JSON.stringify([
            night.toLocaleString(), night.toLocaleDateString(), night.toLocaleTimeString(),
            noon.toLocaleString(), new Date(NaN).toLocaleDateString(),
        ]));
    "#,
    );
    assert_eq!(
        report,
        json!([
            "1/5/2026, 12:07:09 AM", "1/5/2026", "12:07:09 AM",
            "11/25/2026, 12:30:00 PM", "Invalid Date"
        ])
    );
}

#[test]
fn text_sorts_as_readers_of_a_language_expect() {
    let report = posted(
        r#"
        const sorted = (words, ...rest) => words.toSorted((a, b) => a.localeCompare(b, ...rest)).join(" ");
        const names = ["Zoe", "élan", "zoe", "Édith", "Adam", "Öst", "Edith", "adam", "O'Hara", "Ohara"];
        __inkPost(JSON.stringify([
            names.toSorted((a, b) => a.localeCompare(b)).join(" "),
            sorted(["zebra", "ängel", "orm", "åska", "öl", "ara"]),
            sorted(["zebra", "ängel", "orm", "åska", "öl", "ara"], "sv"),
            sorted(["zebra", "ängel", "orm", "åska", "öl", "ara"], ["tlh", "sv-SE"]),
            sorted(["chata", "cihla", "hora", "dům"], "cs"),
            sorted(["Äd", "Ad", "Af"], "de-u-co-phonebk"),
            sorted(["丁", "一", "丙"], "zh-CN"), sorted(["丁", "一", "丙"], "zh-TW"),
        ]));
    "#,
    );
    assert_eq!(report, json!([
        "adam Adam Edith Édith élan O'Hara Ohara Öst zoe Zoe",
        "ängel ara åska öl orm zebra", "ara orm zebra åska ängel öl", "ara orm zebra åska ängel öl",
        "cihla dům hora chata", "Ad Äd Af", "丙 丁 一", "一 丁 丙",
    ]));
}

#[test]
fn comparisons_of_text_follow_their_options() {
    let report = posted(
        r#"
        const compare = (a, b, options) => a.localeCompare(b, undefined, options);
        const sensitivity = ["base", "accent", "case", "variant"].map(sensitivity =>
            [["a", "b"], ["a", "á"], ["a", "A"], ["a", "a"]].map(([a, b]) => compare(a, b, { sensitivity })));
        const changing = { numeric: true }, before = compare("Track 9", "Track 10", changing);
        changing.numeric = false;
        const uncurried = Function.prototype.call.bind(String.prototype.localeCompare);
        __inkPost(JSON.stringify([
            sensitivity, before, compare("Track 9", "Track 10", changing), "9".localeCompare("10", "en-u-kn"),
            compare("a", "A", { caseFirst: "upper" }), "a".localeCompare("A", "da"),
            compare("co-op", "coop", { ignorePunctuation: true }), "é".localeCompare("é"),
            "AE".localeCompare("Ä", "de", { usage: "search", sensitivity: "base" }),
            uncurried("a", "A", "en", { sensitivity: "base" }), "undefined".localeCompare(),
        ]));
    "#,
    );
    assert_eq!(report, json!([
        [[-1, 0, 0, 0], [-1, -1, 0, 0], [-1, 0, -1, 0], [-1, -1, -1, 0]],
        -1, 1, -1, 1, 1, 0, 0, 0, 0, 0
    ]));
}

#[test]
fn comparisons_of_text_refuse_what_the_specification_does() {
    let report = posted(
        r#"
        const refusal = run => { try { return String(run()); } catch (error) { return error.name; } };
        __inkPost(JSON.stringify([
            ...["de_DE", "i", "", "en-u", "de-1996-1996", null, [1]].map(locales => refusal(() => "a".localeCompare("b", locales))),
            ...[null, { usage: "find" }, { sensitivity: "loose" }, { caseFirst: "none" }, { localeMatcher: "exact" }, { collation: "x" }]
                .map(options => refusal(() => "a".localeCompare("b", "en", options))),
            refusal(() => String.prototype.localeCompare.call(null, "b")), refusal(() => "a".localeCompare(Symbol("b"))),
            refusal(() => "a".localeCompare("b", "tlh")), refusal(() => "a".localeCompare("b", [])),
        ]));
    "#,
    );
    let refused = "RangeError RangeError RangeError RangeError RangeError TypeError TypeError \
        TypeError RangeError RangeError RangeError RangeError RangeError TypeError TypeError -1 -1";
    assert_eq!(report, json!(refused.split_whitespace().collect::<Vec<_>>()));
}

#[test]
fn a_collator_compares_and_says_how() {
    let report = posted(
        r#"
        const { compare } = new Intl.Collator("sv-u-kn", { caseFirst: "upper" });
        const options = (...args) => Object.values(new Intl.Collator(...args).resolvedOptions()).join(" ");
        __inkPost(JSON.stringify([
            ["öl 10", "zebra", "öl 9", "ara", "Ara"].sort(compare).join(),
            options(), options("sv-u-kn-kf-upper", { numeric: false }), options("de-u-co-phonebk"), options("th", { sensitivity: "base" }),
            Intl.Collator.supportedLocalesOf(["sv-SE", "tlh", "zh-TW"]).join(),
        ]));
    "#,
    );
    assert_eq!(report, json!([
        "Ara,ara,zebra,öl 9,öl 10",
        "en-US sort variant false default false false", "sv-u-kf-upper sort variant false default false upper",
        "de-u-co-phonebk sort variant false phonebk false false", "th sort base true default false false",
        "sv-SE,zh-TW"
    ]));
}

#[test]
fn a_list_sorted_by_date_and_name_orders_names_as_any_other() {
    let (runtime, events) = compiled_runtime("runtime", "bridge");
    let rows = [("2026-02-01", "Zoe"), ("2026-02-01", "Édith"), ("2026-02-01", "adam"), ("2026-03-01", "Öst"), ("2026-02-01", "Edith")]
        .map(|(date, title)| json!({ "date": date, "title": title }));
    runtime.send(parsed(json!({ "type": "test", "command": "sort", "value": rows }))).unwrap();
    assert_eq!(
        message(&events, |value| value["label"] == "sorted")["value"],
        json!([["Öst", "adam", "Edith", "Édith", "Zoe"], ["adam", "Edith", "Édith", "Öst", "Zoe"]])
    );
}

#[test]
fn list_checks_accept_only_plain_elements() {
    // `List` reads rows directly once these pass, so a getter must not run and a hole must not count.
    let report = posted(
        r#"
        let reads = 0;
        const rows = [0, undefined, null, "a", {}];
        const getter = Object.defineProperty([...rows], 1, { get() { reads++; } });
        const inspected = [...rows];
        Object.keys(inspected);
        const readOnly = Object.defineProperty([...rows], 1, { value: undefined, writable: false });
        const restored = Object.defineProperty([...rows], 1, { get() { reads++; }, configurable: true });
        Object.defineProperty(restored, 1, { value: undefined, writable: true, enumerable: true });
        const same = (before, earlier, after, later, count) => __inkSameArrayRange(before, earlier, after, later, count);
        __inkPost(JSON.stringify({
            plain: [[], rows, inspected, readOnly, restored, Object.freeze([...rows])].map(__inkIsDenseArray),
            other: [getter, [1, , 2], new Array(2), new Proxy(rows, {}), { length: 0 }, "ab"].map(__inkIsDenseArray),
            same: [
                same(rows, 0, inspected, 0, 5), same(rows, 1, inspected, 1, 4), same(inspected, 3, ["a"], 0, 1),
                same([NaN], 0, [NaN], 0, 1), same(rows, 0, readOnly, 0, 5),
            ],
            different: [
                same([0], 0, [-0], 0, 1), same(rows, 0, inspected, 0, 6), same(rows, 0, getter, 0, 5),
                same(rows, 0, inspected, 1, 2), same([,], 0, [undefined], 0, 1),
            ],
            reads,
        }));
    "#,
    );
    assert_eq!(report, json!({
        "plain": [true, true, true, true, true, true],
        "other": [false, false, false, false, false, false],
        "same": [true, true, true, true, true],
        "different": [false, false, false, false, false],
        "reads": 0,
    }));
}

#[test]
fn only_values_without_code_count_as_plain_data() {
    // `List` skips its own check of rows that pass, so nothing that could run code or change by itself may.
    let report = posted(
        r#"
        let reads = 0;
        const row = { id: 1, tags: ["a", , null], at: { x: 0.5, y: undefined }, open: () => 1, [Symbol("s")]: 2n };
        const cycle = { inner: [] };
        cycle.inner.push(cycle);
        class Row { id = 1 }
        const looked = function () {};
        looked.prototype.extra = 1;
        const plain = [1, "a", null, row, [row, row], Object.create(null), Object.freeze({ ...row })];
        const other = [
            { get id() { reads++; } }, [{ deep: { get id() { reads++; } } }],
            Object.defineProperty([1], 0, { get() { reads++; } }),
            new Proxy(row, {}), { row: new Proxy({}, {}) }, new Row(), { made: new Row() }, new Date(0), new Map(), cycle,
            { toString() { return "a"; } }, { valueOf: () => 1 }, { [Symbol.toPrimitive]: () => 1 }, { looked },
        ];
        const check = typeof __inkIsPlainData === "function" ? __inkIsPlainData : undefined;
        __inkPost(JSON.stringify(check ? { plain: plain.map(value => check(value)), other: other.map(value => check(value)), reads } : null));
    "#,
    );
    if !ink_test::compiled_engine() {
        return;
    }
    assert_eq!(report, json!({ "plain": vec![true; 7], "other": vec![false; 14], "reads": 0 }));
}

#[test]
fn a_probe_for_evaluating_strings_answers_for_every_string() {
    // Zod probes with an empty function, then writes its parsers as source.
    let report = posted(
        r#"
        let probed = true;
        try { new Function(""); } catch { probed = false; }
        let evaluated = true;
        try { new Function("return " + Date.now())(); } catch { evaluated = false; }
        __inkPost(JSON.stringify({ agree: probed === evaluated }));
    "#,
    );
    assert_eq!(report, json!({ "agree": true }));
}

fn gated_runtime() -> (
    AppRuntime,
    ink_runtime::EventReceiver,
    std::sync::mpsc::Sender<()>,
) {
    let (entered, entering) = std::sync::mpsc::channel();
    let (release, waiting) = std::sync::mpsc::channel();
    let script = source_script("globalThis.__inkReceive = message => __inkPost(message);");
    // Holds the JavaScript thread before the app starts, so commands stay queued.
    let (runtime, events) = spawn(Script::Load(Box::new(move || {
        entered.send(()).unwrap();
        waiting
            .recv_timeout(WAIT)
            .expect("test did not release its startup gate");
        Ok(script)
    })));
    entering.recv_timeout(WAIT).unwrap();
    (runtime, events, release)
}

#[test]
fn latest_delivery_coalesces_by_key_and_releases_replaced_payload_bytes() {
    let (runtime, events, release) = gated_runtime();
    for index in 0..100 {
        runtime
            .send_latest(7, parsed(json!({"value":index})))
            .unwrap();
    }
    runtime
        .send_latest(8, parsed(json!({"value":"other"})))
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
        // A string of this length fills a message of 1 MiB.
        runtime.send("x".repeat(1024 * 1024 - 4)).unwrap();
    }
    assert_eq!(runtime.queue_metrics().0, 16 * 1024 * 1024);
    assert!(
        runtime
            .send("x")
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
        for (let id = 1; id <= 16; id++) __inkPostBytes({type:'call', binary:true, id}, new Uint8Array(524288).fill(id));
        try { __inkPostBytes({type:'call', binary:true, id:17}, new Uint8Array([17])); }
        catch (error) { __inkPost(JSON.stringify({type:'full', message:error.message})); }
        globalThis.__inkReceive = () => __inkPostBytes({type:'call', binary:true, id:18}, new Uint8Array([18]));
    "#;
    let (runtime, events) = spawn(source_script(source));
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
    runtime.send("release").unwrap();
    message(&events, |value| value["id"] == 18);
    assert_eq!(runtime.take_bytes(18), Some(vec![18]));
    assert_eq!(runtime.take_bytes(2).unwrap().len(), 512 * 1024);
}

fn first_message_or_error(events: &ink_runtime::EventReceiver) -> Result<Value, String> {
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
fn indexed_writes_respect_setters_and_closed_arrays() {
    let report = posted(
        r#"
        const write = (list, index, value) => { try { list[index] = value; return "ok"; } catch (error) { return error.name; } };
        const calls = [];
        const setter = Object.defineProperty([1, 2, 3], 1, { get: () => "get", set: value => calls.push(value) });
        const readOnly = Object.defineProperty([1, 2, 3], 1, { value: 2, writable: false });
        const sealed = Object.seal([1, 2, 3]);
        const inherited = Object.setPrototypeOf([1], Object.defineProperty([], 1, { set: value => calls.push("inherited " + value) }));
        const inspected = [1, , 3];
        Object.keys(inspected);
        __inkPost(JSON.stringify([
            [write(setter, 1, 9), write(setter, 0, 9), setter.join()],
            [write(readOnly, 1, 9), write(readOnly, 0, 9), readOnly.join()],
            [write(sealed, 1, 9), write(sealed, 3, 9), sealed.join()],
            [write(inherited, 1, 9), inherited.join()],
            [write(inspected, 0, 9), write(inspected, 1, 9), write(inspected, 3, 9), inspected.join()],
            calls,
        ]));
    "#,
    );
    assert_eq!(report, json!([
        ["ok", "ok", "9,get,3"],
        ["TypeError", "ok", "9,2,3"],
        ["ok", "TypeError", "1,9,3"],
        ["ok", "1"],
        ["ok", "ok", "ok", "9,9,3,9"],
        [9, "inherited 9"],
    ]));
}

#[test]
fn frozen_arrays_refuse_every_write() {
    let (_runtime, events) = spawn(source_script(
        "const list = Object.freeze([2, 1]);\nconst refused = [() => { list[0] = 9; }, () => { list[2] = 9; }, () => list.sort(), () => list.reverse(), () => { delete list[0]; }].map(write => { try { write(); return false; } catch { return true; } });\nconst closed = Object.preventExtensions([1]);\ntry { closed[1] = 2; } catch {}\n__inkPost(JSON.stringify([refused, list, closed.length]));",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("[[true,true,true,true,true],[2,1],1]"));
}

#[test]
fn reflect_set_reports_refusals_and_throws_what_a_setter_throws() {
    let (_runtime, events) = spawn(source_script(
        "const list = [1];\nObject.defineProperty(list, 0, { writable: false });\nlet thrown = 'nothing';\ntry { Reflect.set({ set value(next) { throw new RangeError('no'); } }, 'value', 1); } catch (error) { thrown = error.name; }\n__inkPost(JSON.stringify([Reflect.set(list, 0, 2), list[0], thrown]));",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("[false,1,\"RangeError\"]"));
}

#[test]
fn functions_and_built_in_objects_tell_what_kind_they_are() {
    let (_runtime, events) = spawn(source_script(
        "async function waits() { await 1; }\nconst tag = value => Object.prototype.toString.call(value).slice(8, -1);\n__inkPost([(async () => 1).constructor.name, waits.constructor.name, waits[Symbol.toStringTag], tag(waits), waits instanceof Function, function* () {}.constructor.name, (() => 1).constructor.name, tag(() => 1), tag(Promise.resolve()), tag(new Float32Array(1)), tag(new Float64Array(1)), tag(new Uint8Array(1)), typeof Function.prototype, typeof Function.prototype(1)].join());",
    ));
    assert_eq!(
        first_message_or_error(&events).unwrap(),
        Value::from("AsyncFunction,AsyncFunction,AsyncFunction,AsyncFunction,true,GeneratorFunction,Function,Function,Promise,Float32Array,Float64Array,Uint8Array,function,undefined")
    );
}

#[test]
fn a_repeated_group_matches_past_65535_times() {
    let (_runtime, events) = spawn(source_script(
        "__inkPost(String(/^(?:a|bc)+$/.test('bc'.repeat(70000))));",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("true"));
}

#[test]
fn a_loosely_compared_constant_keeps_its_branch() {
    let (_runtime, events) = spawn(source_script(
        "let taken = 'neither';\nif (true == 1) taken = 'then'; else taken = 'else';\n__inkPost(taken);",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("then"));
}

#[test]
fn bigints_read_padded_strings_and_serialise_through_to_json() {
    let (_runtime, events) = spawn(source_script(
        "BigInt.prototype.toJSON = function () { return String(this); };\n__inkPost(JSON.stringify([BigInt(' 12 '), BigInt(''), BigInt('\\n0x1f')]));",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("[\"12\",\"0\",\"31\"]"));
}

#[test]
fn a_global_that_the_program_may_replace_is_there_until_it_does() {
    let (_runtime, events) = spawn(source_script(
        "if (typeof BigInt === 'undefined') BigInt = function () { return 'replaced'; };\n__inkPost(typeof BigInt(3));",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("bigint"));
}

#[test]
fn a_method_is_found_by_a_name_put_together_as_the_program_runs() {
    let (_runtime, events) = spawn(source_script(
        "const date = new Date(0), set = (utc, part, value) => date['set' + (utc ? 'UTC' : '') + part](value);
        set(true, 'Hours', 5);
        set(true, 'FullYear', 2001);
        const read = part => date[`getUTC${part}`]();
        const text = 'ab'['pad'.concat('Start')](4, '-');
        __inkPost([read('Hours'), read('FullYear'), text, ...'indexOf at'.split(' ').map(name => [3, 4][name](1))].join());",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("5,2001,--ab,-1,4"));
}

#[test]
fn importing_what_is_not_in_the_bundle_rejects() {
    let (_runtime, events) = spawn(source_script(
        "import('worker_' + 'threads').then(() => __inkPost('found'), () => __inkPost('rejected'));",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("rejected"));
}

#[test]
fn a_program_clears_the_stack_of_an_error() {
    if !compiled_engine() {
        return; // QuickJS only takes text for a stack.
    }
    let (_runtime, events) = spawn(source_script(
        "const error = new Error('kept');\nerror.stack = undefined;\n__inkPost([error.stack, error.message].join());",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from(",kept"));
}

#[test]
fn a_program_finds_the_global_object_without_its_name() {
    let (_runtime, events) = spawn(source_script(
        "__inkPost([new Function('return this')() === globalThis, Function(' return this; ')() === globalThis].join());",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("true,true"));
}

/// What the engine of development builds has beyond a release: its own error, and memory that no app can share.
const DEVELOPMENT_GLOBALS: [&str; 3] = ["InternalError", "SharedArrayBuffer", "Atomics"];

#[test]
fn a_release_has_the_globals_of_a_development_build_however_a_program_looks_for_them() {
    let (_runtime, events) = spawn(
        "__inkPost(JSON.stringify(Object.getOwnPropertyNames(globalThis).map(name => [name, typeof globalThis[name]])));".into(),
    );
    let globals: Vec<(String, String)> = serde_json::from_str(first_message_or_error(&events).unwrap().as_str().unwrap()).unwrap();
    let globals: Vec<_> = globals.iter().filter(|(name, _)| !name.starts_with("__ink") && !DEVELOPMENT_GLOBALS.contains(&name.as_str())).collect();
    let each = |line: &dyn Fn(&str) -> String| globals.iter().map(|(name, _)| line(name)).collect::<String>();
    // Each way is a program of its own, because what one looks for is there for the others too.
    let programs = [
        each(&|name| format!("found.push(typeof {name});")),
        each(&|name| format!("found.push(typeof globalThis.{name});")),
        each(&|name| format!("found.push('{name}' in globalThis ? typeof globalThis['{name}'] : 'missing');")),
        format!("const root = typeof globalThis === 'object' ? globalThis : {{}}; {}", each(&|name| format!("{{ const {{ {name}: value }} = root; found.push(typeof value); }}"))),
        format!("(function (root) {{ {} }})(this);", each(&|name| format!("found.push(typeof root.{name});"))),
        format!("const root = Function('return this')(); for (const name of [{}]) found.push(typeof root[name]);", each(&|name| format!("'{name}',"))),
    ];
    std::thread::scope(|scope| {
        for program in &programs {
            let globals = &globals;
            scope.spawn(move || {
                let found = posted(&format!("const found = []; {program} __inkPost(JSON.stringify(found));"));
                let found = found.as_array().unwrap();
                assert_eq!(found.len(), globals.len());
                for ((name, kind), found) in globals.iter().zip(found) {
                    assert_eq!(found, kind, "{name} in {}", &program[..60]);
                }
            });
        }
    });
}

#[test]
fn a_namespace_is_there_for_a_program_that_names_no_member_of_it() {
    let (_runtime, events) = spawn(source_script("__inkPost([typeof console, typeof globalThis.performance].join());"));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("object,object"));
}

// https://dom.spec.whatwg.org/#abort-signal-garbage-collection
#[test]
fn a_dependent_abort_signal_lasts_while_something_listens_to_it() {
    let source = r#"
        const { AbortController } = globalThis;
        const source = new AbortController(), other = new AbortController(), quiet = [];
        const fired = { listener: 0, property: 0, timeout: 0, option: 0 };
        const listener = () => {}, watch = signal => (quiet.push(new WeakRef(signal)), signal);
        function listen() {
            for (let i = 0; i < 20; i++) {
                AbortSignal.any([source.signal, other.signal]).addEventListener("abort", () => fired.listener++);
                AbortSignal.any([AbortSignal.any([source.signal])]).onabort = () => fired.property++;
                AbortSignal.any([AbortSignal.timeout(20)]).addEventListener("abort", () => fired.timeout++);
                const target = new EventTarget(), type = "event" + i;
                target.addEventListener(type, () => fired.option++, { signal: AbortSignal.any([source.signal]) });
                targets.push(() => target.dispatchEvent(new Event(type)));
            }
        }
        function listenNoMore() {
            for (let i = 0; i < 200; i++) {
                watch(AbortSignal.any([source.signal]));
                const removed = watch(AbortSignal.any([source.signal]));
                removed.addEventListener("abort", listener);
                removed.removeEventListener("abort", listener);
                const cleared = watch(AbortSignal.any([source.signal]));
                cleared.onabort = listener;
                cleared.onabort = null;
                const target = new EventTarget();
                target.addEventListener("event", listener, { signal: watch(AbortSignal.any([source.signal])) });
                target.removeEventListener("event", listener);
                const aborted = new AbortController();
                watch(AbortSignal.any([source.signal, aborted.signal])).addEventListener("abort", listener);
                aborted.abort();
            }
        }
        const targets = [];
        listen();
        listenNoMore();
        let turns = 0, junk;
        (function churn() {
            for (let i = 0; i < 100000; i++) { junk = { i, list: [i, {}] }; junk.self = junk; }
            if (++turns < 6) return setTimeout(churn, 10);
            const kept = quiet.filter(signal => signal.deref()).length;
            source.abort();
            targets.forEach(dispatch => dispatch());
            // Something on the stack can look like a pointer to one of them.
            __inkPost(JSON.stringify({ ...fired, collected: kept < 10 }));
        })();
    "#;
    assert_eq!(posted(source), json!({"listener": 20, "property": 20, "timeout": 20, "option": 0, "collected": true}));
}

#[test]
fn concat_called_on_the_array_prototype_joins_its_arguments() {
    let (_runtime, events) = spawn(source_script(
        "__inkPost(JSON.stringify(Array.prototype.concat(...[[1], [2, 3]], 4)));",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("[1,2,3,4]"));
}

#[test]
fn dates_have_time_zones_of_one_digit() {
    let (_runtime, events) = spawn(source_script(
        "__inkPost(new Date('Mon, 11 Feb 2019 09:46:50 GMT+1').toISOString());",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("2019-02-11T08:46:50.000Z"));
}

#[test]
fn structured_clone_copies_a_graph_and_refuses_what_it_cannot_copy() {
    let (_runtime, events) = spawn(source_script(
        "class Point { constructor() { this.x = 1; } }
        const source = { list: [1, , 3], date: new Date(5), map: new Map([['k', new Set([1n])]]), point: new Point(), bytes: new Uint8Array([1, 2, 3]).subarray(1), error: new RangeError('no', { cause: 7 }) };
        source.self = source;
        const copy = structuredClone(source);
        source.bytes[0] = 9;
        const refused = value => { try { structuredClone(value); return 'copied'; } catch (error) { return error.name; } };
        __inkPost(JSON.stringify([
          copy !== source && copy.self === copy, copy.list.length, 1 in copy.list, copy.date.getTime(), copy.map.get('k').has(1n),
          copy.point instanceof Point, copy.point.x, [...copy.bytes], copy.error instanceof RangeError, copy.error.message, copy.error.cause,
          refused(() => 1), refused({ a: Symbol() }), refused(Promise.resolve()),
        ]));",
    ));
    assert_eq!(
        first_message_or_error(&events).unwrap(),
        Value::from("[true,3,false,5,true,false,1,[2,3],true,\"no\",7,\"DataCloneError\",\"DataCloneError\",\"DataCloneError\"]")
    );
}

#[test]
fn a_bigint_literal_names_a_property() {
    let (_runtime, events) = spawn(source_script(
        "__inkPost(Object.keys({ 999999999999999999n: 1, 1n() {}, 0x10n: 3 }).join());",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("1,16,999999999999999999"));
}

#[test]
fn reflect_construct_reads_an_array_like() {
    let (_runtime, events) = spawn(source_script(
        "let thrown; try { Reflect.construct(function () {}, { get length() { throw new Error('length'); } }); } catch (error) { thrown = error.message; }\n__inkPost(thrown + ',' + Reflect.construct(Array, { length: 2, 0: 'a', 1: 'b' }).join(''));",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("length,ab"));
}

#[test]
fn a_parenthesised_optional_member_call_compiles() {
    let (_runtime, events) = spawn(source_script(
        "const a = { b() { return this._b; }, _b: { c: 'c' } };\n__inkPost((a?.b)().c);",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("c"));
}

#[test]
fn a_template_tag_gets_one_frozen_strings_object_per_call_site() {
    let (_runtime, events) = spawn(source_script(
        "const tag = (strings) => strings;\nconst at = (value) => tag`a${value}b`;\n__inkPost([at(1) === at(2), Object.isFrozen(at(1)), Object.isFrozen(at(1).raw), at(1) === tag`a${1}b`].join());",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("true,true,true,false"));
}

#[test]
fn bigint_as_int_n_wraps_at_any_width() {
    let (_runtime, events) = spawn(source_script(
        "__inkPost([BigInt.asIntN(64, 2n ** 63n), BigInt.asUintN(65, -1n), -0x80000001n].join());",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("-9223372036854775808,36893488147419103231,-2147483649"));
}

#[test]
fn reflect_set_writes_typed_array_elements() {
    let (_runtime, events) = spawn(source_script(
        "const bytes = new Uint8Array([42]);\n__inkPost([Reflect.set(bytes, '0', 7), Reflect.set(bytes, '-0', 1), Reflect.set(bytes, 9, 1), bytes[0], Object.keys(bytes)].join());",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("true,true,true,7,0"));
}

#[test]
fn a_var_may_share_its_name_with_a_function() {
    let (_runtime, events) = spawn(source_script(
        "const before = typeof twice;\nvar twice = 1;\nfunction twice() {}\n__inkPost([before, twice].join());",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("function,1"));
}

#[test]
fn a_negative_bigint_is_truthy() {
    let (_runtime, events) = spawn(source_script(
        "const at = (value) => value;\n__inkPost([!at(-1n), at(-5n) ? 1 : 0, Boolean(at(-5n)), !at(0n), at(-(2n ** 70n)) && 2].map(String).join());",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("false,1,true,true,2"));
}

#[test]
fn a_function_declared_after_a_var_of_its_name_is_kept() {
    let (_runtime, events) = spawn(source_script(
        "var held;\nfunction held(value) { return value; }\n__inkPost(held(\"kept\"));",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("kept"));
}

#[test]
fn sets_and_maps_keep_a_negative_zero_key_as_zero() {
    let (_runtime, events) = spawn(source_script(
        "const sign = (value) => Object.is(value, -0) ? '-' : '+';\n__inkPost([...new Set([-0]), ...new Map([[-0, 1]]).keys()].map(sign).join());",
    ));
    assert_eq!(first_message_or_error(&events).unwrap(), "+,+");
}

#[test]
fn a_loop_binds_its_declarations_before_closures_read_them() {
    let report = posted(
        r#"
        const seen = [];
        for (const key in { a: 1 }) {
            const early = () => later;
            class Own {
                static made = 0;
                #secret() { return key; }
                constructor() { Own.made++; }
                read() { return this.#secret() + new Other().name; }
            }
            class Other { name = "b"; }
            let later = 2;
            seen.push(new Own().read(), Own.made, early());
        }
        for (let i = 3; i < 5; i++) {
            const early = () => found;
            let { a: found = i } = {};
            found *= 2;
            seen.push(early());
        }
        __inkPost(JSON.stringify(seen));
    "#,
    );
    assert_eq!(report, json!(["ab", 1, 2, 6, 8]));
}

#[test]
fn development_errors_say_where_they_were_thrown() {
    let source = "function fail() {\n  throw new Error('from line two');\n}\nPromise.resolve().then(fail);\n";
    let (_runtime, events) = spawn(source.into());
    let deadline = Instant::now() + WAIT;
    let error = loop {
        if let Event::Error(error) = next_event(&events, deadline) { break error; }
    };
    assert!(error.contains("from line two"), "{error}");
    assert!(error.contains("app.js:2"), "{error}");
}

#[test]
fn deferred_loaders_supply_the_app_and_web_runtime() {
    let (_runtime, events) = AppRuntime::spawn_script(
        Script::Load(Box::new(|| Ok("__inkLoadWeb(); __inkPost(globalThis.webValue);".into()))),
        || {},
        Some(|| Ok("globalThis.webValue = 'web ready';".into())),
        None,
    ).unwrap();
    assert_eq!(first_message_or_error(&events).unwrap(), Value::from("web ready"));
}

#[test]
fn a_commit_replaces_only_unpaired_surrogates() {
    // An escaped backslash before "ud800" is text, not an escape to replace.
    let (_runtime, events) = spawn(Script::Compiled(compile_source(
        r"__inkCommit([{op:'text', changes:[1, 'a\ud800b\\ud800\\\udc00\ud83d\ude00\udfff']}]);",
    ), Entry::App));
    let deadline = Instant::now() + WAIT;
    let commit = loop {
        match next_event(&events, deadline) {
            Event::Commit(commit) => break commit,
            Event::Error(error) => panic!("{error}"),
            _ => {}
        }
    };
    let [ink_protocol::Operation::Text { values, .. }] = &commit.0[..] else { panic!("expected a text update") };
    assert_eq!(values[0], "a\u{fffd}b\\ud800\\\u{fffd}\u{1f600}\u{fffd}");
}

#[test]
fn a_commit_carries_properties_named_only_at_run_time() {
    // The compiler numbers the names it can see. "gap" and "nobody" are only in text.
    let (_runtime, events) = spawn(Script::Compiled(compile_source(
        r#"__inkCommit([{op:'create', id:1, type:'Stack', props:{title:'seen', ...JSON.parse('{"gap":10,"nobody":1}'), other:2}}]);"#,
    ), Entry::App));
    let deadline = Instant::now() + WAIT;
    let commit = loop {
        match next_event(&events, deadline) {
            Event::Commit(commit) => break commit,
            Event::Error(error) => panic!("{error}"),
            _ => {}
        }
    };
    let [ink_protocol::Operation::Create { props, .. }] = &commit.0[..] else { panic!("expected a new element") };
    let sent: Vec<_> = props.iter().map(|(name, value)| (name.name(), value.clone())).collect();
    assert_eq!(sent, [("title", Value::from("seen")), ("gap", Value::from(10))]);
}

#[test]
fn bytes_for_a_program_which_posts_none_are_dropped() {
    let (runtime, events) = spawn(Script::Compiled(compile_source(
        "globalThis.__inkReceive = (message, bytes) => __inkPost(message + ':' + typeof bytes);",
    ), Entry::App));
    runtime.send_bytes("reply", vec![1, 2, 3]).unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match next_event(&events, deadline) {
            Event::Message(value) => {
                assert_eq!(value, Value::from("reply:undefined"));
                break;
            }
            Event::Error(error) => panic!("{error}"),
            _ => {}
        }
    }
}
