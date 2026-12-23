//! Runs one test script and prints what it did first: `message` or `error`, a tab, then the text.
//! Each test has a process of its own, so a crash or hang fails only that test.
use ink_runtime::{AppRuntime, Entry, Event, Program, Script};

fn main() -> ink_error::Result<()> {
    let mut arguments = std::env::args().skip(1);
    let (Some(engine), Some(path)) = (arguments.next(), arguments.next()) else {
        ink_error::bail!("usage: ink-conformance quickjs <script.js> | compiled <library> <program name>");
    };
    let script = match engine.as_str() {
        "quickjs" => Script::Source(std::fs::read_to_string(path)?),
        "compiled" => {
            let name = arguments.next().ok_or_else(|| ink_error::error!("missing program name"))?;
            Script::Compiled(Program::open_named(path, &name)?, Entry::App)
        }
        _ => ink_error::bail!("unknown engine {engine}"),
    };
    let (_runtime, events) = AppRuntime::spawn_script(script, || {}, None::<fn() -> ink_error::Result<Script>>, None)?;
    loop {
        let (kind, text) = match events.recv()? {
            Event::Message(text) => ("message", ink_test::text(&text)),
            Event::Error(text) => ("error", text),
            Event::Stopped => ("error", "the runtime stopped".into()),
            _ => continue,
        };
        print!("{kind}\t{text}");
        return Ok(());
    }
}
