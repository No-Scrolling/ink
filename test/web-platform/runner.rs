//! Runs a bundled Web Platform Test and prints each report it posts, one to a line, until it says
//! it is done or the app fails.
use ink_runtime::{Entry, AppRuntime, Event, Program, Script};

fn main() -> anyhow::Result<()> {
    let mut arguments = std::env::args().skip(1);
    let (Some(engine), Some(path)) = (arguments.next(), arguments.next()) else {
        anyhow::bail!("usage: ink-web-platform quickjs <script.js> | compiled <library>");
    };
    let script = match engine.as_str() {
        "quickjs" => Script::Source(std::fs::read_to_string(path)?),
        "compiled" => Script::Compiled(Program::open(path)?, Entry::App),
        _ => anyhow::bail!("unknown engine {engine}"),
    };
    let (_runtime, events) = AppRuntime::spawn_script(script, || {}, None::<fn() -> anyhow::Result<Script>>, None)?;
    loop {
        match events.recv()? {
            Event::Message(message) => {
                let text = ink_test::text(&message);
                println!("{text}");
                if text.starts_with("{\"done\":") {
                    return Ok(());
                }
            }
            Event::Error(text) => anyhow::bail!(text),
            Event::Stopped => anyhow::bail!("the runtime stopped"),
            _ => {}
        }
    }
}
