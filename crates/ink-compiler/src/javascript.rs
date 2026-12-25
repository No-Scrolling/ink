use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{Capability, Project, write_if_changed};

pub(super) struct Bundle {
    pub source: Vec<u8>,
    pub worker: Option<Vec<u8>>,
    pub overlay: Option<Vec<u8>>,
    pub icons: Vec<u8>,
    pub capabilities: crate::Capabilities,
    pub assets: Vec<Asset>,
    pub manifest: Vec<u8>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Asset {
    pub name: String,
    pub path: std::path::PathBuf,
}

#[derive(Deserialize)]
struct IconUse {
    name: String,
    filled: bool,
    svg: Option<std::path::PathBuf>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    dev_runtime_hash: Option<String>,
    refresh_compatibility_hash: Option<String>,
    inputs: Vec<std::path::PathBuf>,
    assets: Vec<Asset>,
    capabilities: Vec<Capability>,
    /// What native calls need, if any of the bundles offers it.
    asked: Vec<Capability>,
    offered: Vec<Capability>,
    elements: Vec<String>,
    drawn_formats: Vec<String>,
    scanned_formats: Vec<String>,
    icons: Vec<IconUse>,
    warnings: Vec<String>,
}

/// The build the bundles are for, as `bundle-javascript.js` names it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Profile {
    Development,
    Release,
    /// A release which compiles its bundles to machine code.
    Native,
}

impl Profile {
    fn name(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Release => "release",
            Self::Native => "native",
        }
    }
}

/// What is wrong with an app, a message for each problem which starts with its file and line if they are known.
#[derive(Debug)]
pub struct Problems(pub Vec<String>);

impl std::fmt::Display for Problems {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0.join("\n"))
    }
}

impl std::error::Error for Problems {}

/// Work on the bundles once they are written, which can go on while the types are checked.
pub(super) type Finish<'a> = &'a (dyn Fn() -> Result<()> + Sync);

pub(super) fn bundle_profile(project: &Project, profile: Profile, finish: Finish) -> Result<Bundle> {
    bundle_entry(project, profile, None, true, finish)
}

