use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "ink",
    version,
    about = "Build small Android apps with TypeScript and Rust",
    disable_help_subcommand = true,
    after_help = "Examples:\n  ink dev\n  ink build\n  ink -C examples/counter check"
)]
pub struct Cli {
    /// Run as if Ink was started in this directory
    #[arg(short = 'C', value_name = "DIR", global = true)]
    pub directory: Option<PathBuf>,

    /// Show Cargo, Gradle and ADB output
    #[arg(long, global = true)]
    pub verbose: bool,

    #[command(subcommand)]
    pub command: Option<InkCommand>,
}

#[derive(Subcommand)]
pub enum InkCommand {
    /// Install this application's dependencies using the installed Ink release
    Install,
    /// Check prerequisites and offer to install missing build tools
    Setup {
        #[command(subcommand)]
        command: Option<SetupCommand>,
    },
    /// Install a new Ink release
    #[command(visible_alias = "upgrade")]
    Update {
        /// Release version; defaults to the latest published release
        version: Option<String>,
    },
    /// Create an app using the selected local SDK
    Create {
        // A distinct ID keeps the global -C directory from also receiving this value.
        #[arg(id = "app_directory", value_name = "DIRECTORY")]
        directory: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value = "com.example.inkapp")]
        package: String,
        /// GitHub owner/repository for README badges and the download link
        #[arg(long)]
        repository: Option<String>,
    },
    /// Add modules from this app's Ink SDK and install their dependencies
    Add {
        #[arg(required = true)]
        modules: Vec<String>,
    },

    /// Check formatting, lint and types without changing files
    Check,

    /// Format the application's source files
    Format,

    /// Lint the application without changing files
    Lint,

    /// Build an optimised, release-signed APK
    Build {
        /// Build a development APK instead
        #[arg(long)]
        debug: bool,
    },

    /// Build, install and watch on a connected Android device
    #[command(after_help = "While watching: a opens the app, r reloads it, Ctrl-C stops Ink.")]
    Dev {
        /// Select a device by its serial or a unique name
        #[arg(long, value_name = "DEVICE")]
        device: Option<String>,

        /// Build and launch once instead of watching for changes
        #[arg(long)]
        once: bool,

        /// Stream application and crash logs
        #[arg(long)]
        logs: bool,

        /// Build and watch without opening the app automatically
        #[arg(long)]
        no_open: bool,
    },

    /// Run the app in a browser and reload it when files change
    #[command(after_help = "Requires a browser with WebGPU. Network requests go through a local proxy, or a Worker in exports.")]
    Web {
        /// Port for the local server
        #[arg(long, default_value_t = 4173)]
        port: u16,

        /// Serve without opening a browser
        #[arg(long)]
        no_open: bool,

        /// Write a static site and Cloudflare Worker to this directory instead of serving
        #[arg(long, value_name = "DIR")]
        export: Option<PathBuf>,
    },

    /// List connected Android devices
    Devices,

    /// Stream logs from the installed application
    Logs {
        /// Select a device by its serial or a unique name
        #[arg(long, value_name = "DEVICE")]
        device: Option<String>,

        /// Show only native resource and action transitions
        #[arg(long)]
        resources: bool,
    },

    /// Name the functions and lines in the errors and crashes of a release
    #[command(after_help = "Examples:\n  ink trace\n  ink trace crash.txt\n  adb logcat -d | ink trace -")]
    Trace {
        /// File with the log, or - for standard input; defaults to the log of the installed app on a connected device
        log: Option<PathBuf>,

        /// Select a device by its serial or a unique name
        #[arg(long, value_name = "DEVICE", conflicts_with = "log")]
        device: Option<String>,

        /// Symbols that a build kept, or a folder with those of several; defaults to dist/symbols
        #[arg(long, value_name = "PATH")]
        symbols: Option<PathBuf>,

        /// Include the functions of Ink's own runtime
        #[arg(long)]
        all: bool,
    },

    /// Show resolved application and build information
    Info,

    /// Generate a header image from four app screenshots
    Header {
        /// Screenshot files in display order; defaults to assets/a.png through assets/d.png
        #[arg(num_args = 4)]
        screenshots: Vec<PathBuf>,
        /// Output PNG, relative to the app directory
        #[arg(long, default_value = "assets/header.png")]
        out: PathBuf,
    },

    /// Export a page or TSX composition as a 1080 × 1240 design frame
    Export(crate::export::ExportArgs),

    /// Check the local Ink and Android development environment
    Doctor,
}

#[derive(Subcommand)]
pub enum SetupCommand {
    /// Add GitHub workflows for preparing and publishing signed app releases
    Release,
    /// Point coding agents to Ink's design guide in AGENTS.md
    Agents,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn create_directory_is_not_also_the_working_directory() {
        let cli = Cli::try_parse_from(["ink", "create", "my-app"]).unwrap();
        assert_eq!(cli.directory, None);
        let Some(InkCommand::Create { directory, .. }) = cli.command else { panic!("expected create") };
        assert_eq!(directory, PathBuf::from("my-app"));
    }

    #[test]
    fn a_trace_reads_a_log_or_a_device_and_not_both() {
        let log = |arguments: &[&str]| match Cli::try_parse_from(arguments).ok()?.command {
            Some(InkCommand::Trace { log, .. }) => Some(log),
            _ => None,
        };
        assert_eq!(log(&["ink", "trace", "-"]), Some(Some(PathBuf::from("-"))));
        assert_eq!(log(&["ink", "trace", "--device", "phone"]), Some(None));
        assert_eq!(log(&["ink", "trace", "crash.txt", "--device", "phone"]), None);
    }
}
