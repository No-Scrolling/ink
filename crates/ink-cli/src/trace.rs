use std::{
    fs::{self, File},
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};

use crate::{android, load_project, output};

const LIBRARY: &str = "libink_android.so";

/// Names the functions and lines in a log, with the symbols that `ink build` kept.
pub fn run(directory: Option<&Path>, log: Option<&Path>, device: Option<&str>, symbols: Option<&Path>, all: bool) -> Result<()> {
    // A log and symbols from elsewhere need no app.
    let project = if log.is_some() && symbols.is_some() { None } else { Some(load_project(directory)?) };
    let kept = match (symbols, &project) {
        (Some(path), _) => path.to_path_buf(),
        (None, project) => project.as_ref().expect("the project was loaded").root().join("dist/symbols"),
    };
    let libraries = libraries(&kept)?;
    ensure!(!libraries.is_empty(), "no symbols in {}; ink build keeps them for each release", kept.display());
    let framework = match &project {
        Some(project) => android::project_framework_root(project)?,
        None => android::framework_root()?,
    };

    let mut command = Command::new("bun");
    command.arg("--no-env-file").arg(framework.join("crates/ink-cli/src/trace.ts")).arg(android::symbolizer(&framework)?);
    if all {
        command.arg("--all");
    }
    command.args(libraries);
    let saved = match log {
        Some(path) if path == Path::new("-") => None,
        Some(path) => {
            command.stdin(File::open(path).with_context(|| format!("could not read {}", path.display()))?);
            None
        }
        None => {
            command.stdin(Stdio::piped());
            Some(android::saved_log(&android::select_device(device)?, project.expect("the project was loaded").package())?)
        }
    };
    let mut child = command.spawn().context("could not run Bun")?;
    if let Some(saved) = saved {
        // If this fails, the process stopped, and says why.
        let _ = child.stdin.take().expect("standard input is a pipe").write_all(&saved);
    }
    match child.wait()?.code() {
        Some(0) => Ok(()),
        // It has said what it could not name.
        Some(3) => Err(output::ReportedError.into()),
        _ => anyhow::bail!("could not read the log"),
    }
}

/// The symbols at a path, or anywhere in the folder there.
fn libraries(path: &Path) -> Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    let mut found = Vec::new();
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?.path();
            if entry.is_dir() {
                found.extend(libraries(&entry)?);
            } else if entry.file_name().is_some_and(|name| name == LIBRARY) {
                found.push(entry);
            }
        }
    }
    Ok(found)
}
