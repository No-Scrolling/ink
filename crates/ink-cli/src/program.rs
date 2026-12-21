use std::{fs, path::Path, process::Command};

use anyhow::{Context, Result, ensure};
use ink_compiler::Project;

/// Compile the release bundle to the C file which the generated app crate links.
pub fn compile(project: &Project) -> Result<()> {
    check_supported(&project.android_assets_path())?;
    let driver = crate::android::project_framework_root(project)?
        .join("crates/ink-runtime/program/compile.js");
    let directory = project.work_path().join("program");
    fs::create_dir_all(&directory)?;
    let output = directory.join("app.c");
    let next = directory.join("app.next.c");
    let result = Command::new("bun")
        .current_dir(project.root())
        .arg("--no-env-file")
        .arg(driver)
        .arg(project.work_path().join("bundle/app.js"))
        .arg(&next)
        .arg("app")
        .output()
        .context("could not run Bun")?;
    ensure!(
        result.status.success(),
        "could not compile the app to native code:\n{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    // Cargo rebuilds when the file is newer, so an unchanged program keeps its timestamp.
    if fs::read(&output).ok() != Some(fs::read(&next)?) {
        fs::rename(next, output)?;
    } else {
        fs::remove_file(next)?;
    }
    Ok(())
}

/// Features which release builds cannot compile yet, found by the bundles they produce.
fn check_supported(assets: &Path) -> Result<()> {
    for (bundle, feature) in [
        ("worker.js", "a background worker"),
        ("overlay.js", "an overlay entry"),
        ("ink-assets/ink-web.js", "the split web runtime"),
    ] {
        ensure!(
            !assets.join(bundle).is_file(),
            "release builds cannot compile {feature} yet; use `ink build --debug`"
        );
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use std::{os::unix::fs::symlink, path::PathBuf};

    use super::*;
    use crate::android::{self, Profile};

    #[test]
    fn a_release_build_with_a_background_worker_names_the_unsupported_feature() {
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
        let app: PathBuf = repository.join(format!(".test-output/release-worker-{}", std::process::id()));
        fs::create_dir_all(app.join("app")).unwrap();
        fs::create_dir_all(app.join("node_modules/@types")).unwrap();
        fs::create_dir_all(app.join("node_modules/@ink")).unwrap();
        for (name, target) in [
            ("ink", "packages/ink"),
            ("@ink/background", "packages/background"),
            ("@ink/network", "packages/network"),
            ("react", "examples/counter/node_modules/react"),
            ("@types/react", "node_modules/@types/react"),
        ] {
            symlink(repository.join(target), app.join("node_modules").join(name)).unwrap();
        }
        for name in ["app/index.tsx", "tsconfig.json"] {
            fs::copy(repository.join("examples/counter").join(name), app.join(name)).unwrap();
        }
        fs::write(app.join("package.json"), r#"{"dependencies":{"ink":"file:../../packages/ink"}}"#).unwrap();
        fs::write(app.join("worker.ts"), "export {};\n").unwrap();
        fs::write(
            app.join("ink.toml"),
            "name = \"Worker\"\npackage = \"com.example.worker\"\nversion = \"1.0.0\"\nversion_code = 1\n\n[background]\nentry = \"worker.ts\"\n",
        )
        .unwrap();

        let result = android::build(&Project::load(app.join("ink.toml")).unwrap(), Profile::Release, false);
        fs::remove_dir_all(&app).unwrap();

        let error = format!("{:#}", result.err().unwrap());
        assert!(error.contains("cannot compile a background worker yet"), "{error}");
    }
}
