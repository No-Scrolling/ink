//! Collections and calculations use separate bounded queues so a busy
//! calculation cannot hold up a search.
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        mpsc::{self, SyncSender},
    },
    thread,
};

use crate::{AppRuntime, Event, NativeCall, NativeHost, NativeSession, Responder, Script};

mod collection;

/// Opens a validated, bundle-relative path on the collection worker.
pub type AssetLoader = Arc<dyn Fn(&str) -> Result<CollectionAsset> + Send + Sync>;

pub enum CollectionAsset {
    Stream(Box<dyn std::io::Read>),
    Mapped(memmap2::Mmap),
}

impl CollectionAsset {
    /// Open a content-addressed file in an immutable bundle generation.
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let file = std::fs::File::open(path)?;
        if path.extension().is_some_and(|ext| ext == "inkcol") {
            let size = file.metadata()?.len() as usize;
            // Bundle assets change names when their content changes.
            unsafe { Self::map(&file, 0, size) }
        } else {
            Ok(Self::Stream(Box::new(file)))
        }
    }

    /// # Safety
    /// The file region must not change while any collection view is alive.
    pub unsafe fn map(file: &std::fs::File, offset: u64, size: usize) -> Result<Self> {
        anyhow::ensure!((28..=540 * 1024 * 1024).contains(&size), "Invalid catalogue size");
        let map = unsafe { memmap2::MmapOptions::new().offset(offset).len(size).map(file)? };
        Ok(Self::Mapped(map))
    }
}

pub type WorkerLoader = Arc<dyn Fn() -> Result<Script> + Send + Sync>;

pub(super) struct Host {
    pub native: Option<Arc<dyn NativeHost>>,
    pub loader: Option<WorkerLoader>,
    pub assets: Option<AssetLoader>,
}

impl NativeHost for Host {
    fn connect(&self, responder: Responder) -> Box<dyn NativeSession> {
        Box::new(Session {
            native: self.native.as_ref().map(|h| h.connect(responder.clone())),
            responder,
            loader: self.loader.clone(),
            assets: self.assets.clone(),
            collections: None,
            collection_directory: self.native.as_deref().and_then(NativeHost::collection_directory),
            compute: None,
            compute_wake: None,
        })
    }
}

struct Session {
    native: Option<Box<dyn NativeSession>>,
    responder: Responder,
    loader: Option<WorkerLoader>,
    assets: Option<AssetLoader>,
    collections: Option<SyncSender<NativeCall>>,
    collection_directory: Option<std::path::PathBuf>,
    compute: Option<SyncSender<NativeCall>>,
    compute_wake: Option<SyncSender<()>>,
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
                    responder.resolve_owned(id, result);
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
    fn call(&mut self, mut call: NativeCall) -> bool {
        let id = call.id;
        let queue = match call.module.as_str() {
            "ink.collection" if cfg!(any(feature = "collections", not(target_os = "android"))) => {
                if self.collections.is_none() {
                    let mut store = collection::Store::new(self.collection_directory.clone());
                    let assets = self.assets.clone();
                    self.collections = start(
                        "ink-collections",
                        self.responder.clone(),
                        move |job, responder| store.run(job, responder, assets.as_ref()),
                    )
                    .ok();
                }
                if call.operation == "open" && call.payload.get("database").is_some()
                    && let Some(queue) = self.collections.clone()
                {
                    let query = NativeCall {
                        id,
                        module: "sqlite".into(),
                        operation: "query".into(),
                        payload: call.payload["database"].take(),
                        timeout: call.timeout,
                    };
                    let responder = self.responder.clone();
                    let deliver = Box::new(move |rows: String| {
                        call.payload["databaseRows"] = Value::String(rows);
                        if queue.try_send(call).is_err() {
                            responder.reject(id, "busy", "Collection queue full", true);
                        }
                    });
                    if !self.native.as_mut().is_some_and(|native| native.query_collection(query, deliver)) {
                        self.responder.reject(id, "unavailable", "Database adapter unavailable", false);
                    }
                    return true;
                }
                &self.collections
            }
            "ink.compute" => {
                if self.compute.is_none() {
                    let Some(loader) = self.loader.clone() else {
                        self.responder.reject(
                            id,
                            "unavailable",
                            "No foreground worker bundle",
                            false,
                        );
                        return true;
                    };
                    // Results and cancellation share a single pending wake.
                    let (wake, ready) = mpsc::sync_channel(1);
                    self.compute_wake = Some(wake.clone());
                    self.compute = start(
                        "ink-compute",
                        self.responder.clone(),
                        move |job, responder| compute(&loader, job, responder, wake.clone(), &ready),
                    )
                    .ok();
                }
                &self.compute
            }
            _ => return self.native.as_mut().is_some_and(|native| native.call(call)),
        };
        if !queue.as_ref().is_some_and(|tx| tx.try_send(call).is_ok()) {
            self.responder
                .reject(id, "busy", "Foreground worker unavailable or full", true);
        }
        true
    }

    fn cancel(&mut self, id: u64) -> bool {
        // Requests removes the deadline before invoking cancel. Both workers
        // observe that change, including while a compute callback is running.
        if let Some(wake) = &self.compute_wake {
            let _ = wake.try_send(());
        }
        self.native.as_mut().is_some_and(|host| host.cancel(id))
    }
}

// Dropping the task runtime interrupts synchronous JavaScript on cancellation.
fn compute(
    loader: &WorkerLoader,
    job: NativeCall,
    responder: &Responder,
    wake: SyncSender<()>,
    ready: &mpsc::Receiver<()>,
) -> Result<String> {
    let (runtime, events) = AppRuntime::spawn_script(
        loader()?,
        move || { let _ = wake.try_send(()); },
        None::<fn() -> Result<Script>>,
        None,
    )?;
    runtime.send(
        json!({"type":"run-compute", "task":job.operation, "input":job.payload}).to_string(),
    )?;
    while responder.is_pending(job.id) {
        match events.try_recv() {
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
            Ok(Event::Ready) => {}
            Err(mpsc::TryRecvError::Empty) => {
                // Requests::expire and cancellation wake us even when JS is CPU-bound.
                ready.recv_timeout(job.timeout)?;
            }
            Ok(Event::Error(error)) => bail!("{error}"),
            Ok(Event::Commit(_)) => bail!("Foreground computations cannot render screens"),
            _ => bail!("Foreground computation stopped"),
        }
    }
    bail!("Cancelled")
}
