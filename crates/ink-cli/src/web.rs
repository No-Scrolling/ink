//! `ink web`: run an app in the browser with Ink's engine compiled to WebAssembly, or export it as a
//! static site with a Cloudflare Worker for network requests.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use ink_compiler::{Capabilities, Capability, Project};
use serde_json::json;

use crate::{android, output, process, watch};

const TARGET: &str = "wasm32-wasip1";

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn run(project: Project, port: u16, open: bool, verbose: bool) -> Result<()> {
    let mut project = project.for_web(false);
    let sdk = android::framework_root_for_app(project.root())?;
    println!("{} · web", project.name());
    let wasm = engine(&sdk, None, verbose)?;

    let config = project.config_path().to_owned();
    let mut server = None;
    loop {
        let before = watch::capture(&project)?;
        let compile = output::tree_spinner("Compile", false);
        let result = ink_compiler::compile_development(&project);
        compile.finish_and_clear();
        match result {
            Ok(_) => {
                output::tree_root_field("Compile", "app.js", server.is_some());
                if server.is_none() {
                    server = Some(serve(&sdk, &project, &wasm, port, open)?);
                }
            }
            Err(error) => output::error(format!("{error:#}")),
        }
        // Refresh the resolved graph after compilation; an edit during the build still rebuilds.
        let baseline = watch::capture(&project)?;
        if !watch::inputs_changed(&before, &baseline) {
            watch::wait(&project, &baseline, || {
                if let Some(Server(child)) = &mut server {
                    ensure!(child.try_wait()?.is_none(), "the Ink web server stopped");
                }
                Ok(false)
            })?;
        }
        project = Project::load(&config)?.for_web(false);
    }
}

