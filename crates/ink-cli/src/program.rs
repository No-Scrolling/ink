use std::{ffi::OsString, fs, process::Command};

use anyhow::{Context, Result, ensure};
use ink_compiler::Project;

/// The bundles a release may have, the app's first.
pub const BUNDLES: [&str; 3] = ["app", "worker", "overlay"];

/// Compile the release bundles to the one C file which the generated app crate links
/// (`src/app-build.rs`), so that they share what they have in common.
pub fn compile(project: &Project) -> Result<()> {
    // `INK_COMPILER=porffor` compiles with the previous compiler, to compare the two.
    let porffor = std::env::var_os("INK_COMPILER").is_some_and(|name| name == "porffor");
    let driver = crate::android::project_framework_root(project)?
        .join("crates/ink-runtime")
        .join(if porffor { "program/compile.js" } else { "native/compile.ts" });
    let directory = project.work_path().join("program");
    fs::create_dir_all(&directory)?;
    let assets = project.android_assets_path();
    let output = directory.join("app.c");
    // Beside the linked program, so writing it does not make Cargo link it again.
    let next = project.work_path().join("app.next.c");
    let mut command = Command::new("bun");
    command.current_dir(project.root()).arg("--no-env-file").arg(&driver);
    // Written for an app with several entries, unless it loads modules on demand.
    let linked = project.work_path().join("bundle/program/program.json");
    if linked.is_file() {
        command.arg(linked).arg(&next).arg("app");
    } else {
        command
            .arg(assets.join(format!("{}.js", BUNDLES[0])))
            .arg(&next)
            .arg("app");
        for entry in &BUNDLES[1..] {
            let bundle = assets.join(format!("{entry}.js"));
            if bundle.is_file() {
                let mut argument = OsString::from(format!("{entry}="));
                argument.push(bundle);
                command.arg(argument);
            }
        }
    }
    let result = command.output().context("could not run Bun")?;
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

    /// The bundles a compiled program says it holds, a bit for each `InkEntry`.
    fn entries(program: &Path) -> u32 {
        let program = fs::read_to_string(program).unwrap();
        let (_, rest) = program.split_once("#define INK_ENTRIES ").unwrap();
        rest.split_once('u').unwrap().0.parse().unwrap()
    }

    #[test]
    fn a_release_links_one_program_for_its_bundles_and_ships_no_javascript() {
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
        assert_eq!(files(&programs), ["app.c"]);
        assert_eq!(entries(&programs.join("app.c")), 0b111);
        let assets = project.work_path().join("android/release-assets");
        assert!(!files(&assets).iter().any(|file| file.ends_with(".js")), "{:?}", files(&assets));

        let project = compile_release(&app, APP);
        assert_eq!(files(&project.work_path().join("program")), ["app.c"]);
        assert_eq!(entries(&project.work_path().join("program/app.c")), 0b001);
        fs::remove_dir_all(&app).unwrap();
    }
}
