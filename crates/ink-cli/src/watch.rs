use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result};
use ink_compiler::Project;

static FRAMEWORK: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn include_framework(root: PathBuf) {
    let _ = FRAMEWORK.set(root);
}

const POLL_INTERVAL: Duration = Duration::from_millis(75);
const DEBOUNCE: Duration = Duration::from_millis(225);

#[derive(Clone, PartialEq, Eq)]
pub struct Snapshot(BTreeMap<PathBuf, FileState>);

#[derive(Clone, PartialEq, Eq)]
struct FileState {
    modified: SystemTime,
    length: u64,
}

pub fn capture(project: &Project) -> Result<Snapshot> {
    let root = project.root();
    let mut files = BTreeMap::new();
    visit(root, root, &mut files)?;
    if let Some(framework) = FRAMEWORK.get() {
        for name in [
            "Cargo.toml",
            "Cargo.lock",
            "sdk.json",
            "package.json",
            "bun.lock",
        ] {
            let path = framework.join(name);
            if let Ok(metadata) = fs::metadata(&path) {
                files.insert(
                    path,
                    FileState {
                        modified: metadata.modified()?,
                        length: metadata.len(),
                    },
                );
            }
        }

        for directory in [framework.join("platform/android"), framework.join("crates")] {
            visit(&directory, &directory, &mut files)?;
        }
    }
    if let Ok(bytes) = fs::read(project.bundle_manifest_path())
        && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && let Some(inputs) = value["inputs"].as_array()
    {
        for input in inputs.iter().filter_map(serde_json::Value::as_str) {
            let path = PathBuf::from(input);
            if path.components().any(|part| part.as_os_str() == ".ink") {
                continue;
            }
            if let Some(parent) = path.parent()
                && let Ok(metadata) = fs::metadata(parent)
            {
                files.insert(
                    parent.to_owned(),
                    FileState {
                        modified: metadata.modified()?,
                        length: metadata.len(),
                    },
                );
            }
            if let Ok(metadata) = fs::metadata(&path) {
                files.insert(
                    path,
                    FileState {
                        modified: metadata.modified()?,
                        length: metadata.len(),
                    },
                );
            }
        }
    }
    Ok(Snapshot(files))
}

pub fn inputs_changed(before: &Snapshot, after: &Snapshot) -> bool {
    before.0.iter().any(|(path, state)| {
        !path.is_dir()
            && match after.0.get(path) {
                Some(current) => current != state,
                None => fs::metadata(path).map_or(true, |metadata| {
                    metadata.len() != state.length
                        || metadata.modified().ok() != Some(state.modified)
                }),
            }
    })
}

pub fn wait(
    project: &Project,
    baseline: &Snapshot,
    mut on_tick: impl FnMut() -> Result<bool>,
) -> Result<()> {
    loop {
        thread::sleep(POLL_INTERVAL);
        if on_tick()? {
            return Ok(());
        }
        let current = capture(project)?;
        if &current != baseline {
            settle(project, current)?;
            return Ok(());
        }
    }
}

pub fn settle(project: &Project, mut current: Snapshot) -> Result<Snapshot> {
    let mut quiet = Duration::ZERO;
    while quiet < DEBOUNCE {
        thread::sleep(POLL_INTERVAL);
        let next = capture(project)?;
        if next == current {
            quiet += POLL_INTERVAL;
        } else {
            current = next;
            quiet = Duration::ZERO;
        }
    }
    Ok(current)
}

fn visit(root: &Path, directory: &Path, files: &mut BTreeMap<PathBuf, FileState>) -> Result<()> {
    let entries = fs::read_dir(directory)
        .with_context(|| format!("could not read {}", directory.display()))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("could not read {}", directory.display()))?;
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .expect("walked paths stay under the project root");
        if ignored(relative) {
            continue;
        }
        let metadata = entry
            .metadata()
            .with_context(|| format!("could not inspect {}", path.display()))?;
        if metadata.is_dir() {
            visit(root, &path, files)?;
        } else if metadata.is_file() {
            files.insert(
                path.to_owned(),
                FileState {
                    modified: metadata
                        .modified()
                        .with_context(|| format!("could not inspect {}", path.display()))?,
                    length: metadata.len(),
                },
            );
        }
    }
    Ok(())
}

fn ignored(relative: &Path) -> bool {
    relative.components().any(|component| {
        matches!(
            component.as_os_str().to_str(),
            Some(".ink" | ".git" | "target" | "build" | ".gradle" | "dist" | "node_modules")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Workspace(PathBuf);
    impl Drop for Workspace {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    // `ink dev` and `ink web` compile the same app into different bundles. When one watched the
    // other's bundle manifest, each rebuild changed the other's inputs and they rebuilt forever.
    #[test]
    fn web_builds_ignore_development_bundle_inputs() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../.test-output/watch-separation-{}", std::process::id()));
        let _workspace = Workspace(base.clone());
        let root = base.join("app");
        fs::create_dir_all(root.join("app")).unwrap();
        fs::write(root.join("ink.toml"), "name = \"Watch\"\npackage = \"com.example.watch\"\nversion = \"1.0.0\"\nversion_code = 1\n").unwrap();
        // A linked package outside the app, such as a local SDK checkout.
        let package = base.join("package.ts");
        fs::write(&package, "export const value = 1;\n").unwrap();
        let development = Project::load(root.join("ink.toml")).unwrap();
        let web = development.for_web(false);

        let before = capture(&web).unwrap();
        fs::create_dir_all(development.bundle_manifest_path().parent().unwrap()).unwrap();
        fs::write(development.bundle_manifest_path(), serde_json::json!({ "inputs": [package.canonicalize().unwrap()] }).to_string()).unwrap();
        assert!(capture(&web).unwrap() == before, "a development build changed what ink web watches");

        let watching = capture(&development).unwrap();
        thread::sleep(Duration::from_millis(20));
        fs::write(&package, "export const value = 2;\n").unwrap();
        assert!(capture(&development).unwrap() != watching, "ink dev stopped watching its bundle inputs");
        assert!(capture(&web).unwrap() == before, "ink web rebuilt for an input only ink dev uses");
    }
}
