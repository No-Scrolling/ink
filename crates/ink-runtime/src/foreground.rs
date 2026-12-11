//! Per-runtime, lazy foreground jobs. Keep CPU work out of both the JS event
//! loop and Android's UI thread. Each lane has bounded, FIFO admission.
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        mpsc::{self, SyncSender},
    },
    thread,
    time::Duration,
};

use crate::{AppRuntime, Event, NativeCall, NativeHost, NativeSession, Responder, Script};

mod collection;

pub type WorkerLoader = Arc<dyn Fn() -> Result<Script> + Send + Sync>;

pub(super) struct Host {
    pub native: Option<Arc<dyn NativeHost>>,
    pub loader: Option<WorkerLoader>,
}

impl NativeHost for Host {
    fn connect(&self, responder: Responder) -> Box<dyn NativeSession> {
        Box::new(Session {
            native: self.native.as_ref().map(|h| h.connect(responder.clone())),
            responder,
            loader: self.loader.clone(),
            collections: None,
            compute: None,
        })
    }
}

struct Session {
    native: Option<Box<dyn NativeSession>>,
    responder: Responder,
    loader: Option<WorkerLoader>,
    collections: Option<SyncSender<NativeCall>>,
    compute: Option<SyncSender<NativeCall>>,
}

fn start(
    name: &str,
    responder: Responder,
    mut execute: impl FnMut(NativeCall, &Responder) -> Result<String> + Send + 'static,
) -> std::io::Result<SyncSender<NativeCall>> {
    let (tx, rx) = mpsc::sync_channel::<NativeCall>(4);
    thread::Builder::new().name(name.into()).spawn(move || {
        for job in rx {
            let id = job.id;
            if !responder.is_pending(id) {
                continue;
            }
            match execute(job, &responder) {
                Ok(result) => {
                    responder.resolve(id, &result);
                }
                Err(error) => {
                    responder.reject(id, "invalid", &error.to_string(), false);
                }
            }
        }
    })?;
    Ok(tx)
}

impl NativeSession for Session {
    fn call(&mut self, call: NativeCall) -> bool {
        let id = call.id;
        let lane = match call.module.as_str() {
            "ink.collection" => {
                if self.collections.is_none() {
                    let mut store = collection::Store::default();
                    self.collections = start(
                        "ink-collections",
                        self.responder.clone(),
                        move |job, responder| store.run(job, responder),
                    )
                    .ok();
                }
                &self.collections
            }
            "ink.compute" => {
                let Some(loader) = self.loader.clone() else {
                    self.responder
                        .reject(id, "unavailable", "No foreground worker bundle", false);
                    return true;
                };
                if self.compute.is_none() {
                    self.compute = start(
                        "ink-compute",
                        self.responder.clone(),
                        move |job, responder| compute(&loader, job, responder),
                    )
                    .ok();
                }
                &self.compute
            }
            _ => return self.native.as_mut().is_some_and(|native| native.call(call)),
        };
        if !lane
            .as_ref()
            .is_some_and(|lane| lane.try_send(call).is_ok())
        {
            self.responder
                .reject(id, "busy", "Foreground worker unavailable or full", true);
        }
        true
    }

    fn cancel(&mut self, id: u64) -> bool {
        // Requests removes the deadline before invoking cancel. Both workers
        // observe that change, including while a compute callback is running.
        self.native.as_mut().is_some_and(|host| host.cancel(id))
    }
}

// Load only trusted, packaged code. A fresh context isolates each task's
// globals and permits interrupting synchronous JS on cancellation or shutdown.
fn compute(loader: &WorkerLoader, job: NativeCall, responder: &Responder) -> Result<String> {
    let (runtime, events) =
        AppRuntime::spawn_script(loader()?, || {}, None::<fn() -> Result<Script>>, None)?;
    runtime.send(
        json!({"type":"run-compute", "task":job.operation, "input":job.payload}).to_string(),
    )?;
    while responder.is_pending(job.id) {
        match events.recv_timeout(Duration::from_millis(10)) {
            Ok(Event::Message(source)) => {
                let message: Value = serde_json::from_str(&source)?;
                match message["type"].as_str() {
                    Some("worker-ready" | "log") => {}
                    Some("compute-result") if message.get("value").is_some() => {
                        return Ok(message["value"].to_string());
                    }
                    Some("compute-error") => bail!(
                        "{}",
                        message["message"].as_str().unwrap_or("Compute task failed")
                    ),
                    _ => bail!("Foreground computations cannot use native adapters"),
                }
            }
            Ok(Event::Ready) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Ok(Event::Error(error)) => bail!("{error}"),
            Ok(Event::Commit(_)) => bail!("Foreground computations cannot render screens"),
            _ => bail!("Foreground computation stopped"),
        }
    }
    bail!("Cancelled")
}
