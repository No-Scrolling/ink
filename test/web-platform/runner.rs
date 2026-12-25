//! Runs a bundled Web Platform Test and prints each report it posts, one to a line, until it says
//! it is done or the app fails.
use ink_runtime::{Entry, AppRuntime, Event, Program, Script};

fn main() -> ink_error::Result<()> {
    let mut arguments = std::env::args().skip(1);
    let (Some(engine), Some(path)) = (arguments.next(), arguments.next()) else {
        ink_error::bail!("usage: ink-web-platform quickjs <script.js> | compiled <library>");
    };
    let script = match engine.as_str() {
        "quickjs" => Script::Source(std::fs::read_to_string(path)?),
        "compiled" => Script::Compiled(Program::open(path)?, Entry::App),
        _ => ink_error::bail!("unknown engine {engine}"),
    };
    let (_runtime, events) = AppRuntime::spawn_script(script, || {}, None::<fn() -> ink_error::Result<Script>>, None)?;
    loop {
        match events.recv()? {
            Event::Message(message) => {
                let text = ink_test::text(&message);
                println!("{text}");
                if text.starts_with("{\"done\":") {
                    return Ok(());
                }
            }
            Event::Error(text) => return Err(ink_error::Error::new(text)),
            Event::Stopped => ink_error::bail!("the runtime stopped"),
            _ => {}
        }
    }
}