pub(super) fn bundle_entry(project: &Project, profile: Profile, entry_source: Option<&str>, routes: bool, finish: Finish) -> Result<Bundle> {
    let development = profile == Profile::Development;
    let entry = project.work_path().join("entry.tsx");
    let source = format!(
        "import {{ createElement }} from 'react';\nimport {{ render }} from 'ink/renderer';\nimport App from {};\nrender(createElement(App));\n",
        serde_json::to_string(&project.work_path().join("routes.tsx"))?,
    );
    write_if_changed(&entry, entry_source.unwrap_or(&source).as_bytes())?;
    let builder = project.work_path().join("build.js");
    write_if_changed(&builder, include_bytes!("bundle-javascript.js"))?;
    write_if_changed(&project.work_path().join("data-views.js"), include_bytes!("data-views.js"))?;
    write_if_changed(&project.work_path().join("native-lists.js"), include_bytes!("native-lists.js"))?;
    write_if_changed(&project.work_path().join("code-formats.js"), include_bytes!("code-formats.js"))?;
    write_if_changed(&project.work_path().join("shipped.js"), include_bytes!("shipped.js"))?;
    write_if_changed(&project.work_path().join("missing.js"), include_bytes!("missing.js"))?;
    write_if_changed(&project.work_path().join("sources.js"), include_bytes!("sources.js"))?;
    write_if_changed(&project.work_path().join("native-calls.js"), include_bytes!("native-calls.js"))?;
    write_if_changed(&project.work_path().join("elements.json"), include_bytes!("elements.json"))?;
    write_if_changed(&project.work_path().join("web-usage.js"), include_bytes!("web-usage.js"))?;
    let router = project.work_path().join("file-routes.js");
    write_if_changed(&router, include_bytes!("file-routes.js"))?;
    if routes {
        run("Routes", Command::new("bun").current_dir(project.root()).arg("--no-env-file").arg(&router).arg(project.root()).arg(project.work_path().join("routes.tsx")))?;
    }

    let app = serde_json::json!({ "name": project.config.name, "package": project.config.package, "version": project.config.version }).to_string();
    let output = |name: &str| project.work_path().join("bundle").join(name);
    let build = |step: &str, entry: &OsStr, output: &Path, profile: &str| {
        run(step, Command::new("bun")
            .current_dir(project.root())
            .env("INK_APP", &app)
            .arg("--no-env-file")
            .arg(&builder)
            .arg(project.root())
            .arg(entry)
            .arg(output)
            .arg(profile)
            .args((project.work_directory == ".ink/web-export").then_some("web-export")))
    };
    let mut entries = vec![("app", entry)];
    for (name, source, start) in [
        ("worker", &project.config.worker_entry, "import { startWorker } from '@ink/background/worker';\nstartWorker();\n"),
        ("overlay", &project.config.overlay_entry, "import { startOverlays } from '@ink/overlays/runtime';\nstartOverlays();\n"),
    ] {
        if let Some(source) = source {
            let entry = project.work_path().join(format!("{name}-entry.ts"));
            write_if_changed(&entry, format!("import {};\n{start}", serde_json::to_string(source)?).as_bytes())?;
            entries.push((name, entry));
        } else {
            crate::remove_obsolete_output(&output(&format!("{name}.js")))?;
        }
    }
    let bundle = |(name, entry): &(&str, PathBuf)| {
        let profile = if *name == "overlay" && profile != Profile::Native { Profile::Release } else { profile };
        build(name, entry.as_os_str(), &output(&format!("{name}.js")), profile.name())
    };
    let linked = output("program");
    if profile == Profile::Native {
        match fs::remove_dir_all(&linked) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    let several = profile == Profile::Native && entries.len() > 1;
    let paths = serde_json::Value::Object(
        entries.iter().map(|(name, path)| ((*name).into(), path.to_string_lossy().into())).collect(),
    )
    .to_string();
    let compiler = project
        .root()
        .ancestors()
        .map(|root| root.join("node_modules/typescript/bin/tsc"))
        .find(|path| path.is_file())
        .context("TypeScript is not installed; install the application's dependencies first")?;

    // Each step only reads what is written above, apart from a worker of a release that is not compiled, which
    // shares the web APIs of the app. Problems come out in the order of the steps, however long each one takes.
    std::thread::scope(|scope| {
        let types = scope.spawn(|| check_types(project, &compiler));
        let mut bundles = Vec::new();
        for entry in &entries[1..] {
            if profile != Profile::Release {
                bundles.push(scope.spawn(|| bundle(entry)));
            }
        }
        if several {
            bundles.push(scope.spawn(|| build("program", OsStr::new(&paths), &linked, "program")));
        }
        let mut results = vec![bundle(&entries[0])];
        if profile == Profile::Release {
            results.extend(entries[1..].iter().map(bundle));
        }
        results.extend(bundles.into_iter().map(|step| step.join().expect("a step of the build panicked")));
        if results.iter().all(Result::is_ok) {
            // Entries which load modules on demand cannot share a program, and then their bundles are compiled.
            if several && !linked.join("program.json").is_file() {
                results.push(build("program", OsStr::new(&paths), &linked, "bundles"));
            }
            if results.iter().all(Result::is_ok) {
                results.push(finish());
            }
        }
        let bundled = results.len();
        results.push(types.join().expect("a step of the build panicked"));
        report(results, bundled)
    })?;

    let source = fs::read(output("app.js"))?;
    let read = |name: &str| -> Result<Metadata> {
        Ok(serde_json::from_slice(&fs::read(output(&format!("{name}.js.metadata.json")))?)?)
    };
    let mut uses = read("app")?;
    for (name, _) in &entries[1..] {
        let other = read(name)?;
        uses.inputs.extend(other.inputs);
        uses.assets.extend(other.assets);
        uses.capabilities.extend(other.capabilities);
        uses.asked.extend(other.asked);
        uses.offered.extend(other.offered);
        uses.elements.extend(other.elements);
        uses.drawn_formats.extend(other.drawn_formats);
        uses.scanned_formats.extend(other.scanned_formats);
        uses.icons.extend(other.icons);
        uses.warnings.extend(other.warnings);
    }
    if several {
        uses.capabilities.extend(serde_json::from_slice::<Vec<Capability>>(&fs::read(linked.join("capabilities.json"))?)?);
    }
    let bytes = |name: &str| entries.iter().any(|(entry, _)| *entry == name).then(|| fs::read(output(&format!("{name}.js")))).transpose();
    let (worker, overlay) = (bytes("worker")?, bytes("overlay")?);
    let mut capabilities = crate::Capabilities::default();
    for capability in &project.config.capabilities {
        capabilities.insert(*capability);
    }
    for capability in &uses.capabilities {
        capabilities.insert(*capability);
    }
    let mut offered = capabilities.clone();
    for capability in &uses.offered {
        offered.insert(*capability);
    }
    offered.resolve_dependencies()?;
    for capability in offered.iter().filter(|capability| uses.asked.contains(capability)) {
        capabilities.insert(capability);
    }
    if worker.is_some() {
        capabilities.insert(Capability::Background);
    }
    if overlay.is_some() {
        capabilities.insert(Capability::Overlays);
    } else if capabilities.iter().any(|capability| matches!(capability,
        Capability::Overlays | Capability::OverlaysApplication | Capability::OverlaysAccessibilityService)) {
        anyhow::bail!("Overlay support requires an [overlays] entry in ink.toml");
    }
    // Asked before the dependencies are added, so that each has the feature it is for as its reason.
    let permissions = capabilities.permissions()?;
    capabilities.resolve_dependencies()?;
    capabilities.leave_out(&uses.elements)?;
    // Code which declares a capability itself can ask for any format.
    let undeclared = |capability| !project.config.capabilities.contains(&capability);
    capabilities.formats(
        undeclared(Capability::BarcodeGenerate).then_some(uses.drawn_formats),
        undeclared(Capability::CodeScanner).then_some(uses.scanned_formats),
    );
    if capabilities.iter().any(|capability| capability == Capability::LightSdkToolManager) && project.config.tool_manager.is_none() {
        anyhow::bail!("Tool Manager support requires a [tool_manager] manifest in ink.toml");
    }
    let mut icons = BTreeMap::from([
        (("arrow_back_ios".to_owned(), false), None),
        (("close".to_owned(), false), None),
    ]);
    icons.extend(uses.icons.into_iter().map(|icon| ((icon.name, icon.filled), icon.svg)));
    let icons = icons
        .into_iter()
        .map(|((name, filled), svg)| {
            let shape = match svg {
                Some(path) => crate::icons::svg(&path),
                None => crate::icons::material(&name, filled),
            }?;
            Ok(ink_core::ReactIcon { name, filled, shape })
        })
        .collect::<Result<Vec<_>>>()?;
    uses.inputs.push(project.config_path().to_path_buf());
    for name in ["tsconfig.json", "package.json", "bun.lock", "bun.lockb"] {
        let path = project.root().join(name);
        if path.is_file() {
            uses.inputs.push(path);
        }
    }
    uses.inputs.sort();
    uses.inputs.dedup();
    uses.warnings.sort();
    uses.warnings.dedup();
    uses.assets.sort_by(|a, b| a.name.cmp(&b.name));
    uses.assets.dedup_by(|a, b| a.name == b.name);
    let manifest = serde_json::to_vec_pretty(&serde_json::json!({
        "version": 1, "frameworkVersion": env!("CARGO_PKG_VERSION"), "protocolVersion": 1,
        "inputs": uses.inputs, "assets": uses.assets, "javascriptBytes": source.len(),
        "icons": icons.iter().map(|icon| serde_json::json!({"name": icon.name, "filled": icon.filled})).collect::<Vec<_>>(),
        "capabilities": capabilities.iter().collect::<Vec<_>>(), "permissions": permissions, "worker": worker.is_some(),
        "devRuntimeHash": uses.dev_runtime_hash,
        "refreshCompatibilityHash": uses.refresh_compatibility_hash,
        "profile": if development { "development" } else { "release" },
        "warnings": uses.warnings,
    }))?;
    write_if_changed(
        &project.work_path().join("bundle/ink-bundle-v1.json"),
        &manifest,
    )?;
    Ok(Bundle {
        source,
        manifest,
        worker,
        overlay,
        icons: ink_core::ReactIcon::encode(&icons)?,
        capabilities,
        assets: uses.assets,
    })
}

fn check_types(project: &Project, compiler: &Path) -> Result<()> {
    let started = Instant::now();
    let output = Command::new("bun")
        .current_dir(project.root())
        .arg(compiler)
        // TypeScript keeps what it found, and only checks again what a change can affect.
        .args(["--noEmit", "--pretty", "false", "--project", "tsconfig.json", "--incremental", "--tsBuildInfoFile"])
        .arg(project.work_path().join("types.tsbuildinfo"))
        .output()
        .context("could not run Bun; install Bun and the application's dependencies")?;
    show_time("types", started);
    if output.status.success() {
        return Ok(());
    }
    let problems = type_problems(&String::from_utf8_lossy(&output.stdout));
    if problems.is_empty() {
        bail!("Type checking failed:\n{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    }
    Err(Problems(problems).into())
}

/// The messages of TypeScript, which start with `file(line,column): error TS0000: `, and go on in lines that start with a space.
fn type_problems(output: &str) -> Vec<String> {
    let mut problems: Vec<String> = Vec::new();
    for line in output.lines().filter(|line| !line.is_empty()) {
        if let Some(problem) = problems.last_mut().filter(|_| line.starts_with(' ')) {
            problem.push('\n');
            problem.push_str(line);
            continue;
        }
        let Some((place, rest)) = line.split_once("error TS") else { continue };
        let (code, message) = rest.split_once(": ").unwrap_or(("", rest));
        let place = match place.trim_end_matches(": ").rsplit_once('(') {
            Some((file, position)) => format!("{file}:{}: ", position.split(',').next().unwrap_or_default()),
            None => String::new(),
        };
        // TypeScript would have people add the types of Node.js or of a browser, and then the app stops as it runs.
        let absent = ["2580", "2584", "2591"].contains(&code)
            .then(|| message.strip_prefix("Cannot find name '")?.split_once('\'')).flatten();
        problems.push(match absent {
            Some(("require", _)) => format!("{place}Use `import` instead of `require`"),
            Some((name, _)) => format!("{place}Ink has no {name}"),
            None => format!("{place}{message} (TS{code})"),
        });
    }
    problems
}

/// All that went wrong. The steps before `bundled` made the bundles, and what they say of a line that names something
/// which is not there says more than TypeScript does.
fn report(results: Vec<Result<()>>, bundled: usize) -> Result<()> {
    let mut problems: Vec<String> = Vec::new();
    for (step, result) in results.into_iter().enumerate() {
        let Err(error) = result else { continue };
        let messages = match error.downcast::<Problems>() {
            Ok(Problems(messages)) => messages,
            Err(error) => vec![format!("{error:#}")],
        };
        for message in messages {
            let said = |place: &str| problems.iter().any(|other| other.strip_prefix(place).is_some_and(|rest| rest.starts_with("Cannot find") || rest.starts_with("Ink has no")));
            let again = step >= bundled
                && ["Cannot find", "Ink has no"].iter().any(|start| message.find(&format!(": {start}")).is_some_and(|at| said(&message[..at + 2])));
            if !again && !problems.contains(&message) {
                problems.push(message);
            }
        }
    }
    if problems.is_empty() { Ok(()) } else { Err(Problems(problems).into()) }
}

/// Says how long a step took, for whoever sets `INK_TIME`.
pub fn show_time(step: &str, started: Instant) {
    if std::env::var_os("INK_TIME").is_some() {
        eprintln!("{step}: {} ms", started.elapsed().as_millis());
    }
}

/// The status with which `bundle-javascript.js` ends when all its messages are about the app.
const PROBLEMS: i32 = 3;

fn run(step: &str, command: &mut Command) -> Result<()> {
    let started = Instant::now();
    let output = command
        .output()
        .context("could not run Bun; install Bun and the application's dependencies")?;
    show_time(step, started);
    let messages = String::from_utf8_lossy(&output.stderr);
    if output.status.code() == Some(PROBLEMS) {
        return Err(Problems(format!("\n{}", messages.trim_end()).split("\nerror: ").skip(1).map(str::to_owned).collect()).into());
    }
    if !output.status.success() {
        bail!("JavaScript build failed:\n{}{messages}", String::from_utf8_lossy(&output.stdout));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::type_problems;

    #[test]
    fn messages_of_typescript_say_what_ink_lacks_instead_of_which_types_to_install() {
        let output = "app/index.tsx(7,9): error TS2580: Cannot find name 'Buffer'. Do you need to install type definitions for node? Try `npm i --save-dev @types/node`.\n\
app/(tabs)/index.tsx(12,3): error TS2322: Type 'string' is not assignable to type 'number'.\n  The expected type comes from property 'width'\n\
error TS5083: Cannot read file 'base.json'.\n";
        assert_eq!(type_problems(output), [
            "app/index.tsx:7: Ink has no Buffer",
            "app/(tabs)/index.tsx:12: Type 'string' is not assignable to type 'number'. (TS2322)\n  The expected type comes from property 'width'",
            "Cannot read file 'base.json'. (TS5083)",
        ]);
    }
}
