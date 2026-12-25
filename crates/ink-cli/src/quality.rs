use std::{
    path::PathBuf,
    process::{Command, Output},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use ink_compiler::Project;

use crate::{android, output};

const SOURCES: &str = "**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}";

fn tool(project: &Project, name: &str) -> Result<PathBuf> {
    let path = android::project_framework_root(project)?
        .join("node_modules/.bin")
        .join(name);
    if !path.is_file() {
        anyhow::bail!(
            "{name} is not installed in the Ink SDK; run `bun install` in the SDK checkout"
        );
    }
    Ok(path)
}

fn format_command(project: &Project, write: bool) -> Result<Command> {
    let mut command = Command::new("bun");
    command
        .arg(tool(project, "oxfmt")?)
        .current_dir(project.root())
        .args([
            if write { "--write" } else { "--check" },
            "--no-error-on-unmatched-pattern",
            SOURCES,
        ])
        .args(["!**/.ink/**", "!**/dist/**", "!**/node_modules/**"]);
    Ok(command)
}

fn lint_command(project: &Project) -> Result<Command> {
    let config = android::project_framework_root(project)?.join("oxlint.config.mjs");
    anyhow::ensure!(
        config.is_file(),
        "Ink lint configuration is missing from the SDK"
    );
    let mut command = Command::new("bun");
    command
        .arg(tool(project, "oxlint")?)
        .current_dir(project.root())
        .args([
            "--deny-warnings",
            "--report-unused-disable-directives",
            "--format=stylish",
            "--config",
        ])
        .arg(config)
        .args([
            "--ignore-pattern",
            ".ink/**",
            "--ignore-pattern",
            "**/.ink/**",
            "--ignore-pattern",
            "dist/**",
            "--ignore-pattern",
            "**/dist/**",
            "--ignore-pattern",
            "node_modules/**",
            "--ignore-pattern",
            "**/node_modules/**",
            ".",
        ]);
    Ok(command)
}

pub fn lint(project: &Project, verbose: bool) -> Result<()> {
    println!("{} · lint", project.name());
    run_step(lint_command(project), "Lint", "no issues", verbose)
}

pub fn format(project: &Project, verbose: bool) -> Result<()> {
    println!("{} · format", project.name());
    run_step(format_command(project, true), "Format", "done", verbose)
}

/// Runs every step, so that what one finds does not hide what another does.
pub fn check(project: &Project, verbose: bool) -> Result<()> {
    println!("{} · check", project.name());
    let started = Instant::now();
    let passed = std::thread::scope(|scope| -> Result<bool> {
        let format = scope.spawn(|| run(format_command(project, false)));
        let lint = scope.spawn(|| run(lint_command(project)));
        let compile = scope.spawn(|| ink_compiler::check(project, || crate::program::compile(project)));
        let format = finish_step(|| join(format), "Format", "passed", verbose, false);
        let lint = finish_step(|| join(lint), "Lint", "no issues", verbose, false);

        let progress = output::tree_spinner("Compile", true);
        let compiled = join(compile);
        progress.finish_and_clear();
        if let Err(error) = compiled {
            output::tree_step("Compile", "failed", true, false);
            output::tree_diagnostic(&format!("{error:#}"));
            return Ok(false);
        }
        output::tree_step("Compile", "passed", false, true);
        output::tree_field(false, false, "Bundle", "passed");
        output::tree_field(false, false, "TypeScript", "no errors");
        output::tree_field(false, true, "Machine code", "passed");
        output::tree_permissions("Release permissions", &android::permissions(project)?, true);
        android::show_warnings(project)?;
        Ok(format.is_ok() && lint.is_ok())
    })?;
    if !passed {
        return Err(output::ReportedError.into());
    }
    println!("\nChecked in {}", output::duration(started.elapsed()));
    Ok(())
}

fn join<T>(step: std::thread::ScopedJoinHandle<'_, T>) -> T {
    step.join().expect("a step of the check panicked")
}

fn run(command: Result<Command>) -> Result<(Output, Duration)> {
    let mut command = command?;
    let started = Instant::now();
    let output = command
        .output()
        .with_context(|| format!("Could not start {}", command.get_program().to_string_lossy()))?;
    Ok((output, started.elapsed()))
}

fn run_step(command: Result<Command>, label: &str, success: &str, verbose: bool) -> Result<()> {
    finish_step(|| run(command), label, success, verbose, true)
}

fn finish_step(
    result: impl FnOnce() -> Result<(Output, Duration)>,
    label: &str,
    success: &str,
    verbose: bool,
    last: bool,
) -> Result<()> {
    let progress = output::tree_spinner(label, last);
    let result = result();
    progress.finish_and_clear();
    let (result, elapsed) = match result {
        Ok(result) => result,
        Err(error) => {
            output::tree_step(label, "failed", last, false);
            output::tree_diagnostic(&format!("{error:#}"));
            return Err(output::ReportedError.into());
        }
    };

    if !result.status.success() {
        output::tree_step(label, "failed", last, false);
        show_output(&result.stdout);
        show_output(&result.stderr);
        return Err(output::ReportedError.into());
    }

    if verbose {
        show_output(&result.stdout);
        show_output(&result.stderr);
    }
    let detail = format!("{success} · {}", output::duration(elapsed));
    if last {
        output::tree_root_field(label, detail, true);
    } else {
        output::tree_step(label, &detail, false, true);
    }
    Ok(())
}

fn show_output(bytes: &[u8]) {
    let output = String::from_utf8_lossy(bytes);
    if !output.trim().is_empty() {
        output::tree_diagnostic(&output);
    }
}
