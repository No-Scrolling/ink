use std::{fs, process::Command};

use anyhow::{Context, Result, ensure};
use ink_compiler::Project;

/// A release's bundles, each compiled to a program of its own. `src/app-build.rs` links them.
pub const BUNDLES: [&str; 3] = ["app", "worker", "overlay"];

/// Compile the release bundles to the C files which the generated app crate links.
pub fn compile(project: &Project) -> Result<()> {
    let driver = crate::android::project_framework_root(project)?
        .join("crates/ink-runtime/program/compile.js");
    let directory = project.work_path().join("program");
    fs::create_dir_all(&directory)?;
    for name in BUNDLES {
        let bundle = project.android_assets_path().join(format!("{name}.js"));
        let output = directory.join(format!("{name}.c"));
        if !bundle.is_file() {
            // A program left by an earlier build would still be linked.
            match fs::remove_file(&output) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
                _ => continue,
            }
        }
        // Beside the linked programs, so writing it does not make Cargo link them again.
        let next = project.work_path().join(format!("{name}.next.c"));
        let mut command = Command::new("bun");
        command
            .current_dir(project.root())
            .arg("--no-env-file")
            .arg(&driver)
            .arg(bundle)
            .arg(&next)
            .arg(name);
        // Android stops workers, and the user closes overlays, while the app's process lives on.
        if name != "app" {
            command.arg("--interruptible");
        }
        let result = command.output().context("could not run Bun")?;
        ensure!(
            result.status.success(),
            "could not compile the {name} bundle to native code:\n{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        // Cargo rebuilds when the file is newer, so an unchanged program keeps its timestamp.
        if fs::read(&output).ok() != Some(fs::read(&next)?) {
            fs::rename(next, output)?;
        } else {
            fs::remove_file(next)?;
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        os::unix::fs::symlink,
        path::{Path, PathBuf},
    };

    use super::*;
    use crate::android::{self, Profile};

    const APP: &str = "name = \"Programs\"\npackage = \"com.example.programs\"\nversion = \"1.0.0\"\nversion_code = 1\n";

    /// Runs a release build up to signing, which this app leaves unconfigured.
    fn compile_release(app: &Path, manifest: &str) -> Project {
        fs::write(app.join("ink.toml"), manifest).unwrap();
        let project = Project::load(app.join("ink.toml")).unwrap();
        let error = android::build(&project, Profile::Release, false).err().unwrap();
        assert!(format!("{error:#}").contains("release signing is not configured"), "{error:#}");
        project
    }

    fn files(directory: &Path) -> Vec<String> {
        let mut names = Vec::new();
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if entry.file_type().unwrap().is_dir() {
                names.extend(files(&entry.path()).into_iter().map(|file| format!("{name}/{file}")));
            } else {
                names.push(name);
            }
        }
        names.sort();
        names
    }

    #[test]
    fn a_release_links_a_program_for_each_bundle_and_ships_no_javascript() {
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
        let app: PathBuf = repository.join(format!(".test-output/release-programs-{}", std::process::id()));
        fs::create_dir_all(app.join("app")).unwrap();
        fs::create_dir_all(app.join("node_modules/@types")).unwrap();
        fs::create_dir_all(app.join("node_modules/@ink")).unwrap();
        for (name, target) in [
            ("ink", "packages/ink"),
            ("@ink/background", "packages/background"),
            ("@ink/network", "packages/network"),
            ("@ink/overlays", "packages/overlays"),
            ("react", "examples/counter/node_modules/react"),
            ("@types/react", "node_modules/@types/react"),
        ] {
            symlink(repository.join(target), app.join("node_modules").join(name)).unwrap();
        }
        for name in ["app/index.tsx", "tsconfig.json"] {
            fs::copy(repository.join("examples/counter").join(name), app.join(name)).unwrap();
        }
        fs::write(app.join("package.json"), r#"{"dependencies":{"ink":"file:../../packages/ink"}}"#).unwrap();
        // The network package's web APIs are a script of their own in other builds.
        let index = fs::read_to_string(app.join("app/index.tsx")).unwrap();
        fs::write(app.join("app/index.tsx"), format!("import \"@ink/network\";\n{index}")).unwrap();
        fs::write(app.join("worker.ts"), "import \"@ink/network\";\n").unwrap();
        fs::write(app.join("overlay.ts"), "import \"@ink/network\";\n").unwrap();

        let project = compile_release(
            &app,
            &format!("{APP}[background]\nentry = \"worker.ts\"\n[overlays]\nentry = \"overlay.ts\"\n"),
        );
        let programs = project.work_path().join("program");
        assert_eq!(files(&programs), ["app.c", "overlay.c", "worker.c"]);
        for name in BUNDLES {
            let program = fs::read_to_string(programs.join(format!("{name}.c"))).unwrap();
            assert!(program.contains(&format!("#define INK_PROGRAM {name}\n")), "{name}");
        }
        let assets = project.work_path().join("android/release-assets");
        assert!(!files(&assets).iter().any(|file| file.ends_with(".js")), "{:?}", files(&assets));

        let project = compile_release(&app, APP);
        assert_eq!(files(&project.work_path().join("program")), ["app.c"]);
        fs::remove_dir_all(&app).unwrap();
    }
}
