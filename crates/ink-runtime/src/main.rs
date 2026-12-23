use std::{env, fs, io::BufRead, path::Path, sync::Arc, thread, time::Duration};

use ink_error::{Context, Result, bail, error};
use ink_runtime::{AppRuntime, Entry, Event, Program, Script};

fn main() -> Result<()> {
    let path = env::args()
        .nth(1)
        .context("usage: ink-runtime <bundle.js|program.dylib|program.so>")?;
    let script = match Path::new(&path).extension().and_then(|extension| extension.to_str()) {
        Some("dylib" | "so") => Script::Compiled(Program::open(&path)?, Entry::App),
        _ => Script::Source(fs::read_to_string(&path).map_err(|error| error!("could not read {path}: {error}"))?),
    };
    let (runtime, events) = AppRuntime::spawn_script(script, || {}, None::<fn() -> Result<Script>>, None)?;
    let runtime = Arc::new(runtime);
    let input = runtime.clone();
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            // Piped input arrives faster than the app reads it, and a full queue ends the runtime.
            while input.queue_metrics().0 > 0 {
                thread::sleep(Duration::from_millis(1));
            }
            let Ok(message) = ink_protocol::json::parse(&line) else {
                eprintln!("not a JSON message: {line}");
                break;
            };
            if input.send(message).is_err() {
                break;
            }
        }
    });
    while let Ok(event) = events.recv() {
        match event {
            Event::Commit(commit) => println!(r#"{{"type":"commit","operations":{}}}"#, commit.0.len()),
            Event::Message(message) => println!("{}", ink_protocol::json::write(&message)),
            Event::Error(message) => bail!("{message}"),
            Event::Stopped => break,
            Event::Ready => {}
        }
    }
    Ok(())
}
