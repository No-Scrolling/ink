//! Runs one test script and prints what it did first: `message` or `error`, a tab, then the text.
//! Each test has a process of its own, so a crash or hang fails only that test.
use ink_runtime::{AppRuntime, Event, Program, Script};

fn main() -> anyhow::Result<()> {
    let mut arguments = std::env::args().skip(1);
    let (Some(engine), Some(path)) = (arguments.next(), arguments.next()) else {
        anyhow::bail!("usage: ink-conformance <quickjs|compiled> <script.js|program library>");
    };
    let script = match engine.as_str() {
        "quickjs" => Script::Source(std::fs::read_to_string(path)?),
        "compiled" => Script::Compiled(Program::open(path)?),
        _ => anyhow::bail!("unknown engine {engine}"),
    };
    let (_runtime, events) = AppRuntime::spawn_script(script, || {}, None::<fn() -> anyhow::Result<Script>>, None)?;
    loop {
        let (kind, text) = match events.recv()? {
            Event::Message(text) => ("message", text),
            Event::Error(text) => ("error", text),
            Event::Stopped => ("error", "the runtime stopped".into()),
            _ => continue,
        };
        print!("{kind}\t{text}");
        return Ok(());
    }
}