pub fn export(project: Project, directory: &Path, verbose: bool) -> Result<()> {
    let project = project.for_web(true);
    let sdk = android::framework_root_for_app(project.root())?;
    let output_directory = project.root().join(directory);
    println!("{} · web export", project.name());
    let compile = output::tree_spinner("Compile", false);
    let result = ink_compiler::compile(&project);
    compile.finish_and_clear();
    let capabilities = result?;
    output::tree_root_field("Compile", "app.js", false);
    let wasm = engine(&sdk, Some(&capabilities), verbose)?;

    // Exports replace their own earlier output, so they only write to folders they created.
    let marker = output_directory.join(".ink-web-export");
    ensure!(
        !output_directory.exists() || marker.is_file() || fs::read_dir(&output_directory)?.next().is_none(),
        "{} already contains other files; export to a new or empty folder",
        output_directory.display()
    );
    // Build beside the last export and replace it only once this one is complete.
    let public = output_directory.join(".public-next");
    if public.exists() {
        fs::remove_dir_all(&public)
            .with_context(|| format!("could not replace {}", public.display()))?;
    }
    let host = sdk.join("platform/web");
    fs::create_dir_all(&public)?;
    fs::write(&marker, "")?;
    for name in ["index.html", "worker.js", "audio-input.js"] {
        fs::copy(host.join(name), public.join(name))?;
    }
    let native = project.root().join("web/native.js");
    let app = json!({ "name": project.name(), "package": project.package(), "native": native.is_file(), "development": false });
    let mut bundle = Command::new("bun");
    bundle
        .args([
            "build",
            "--minify",
            "--format=esm",
            "--target=browser",
            "--external=*app-native.js",
            "--external=*barcode.js",
            "--external=*camera.js",
        ])
        .arg("--define")
        .arg(format!("INK_WEB_APP={app}"))
        .arg(host.join("host.js"))
        .arg("--outfile")
        .arg(public.join("host.js"));
    process::run_quiet(&mut bundle, "bundling the web host", verbose)?;
    fs::copy(&wasm, public.join("ink.wasm"))?;
    fs::copy(
        sdk.join("crates/ink-renderer-vulkan/src/shader.wgsl"),
        public.join("shader.wgsl"),
    )?;
    // Fonts can cache independently from the engine and the app.
    fs::create_dir_all(public.join("fonts"))?;
    for name in [
        "PublicSans-Regular.ttf",
        "PublicSans-Light.ttf",
        "PublicSans-ExtraLight.ttf",
        "NotoSansSymbols-Regular-Subsetted.ttf",
        "NotoSansSymbols-Regular-Subsetted2.ttf",
        "NotoSansSymbols-LICENCE.txt",
    ] {
        fs::copy(
            sdk.join("assets/fonts").join(name),
            public.join("fonts").join(name),
        )?;
    }
    fs::copy(
        sdk.join("assets/licenses/Public-Sans-OFL.txt"),
        public.join("fonts/Public-Sans-OFL.txt"),
    )?;
    let icon = project
        .android_resources_path()
        .join("mipmap-xxxhdpi/ic_launcher.png");
    if icon.is_file() {
        fs::copy(&icon, public.join("icon.png"))?;
    }
    let uses = |capability| capabilities.iter().any(|enabled| enabled == capability);
    for (capability, file) in [
        (Capability::BarcodeGenerate, "barcode.js"),
        (Capability::CodeScanner, "camera.js"),
    ] {
        if !uses(capability) {
            continue;
        }
        let mut command = Command::new("bun");
        command
            .args(["build", "--minify", "--format=esm", "--target=browser"])
            .arg(host.join("native").join(file))
            .arg("--outfile")
            .arg(public.join(file));
        process::run_quiet(&mut command, &format!("bundling {file}"), verbose)?;
    }
    if uses(Capability::BarcodeGenerate) || uses(Capability::CodeScanner) {
        fs::copy(
            host.join("barcode-generator/LICENCES.txt"),
            public.join("barcode-licences.txt"),
        )?;
    }
    if uses(Capability::BarcodeGenerate) {
        fs::copy(
            sdk.join("assets/fonts/DroidSansMono.woff2"),
            public.join("fonts/DroidSansMono.woff2"),
        )?;
    }
    if native.is_file() {
        let mut command = Command::new("bun");
        command
            .args(["build", "--minify", "--format=esm", "--target=browser"])
            .arg(&native)
            .arg("--outfile")
            .arg(public.join("app-native.js"));
        process::run_quiet(&mut command, "minifying web/native.js", verbose)?;
    }
    copy_directory(&project.android_assets_path(), &public.join("app"))?;
    // Static hosts may serve an octet-stream without HTTP compression.
    let icons = public.join("app/ink-icons-v1.bin");
    let packed = pack_icons(&fs::read(&icons)?);
    fs::write(icons.with_extension("rle.deflate"), packed)?;
    fs::remove_file(icons)?;
    fs::write(public.join("app/ink-web.json"), serde_json::to_vec(&app)?)?;
    let page = project.root().join("web");
    if page.is_dir() {
        copy_page(&page, &public, true)?;
    }
    let worker = output_directory.join("src");
    fs::create_dir_all(&worker)?;
    fs::copy(host.join("proxy.js"), worker.join("proxy.js"))?;
    fs::write(worker.join("index.js"), WORKER)?;
    let wrangler = json!({
        "name": worker_name(project.package()),
        "main": "src/index.js",
        "compatibility_date": "2026-11-01",
        "assets": { "directory": "./public" },
    });
    fs::write(
        output_directory.join("wrangler.jsonc"),
        serde_json::to_string_pretty(&wrangler)? + "\n",
    )?;
    // Keep the previous export until the new one is in place.
    let published = output_directory.join("public");
    let previous = output_directory.join(".public-previous");
    if previous.exists() {
        fs::remove_dir_all(&previous)?;
    }
    if published.exists() {
        fs::rename(&published, &previous)?;
    }
    fs::rename(&public, &published)?;
    if previous.exists() {
        fs::remove_dir_all(&previous)?;
    }
    output::tree_root_field("Export", output_directory.to_string_lossy(), true);
    println!(
        "\nDeploy to Cloudflare with: npx wrangler deploy --cwd {}",
        directory.display()
    );
    Ok(())
}

fn pack_icons(bytes: &[u8]) -> Vec<u8> {
    // Removing long transparent runs puts repeated mask data within DEFLATE's window.
    let mut runs = (bytes.len() as u32).to_le_bytes().to_vec();
    let mut bytes = bytes.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        runs.push(byte);
        if byte == 0 {
            let mut following = 0;
            while following < u8::MAX && bytes.next_if_eq(&0).is_some() {
                following += 1;
            }
            runs.push(following);
        }
    }
    miniz_oxide::deflate::compress_to_vec_zlib(&runs, 9)
}

// Static assets are served first; only `/__ink/fetch` reaches the Worker.
const WORKER: &str = r#"import { proxy } from "./proxy.js";

export default {
  async fetch(request) {
    const url = new URL(request.url);
    if (url.pathname === "/__ink/fetch") return proxy(request, { methods: ["GET", "HEAD"], sameOrigin: true });
    return new Response("Not found", { status: 404 });
  },
};
"#;

