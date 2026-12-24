//! Real packages, through Ink's bundler and runtime. See `test/packages/README.md`.
use ink_runtime::{Event, Script};
use ink_test::{compiled_engine, compiled_runtime, fixture_path, fixture_script, message, next_event, spawn};
use serde_json::{Map, Value};
use std::time::{Duration, Instant};

/// Compiled tests run alongside others, some of which are long.
const APP_TIMEOUT: Duration = Duration::from_secs(120);

fn expected(app: &str) -> Map<String, Value> {
    let path = fixture_path("packages", app).join("../../../expected.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("expected.json")).unwrap()
}

fn check(app: &str) {
    let expected = expected(app);
    let (_runtime, events) = compiled_runtime("packages", app);
    let deadline = Instant::now() + APP_TIMEOUT;
    let mut actual = Map::new();
    loop {
        match next_event(&events, deadline) {
            Event::Message(source) => {
                let mut message = ink_test::posted(&source);
                match message["type"].as_str() {
                    Some("done") => break,
                    Some("check") => {
                        let name = message["name"].as_str().unwrap().to_owned();
                        let outcome = match message.get("thrown") {
                            Some(thrown) => serde_json::json!({ "thrown": thrown }),
                            None => message["value"].take(),
                        };
                        actual.insert(name, outcome);
                    }
                    _ => {}
                }
            }
            Event::Error(error) => panic!("runtime error: {error}\nfinished: {:?}", actual.keys()),
            Event::Stopped => panic!("runtime stopped early"),
            _ => {}
        }
    }
    let null = Value::Null;
    let wrong: Vec<String> = expected
        .keys()
        .chain(actual.keys().filter(|name| !expected.contains_key(*name)))
        .filter(|name| expected.get(*name) != actual.get(*name))
        .map(|name| {
            format!(
                "{name}\n  expected {}\n  actual   {}",
                expected.get(name).unwrap_or(&null),
                actual.get(name).unwrap_or(&null)
            )
        })
        .collect();
    assert!(wrong.is_empty(), "{} checks differ:\n{}", wrong.len(), wrong.join("\n"));
}

macro_rules! apps {
    ($($app:ident)*) => {
        $(#[test] fn $app() { check(stringify!($app)) })*

        // Other hosts have no time zones or languages to format with.
        #[test]
        #[cfg_attr(not(target_os = "macos"), ignore)]
        fn time_zones() {
            check("time_zones");
        }

        #[test]
        fn every_app_is_listed() {
            let apps = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../packages/apps");
            let mut found: Vec<_> = std::fs::read_dir(apps)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| !name.starts_with(['_', '.']) && name != "zod_published" && name != "longevity")
                .collect();
            found.sort();
            let mut listed = vec![$(stringify!($app)),*, "time_zones"];
            listed.sort();
            assert_eq!(found, listed);
        }
    };
}

apps! {
    chevrotain
    curves
    d3
    date_fns
    dayjs
    decimal
    effect_concurrency
    entities
    fflate
    flexsearch
    fuse
    graphql
    hashes
    htmlparser
    ids
    immer
    immutable
    io_ts
    jszip
    linkify
    lodash
    markdown
    markdown_ast
    mobx
    polyglot
    query
    redux
    rxjs
    valibot
    xstate
    zod
    zustand
    effect_core
    effect_react
    effect_schema
    effect_stream
}

/// Zod's own test files, each in a fresh runtime as Vitest would give it.
#[test]
fn zod_published() {
    let script = fixture_script("packages", "zod_published");
    let start = || {
        spawn(match &script {
            Script::Compiled(program, entry) => Script::Compiled(program, *entry),
            Script::Source(source) => Script::Source(source.clone()),
            _ => unreachable!(),
        })
    };
    let files = message(&start().1, |value| value["type"] == "files")["names"].take();
    let mut ran = 0;
    let mut failed = std::collections::BTreeMap::new();
    for file in files.as_array().unwrap() {
        let file = file.as_str().unwrap();
        let (runtime, events) = start();
        runtime.send(ink_test::parsed(serde_json::json!({ "type": "test", "file": file }))).unwrap();
        let result = message(&events, |value| value["type"] == "file");
        ran += result["ran"].as_u64().unwrap();
        for failure in result["failed"].as_array().unwrap() {
            failed.insert(format!("{file} | {}", failure[0].as_str().unwrap()), failure[1].to_string());
        }
    }
    let expected = expected("zod_published");
    let engine = if compiled_engine() { "compiled" } else { "quickjs" };
    let known: std::collections::BTreeSet<&str> = ["both", engine]
        .iter()
        .flat_map(|group| expected["known"][*group].as_object().unwrap().values())
        .flat_map(|tests| tests.as_array().unwrap())
        .map(|test| test.as_str().unwrap())
        .collect();
    let unexpected: Vec<String> = failed
        .iter()
        .filter(|(test, _)| !known.contains(test.as_str()))
        .map(|(test, message)| format!("{test}\n  {message}"))
        .collect();
    assert!(unexpected.is_empty(), "{} tests failed:\n{}", unexpected.len(), unexpected.join("\n"));
    let fixed: Vec<_> = known.iter().filter(|test| !failed.contains_key(**test)).collect();
    assert!(fixed.is_empty(), "these now pass, so remove them from expected.json: {fixed:#?}");
    assert_eq!(ran, expected["ran"].as_u64().unwrap());
}
