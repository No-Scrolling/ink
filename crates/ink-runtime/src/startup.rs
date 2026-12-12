use super::{Script, bytecode};
use anyhow::{Context as _, Result, anyhow};
use rquickjs::{Context, Runtime};
use std::{
    sync::mpsc,
    thread::{self, JoinHandle},
};

fn javascript_thread() -> thread::Builder {
    thread::Builder::new()
        .name("ink-js".into())
        .stack_size(2 * 1024 * 1024)
}

pub(super) fn context() -> Result<(Runtime, Context)> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(64 * 1024 * 1024);
    runtime.set_max_stack_size(if cfg!(target_os = "android") {
        512 * 1024
    } else {
        1024 * 1024
    });
    let context = Context::full(&runtime)?;
    Ok((runtime, context))
}

pub(super) enum Entry {
    Cold(Script),
    // Keep the function and context on their owning thread, including on cancellation.
    Decoded {
        function: bytecode::Decoded,
        context: Context,
        runtime: Runtime,
    },
}

type Launch = Box<dyn FnOnce(Result<Entry>) + Send>;

enum Start {
    Cold(Script),
    Preparing(mpsc::Sender<Launch>, JoinHandle<()>),
}

/// An installed bundle can decode while the platform constructs the activity.
/// No app code runs until the platform provides its host and starts the bundle.
pub struct AppBundle(Start);

impl From<Script> for AppBundle {
    fn from(script: Script) -> Self {
        Self(Start::Cold(script))
    }
}

impl AppBundle {
    pub fn prepare(script: Script) -> Result<Self> {
        if script.is_native_screen() {
            return Ok(script.into());
        }
        let Script::Bytecode(bytes) = script else {
            return Ok(script.into());
        };
        let (send, receive) = mpsc::channel::<Launch>();
        let thread = javascript_thread().spawn(move || {
            #[cfg(target_os = "android")]
            let affinity = crate::cpu_affinity::prefer_performance();
            let entry = decode(&bytes);
            drop(bytes);
            #[cfg(target_os = "android")]
            drop(affinity);
            // Dropping an unclaimed bundle disconnects the channel and frees the VM.
            if let Ok(launch) = receive.recv() {
                launch(entry);
            }
        })?;
        Ok(Self(Start::Preparing(send, thread)))
    }

    pub(super) fn launch(
        self,
        launch: impl FnOnce(Result<Entry>) + Send + 'static,
    ) -> Result<JoinHandle<()>> {
        match self.0 {
            Start::Cold(script) => javascript_thread()
                .spawn(move || launch(Ok(Entry::Cold(script))))
                .context("could not start the JavaScript thread"),
            Start::Preparing(send, thread) => {
                send.send(Box::new(launch))
                    .map_err(|_| anyhow!("JavaScript preparation stopped"))?;
                Ok(thread)
            }
        }
    }
}

fn decode(bytes: &[u8]) -> Result<Entry> {
    let (runtime, context) = context()?;
    let function = context.with(|ctx| bytecode::Decoded::load(&ctx, bytes))?;
    Ok(Entry::Decoded {
        function,
        context,
        runtime,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppRuntime, Event, compile};
    use std::time::Duration;

    #[test]
    fn prepared_code_can_use_the_bridge_at_top_level_and_on_later_messages() -> Result<()> {
        let code = compile(
            r#"
            __inkPost("opened");
            globalThis.__inkReceive = text => Promise.resolve(text).then(value => __inkPost("reply: " + value));
        "#,
            "app.js",
        )?;
        let bundle = AppBundle::prepare(Script::Bytecode(code))?;
        let (app, events) = AppRuntime::start_bundle(bundle, || {}, None, None, None, None)?;
        let next = || events.recv_timeout(Duration::from_secs(5));
        assert!(matches!(next()?, Event::Message(text) if text == "opened"));
        assert!(matches!(next()?, Event::Ready));
        app.send("ping".into())?;
        assert!(matches!(next()?, Event::Message(text) if text == "reply: ping"));
        Ok(())
    }

    #[test]
    fn decoding_failures_reach_the_host_as_startup_errors() -> Result<()> {
        let bundle = AppBundle::prepare(Script::Bytecode(b"invalid".to_vec()))?;
        let (_app, events) = AppRuntime::start_bundle(bundle, || {}, None, None, None, None)?;
        assert!(
            matches!(events.recv_timeout(Duration::from_secs(5))?, Event::Error(text)
            if text.contains("app.js") && text.contains("not Ink bytecode"))
        );
        Ok(())
    }
}
