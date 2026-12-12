use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use ink_compiler::Project;
use ink_core::{Engine, ReactTree};
use ink_runtime::{AppRuntime, Event, Script};
use serde_json::json;

#[derive(clap::Args)]
pub struct Options {
    /// Fresh runtimes to measure after three warmups
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=1000))]
    samples: u32,
    /// Fail if the release entry script exceeds this many bytes
    #[arg(long)]
    max_bytes: Option<usize>,
    /// Fail if host startup at the 95th percentile exceeds this many milliseconds
    #[arg(long)]
    max_p95_ms: Option<f64>,
    /// Fail if the entry screen needs JavaScript
    #[arg(long)]
    require_native: bool,
    /// Print a machine-readable report with individual timings
    #[arg(long)]
    json: bool,
}

struct Bundle {
    assets: PathBuf,
    app: Arc<[u8]>,
    web: Option<Arc<[u8]>>,
    icons: Vec<u8>,
}

impl Bundle {
    fn build(project: &Project) -> Result<Self> {
        ink_compiler::compile(project)?;
        let assets = project.android_assets_path();
        let source = fs::read_to_string(assets.join("app.js"))?;
        let app = ink_runtime::compile(&source, "app.js")?.into();
        let web = assets.join("ink-assets/ink-web.js");
        let web = if web.try_exists()? {
            Some(ink_runtime::compile(&fs::read_to_string(web)?, "ink-web.js")?.into())
        } else {
            None
        };
        let icons = fs::read(assets.join("ink-icons-v1.bin"))?;
        Ok(Self { assets, app, web, icons })
    }

    fn launch(&self) -> Result<Sample> {
        let assets = self.assets.clone();
        let web = self.web.clone();
        let app = Script::SharedBytecode(self.app.clone());
        let start = Instant::now();
        let (_runtime, events) = AppRuntime::spawn_bundle(
            app,
            || {},
            web.map(|bytes| Box::new(move || Ok(Script::SharedBytecode(bytes.clone()))) as ink_runtime::WebLoader),
            None, None,
            Some(Arc::new(move |name| ink_runtime::CollectionAsset::open(&assets.join(name)))),
        )?;
        let mut engine = Engine::new();
        engine.set_viewport(1080, 1240);
        let mut tree = ReactTree::with_icons(&self.icons)?;
        let mut ready = false;
        let mut commits = 0;
        let mut operations = 0;
        while !ready || commits == 0 {
            let timeout = Duration::from_secs(5).checked_sub(start.elapsed())
                .context("startup exceeded five seconds")?;
            match events.recv_timeout(timeout).context("no initial screen within five seconds without platform replies")? {
                Event::Commit(commit) => {
                    operations += commit.0.len();
                    tree.apply(commit, &mut engine)?;
                    commits += 1;
                }
                Event::Ready => ready = true,
                Event::Error(message) => bail!("application startup failed: {message}"),
                Event::Stopped => bail!("application stopped before its first screen"),
                Event::Message(message) => {
                    let payload: serde_json::Value = serde_json::from_str(&message)?;
                    if payload["type"] == "error" {
                        bail!("application startup failed: {}", payload["message"]);
                    }
                }
            }
        }
        Ok(Sample { ns: start.elapsed().as_nanos() as u64, operations, labels: engine.scene().text.len() })
    }
}

struct Sample {
    ns: u64,
    operations: usize,
    labels: usize,
}

pub fn run(project: &Project, options: Options) -> Result<()> {
    if let Some(limit) = options.max_p95_ms {
        ensure!(limit.is_finite() && limit >= 0.0, "--max-p95-ms must be finite and nonnegative");
    }
    let bundle = Bundle::build(project)?;
    let native = Script::SharedBytecode(bundle.app.clone()).is_native_screen();
    let mode = if native { "native" } else { "quickjs" };
    for _ in 0..3 { bundle.launch()?; }
    let samples = (0..options.samples).map(|_| bundle.launch()).collect::<Result<Vec<_>>>()?;
    let mut times: Vec<_> = samples.iter().map(|s| s.ns).collect();
    times.sort_unstable();
    let median = (times[(times.len() - 1) / 2] + times[times.len() / 2]) as f64 / 2e6;
    let p95 = times[(times.len() * 95).div_ceil(100) - 1] as f64 / 1e6;
    let bytes = bundle.app.len();
    let operations = samples.iter().map(|s| s.operations).max().unwrap();
    let labels = samples.iter().map(|s| s.labels).max().unwrap();
    let mut failures = Vec::new();
    if let Some(limit) = options.max_bytes && bytes > limit {
        failures.push(format!("entry script exceeds {limit} bytes"));
    }
    if let Some(limit) = options.max_p95_ms && p95 > limit {
        failures.push(format!("startup p95 exceeds {limit} ms"));
    }
    if options.require_native && !native {
        failures.push("this screen requires QuickJS".to_owned());
    }
    if options.json {
        println!("{}", json!({
            "version": 1, "runtime": mode, "entry_bytes": bytes, "icon_bytes": bundle.icons.len(),
            "lazy_web_bytes": bundle.web.as_ref().map_or(0, |bytes| bytes.len()),
            "max_operations": operations, "max_text_runs": labels,
            "host_startup": { "median_ms": median, "p95_ms": p95,
                "samples_ns": samples.iter().map(|s| s.ns).collect::<Vec<_>>() },
            "failures": failures,
        }));
    } else {
        println!("{} · {mode} · {bytes} entry bytes", project.name());
        println!("Host startup · {median:.3} ms median · {p95:.3} ms p95 · {} launches", samples.len());
        println!("Initial scene · up to {operations} operations and {labels} text runs");
        println!("Measures runtime startup and initial layout with cached assets. Excludes platform replies, drawing and display.");
    }
    ensure!(failures.is_empty(), "{}", failures.join(", "));
    Ok(())
}
