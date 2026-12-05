pub mod ast_merge;
pub mod git_setup;
pub mod merger;

use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "git-fay",
    version,
    about = "Zero-conflict AST-aware Git merge driver",
    long_about = "fay (git-fay) plugs into Git's native merge driver interface to resolve structural conflicts cleanly and safely."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Configure Git to use fay as a custom merge driver
    Init {
        /// Register the merge driver globally in ~/.gitconfig instead of the current repo
        #[arg(long)]
        global: bool,
    },
    /// Remove fay configuration from Git and .gitattributes
    Uninstall {
        /// Remove from global ~/.gitconfig instead of the current repo
        #[arg(long)]
        global: bool,
    },
    /// Verify that git-fay is properly installed and configured
    Doctor,
    /// Internal Git merge driver entrypoint (%O %A %B %L %P)
    #[command(name = "merge-driver")]
    MergeDriver {
        /// Path to the common ancestor (base) version (%O)
        base: PathBuf,
        /// Path to the current branch (ours) version (%A) — merged output is written here
        ours: PathBuf,
        /// Path to the incoming branch (theirs) version (%B)
        theirs: PathBuf,
        /// Conflict marker size (%L)
        #[arg(default_value = "7")]
        marker_size: usize,
        /// Original repository file path (%P)
        path: Option<PathBuf>,
    },
}

/// Runs the CLI. Shared by the `git-fay` and `fay` binaries.
pub fn run() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Commands::Init { global } => match git_setup::init(global) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("fay init failed: {err:#}");
                ExitCode::FAILURE
            }
        },
        Commands::Uninstall { global } => match git_setup::uninstall(global) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("fay uninstall failed: {err:#}");
                ExitCode::FAILURE
            }
        },
        Commands::Doctor => match git_setup::doctor() {
            Ok(all_ok) => {
                if all_ok {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
            Err(err) => {
                eprintln!("fay doctor failed: {err:#}");
                ExitCode::FAILURE
            }
        },
        Commands::MergeDriver {
            base,
            ours,
            theirs,
            marker_size,
            path,
        } => match merger::run_merge_driver(&base, &ours, &theirs, marker_size, path.as_deref()) {
            Ok(true) => ExitCode::from(0),
            Ok(false) => ExitCode::from(1),
            Err(err) => {
                eprintln!("fay merge-driver error: {err:#}");
                ExitCode::from(2)
            }
        },
    }
}