fn worker_name(package: &str) -> String {
    let name: String = package
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    name.trim_matches('-').chars().take(63).collect()
}

fn copy_directory(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in
        fs::read_dir(source).with_context(|| format!("could not read {}", source.display()))?
    {
        let path = entry?.path();
        let target = destination.join(path.file_name().expect("directory entries have names"));
        if path.is_dir() {
            copy_directory(&path, &target)?;
        } else {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

/// Copies an app's own page from `web/`: its `index.html` replaces Ink's, and its other files sit
/// beside the host's. `native.js` is bundled separately, and no other file may replace Ink's.
fn copy_page(source: &Path, destination: &Path, top: bool) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in
        fs::read_dir(source).with_context(|| format!("could not read {}", source.display()))?
    {
        let path = entry?.path();
        let name = path.file_name().expect("directory entries have names");
        if top && name == "native.js" {
            continue;
        }
        let target = destination.join(name);
        if path.is_dir() {
            copy_page(&path, &target, false)?;
            continue;
        }
        ensure!(
            !target.exists() || (top && name == "index.html"),
            "{} has the same path as a file Ink publishes; rename it",
            path.display()
        );
        fs::copy(&path, &target)?;
    }
    Ok(())
}

fn engine(sdk: &Path, capabilities: Option<&Capabilities>, verbose: bool) -> Result<PathBuf> {
    let progress = output::tree_spinner("Engine", false);
    let wasm = build_engine(sdk, capabilities, verbose);
    progress.finish_and_clear();
    let wasm = wasm?;
    output::tree_root_field("Engine", "WebAssembly · WebGPU", false);
    Ok(wasm)
}

fn build_engine(sdk: &Path, capabilities: Option<&Capabilities>, verbose: bool) -> Result<PathBuf> {
    let mut target =
        sdk.join(std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into()));
    let mut command = Command::new("cargo");
    command.current_dir(sdk).args([
        if capabilities.is_some() {
            "rustc"
        } else {
            "build"
        },
        "--locked",
        "-p",
        "ink-web",
        "--target",
        TARGET,
    ]);
    let profile = if let Some(capabilities) = capabilities {
        let features = std::iter::once("external-primary-font")
            .chain(
                capabilities
                    .iter()
                    .filter_map(|capability| match capability {
                        Capability::CameraPermission => Some("camera"),
                        Capability::Maps => Some("maps"),
                        Capability::TextInput => Some("text-input"),
                        Capability::UiCanvas => Some("ui-canvas"),
                        Capability::UiLists => Some("ui-lists"),
                        Capability::UiMessages => Some("ui-messages"),
                        Capability::UiPlaying => Some("ui-playing"),
                        Capability::Video => Some("video"),
                        _ => None,
                    }),
            )
            .collect::<Vec<_>>()
            .join(",");
        // Cargo gives all cdylib feature sets the same output filename.
        target = target.join("ink-web").join(&features);
        command.args(["--no-default-features", "--features", &features]);
        "ink-web-release"
    } else {
        "release"
    };
    command
        .args(["--profile", profile, "--target-dir"])
        .arg(&target);
    if capabilities.is_some() {
        command.args(["--", "-Clink-arg=--compress-relocations"]);
    }
    process::run_quiet(&mut command, "building Ink's WebAssembly engine", verbose)?;
    let wasm = target.join(TARGET).join(profile).join("ink_web.wasm");
    ensure!(wasm.is_file(), "Cargo did not produce {}", wasm.display());
    Ok(wasm)
}

fn serve(sdk: &Path, project: &Project, wasm: &Path, port: u16, open: bool) -> Result<Server> {
    let mut command = Command::new("bun");
    command
        .arg(sdk.join("platform/web/serve.ts"))
        .arg("--app")
        .arg(project.android_assets_path())
        .arg("--wasm")
        .arg(wasm)
        .args([
            "--name",
            project.name(),
            "--package",
            project.package(),
            "--port",
            &port.to_string(),
        ])
        .stdin(Stdio::null());
    let icon = project
        .android_resources_path()
        .join("mipmap-xxxhdpi/ic_launcher.png");
    if icon.is_file() {
        command.arg("--icon").arg(icon);
    }
    let native = project.root().join("web/native.js");
    if native.is_file() {
        command.arg("--native").arg(native);
    }
    let page = project.root().join("web");
    if page.is_dir() {
        command.arg("--page").arg(page);
    }
    if open {
        command.arg("--open");
    }
    command
        .spawn()
        .map(Server)
        .context("could not start the Ink web server with Bun")
}
