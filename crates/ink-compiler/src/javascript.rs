use std::{collections::BTreeMap, fs, process::Command};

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

pub(super) fn bundle_profile(project: &Project, profile: Profile) -> Result<Bundle> {
    bundle_entry(project, profile, None, true)
}

pub(super) fn bundle_entry(project: &Project, profile: Profile, entry_source: Option<&str>, routes: bool) -> Result<Bundle> {
    let development = profile == Profile::Development;
    let entry = project.work_path().join("entry.tsx");
    let output = project.work_path().join("bundle/app.js");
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
    write_if_changed(&project.work_path().join("native-calls.js"), include_bytes!("native-calls.js"))?;
    write_if_changed(&project.work_path().join("elements.json"), include_bytes!("elements.json"))?;
    write_if_changed(&project.work_path().join("web-usage.js"), include_bytes!("web-usage.js"))?;
    write_if_changed(&project.work_path().join("file-routes.js"), include_bytes!("file-routes.js"))?;
    let app = serde_json::json!({ "name": project.config.name, "package": project.config.package, "version": project.config.version }).to_string();
    run(Command::new("bun")
        .current_dir(project.root())
        .env("INK_APP", &app)
        .arg("--no-env-file")
        .arg(&builder)
        .arg(project.root())
        .arg(&entry)
        .arg(&output)
        .arg(profile.name())
        .arg(if routes { "routes" } else { "component" })
        .args((project.work_directory == ".ink/web-export").then_some("web-export")))?;
    let source =
        fs::read(&output).with_context(|| format!("could not read {}", output.display()))?;
    let mut uses: Metadata =
        serde_json::from_slice(&fs::read(output.with_extension("js.metadata.json"))?)?;
    let worker = if let Some(worker_source) = &project.config.worker_entry {
        let entry = project.work_path().join("worker-entry.ts");
        let output = project.work_path().join("bundle/worker.js");
        let source = format!(
            "import {};\nimport {{ startWorker }} from '@ink/background/worker';\nstartWorker();\n",
            serde_json::to_string(worker_source)?,
        );
        write_if_changed(&entry, source.as_bytes())?;
        run(Command::new("bun")
            .current_dir(project.root())
            .env("INK_APP", &app)
            .arg(&builder)
            .arg(project.root())
            .arg(&entry)
            .arg(&output)
            .arg(profile.name()))?;
        let worker: Metadata =
            serde_json::from_slice(&fs::read(output.with_extension("js.metadata.json"))?)?;
        uses.inputs.extend(worker.inputs);
        uses.assets.extend(worker.assets);
        uses.capabilities.extend(worker.capabilities);
        uses.asked.extend(worker.asked);
        uses.offered.extend(worker.offered);
        uses.elements.extend(worker.elements);
        uses.drawn_formats.extend(worker.drawn_formats);
        uses.scanned_formats.extend(worker.scanned_formats);
        uses.icons.extend(worker.icons);
        uses.warnings.extend(worker.warnings);
        Some(fs::read(output)?)
    } else {
        None
    };
    let overlay = if let Some(overlay_source) = &project.config.overlay_entry {
        let entry = project.work_path().join("overlay-entry.ts");
        let output = project.work_path().join("bundle/overlay.js");
        let source = format!(
            "import {};\nimport {{ startOverlays }} from '@ink/overlays/runtime';\nstartOverlays();\n",
            serde_json::to_string(overlay_source)?,
        );
        write_if_changed(&entry, source.as_bytes())?;
        run(Command::new("bun")
            .current_dir(project.root())
            .env("INK_APP", &app)
            .arg(&builder)
            .arg(project.root())
            .arg(&entry)
            .arg(&output)
            .arg(if profile == Profile::Native { "native" } else { "release" }))?;
        let overlay: Metadata =
            serde_json::from_slice(&fs::read(output.with_extension("js.metadata.json"))?)?;
        uses.inputs.extend(overlay.inputs);
        uses.assets.extend(overlay.assets);
        uses.capabilities.extend(overlay.capabilities);
        uses.asked.extend(overlay.asked);
        uses.offered.extend(overlay.offered);
        uses.elements.extend(overlay.elements);
        uses.drawn_formats.extend(overlay.drawn_formats);
        uses.scanned_formats.extend(overlay.scanned_formats);
        uses.icons.extend(overlay.icons);
        uses.warnings.extend(overlay.warnings);
        Some(fs::read(output)?)
    } else {
        None
    };
    if profile == Profile::Native {
        let linked = project.work_path().join("bundle/program");
        match fs::remove_dir_all(&linked) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        if worker.is_some() || overlay.is_some() {
            let entries: serde_json::Map<_, _> = [
                ("app", Some("entry.tsx")),
                ("worker", worker.as_ref().map(|_| "worker-entry.ts")),
                ("overlay", overlay.as_ref().map(|_| "overlay-entry.ts")),
            ]
            .into_iter()
            .filter_map(|(name, file)| {
                Some((name.into(), project.work_path().join(file?).to_str()?.into()))
            })
            .collect();
            run(Command::new("bun")
                .current_dir(project.root())
                .env("INK_APP", &app)
                .arg("--no-env-file")
                .arg(&builder)
                .arg(project.root())
                .arg(serde_json::Value::Object(entries).to_string())
                .arg(&linked)
                .arg("program"))?;
            let needed: Vec<Capability> =
                serde_json::from_slice(&fs::read(linked.join("capabilities.json"))?)?;
            uses.capabilities.extend(needed);
        }
    }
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
    let compiler = project
        .root()
        .ancestors()
        .map(|root| root.join("node_modules/typescript/bin/tsc"))
        .find(|path| path.is_file())
        .context("TypeScript is not installed; install the application's dependencies first")?;
    run(Command::new("bun")
        .current_dir(project.root())
        .arg(compiler)
        .args(["--noEmit", "--project", "tsconfig.json"]))?;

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

fn run(command: &mut Command) -> Result<()> {
    let output = command
        .output()
        .context("could not run Bun; install Bun and the application's dependencies")?;
    if !output.status.success() {
        bail!(
            "JavaScript build failed:\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}
