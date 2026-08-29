//! `omarchy-share-portal` — Hyprland RemoteDesktop portal backend.
//!
//! Usage:
//!   omarchy-share-portal                 run in foreground
//!   omarchy-share-portal --install       write the user-level .portal file
//!   omarchy-share-portal --uninstall     remove it

use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "omarchy-share-portal",
    about = "Omarchy Share — Hyprland RemoteDesktop portal backend (EIS → wlr virtual input)"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    /// Write the .portal file and exit (must run `--run` after)
    #[arg(long, global = true)]
    install: bool,
    /// Remove the .portal file and exit
    #[arg(long, global = true)]
    uninstall: bool,
}

#[derive(Subcommand)]
enum Cmd {}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let cli = Cli::parse();
    if cli.uninstall {
        return match uninstall_portal_file() {
            Ok(()) => {
                println!("portal file removed");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if cli.install {
        return match install_portal_file() {
            Ok(path) => {
                println!(
                    "portal file installed at {} — restart xdg-desktop-portal: \
                     systemctl --user restart xdg-desktop-portal",
                    path.display()
                );
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }

    tracing::info!("starting omarchy-share-portal …");
    match omarchy_share_portal::portal::serve_until_shutdown() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("portal backend failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn install_portal_file() -> std::io::Result<std::path::PathBuf> {
    use std::io::Write;
    let path = omarchy_share_portal::portal_file_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::File::create(&path)?;
    f.write_all(omarchy_share_portal::PORTAL_FILE_CONTENT.as_bytes())?;
    Ok(path)
}

fn uninstall_portal_file() -> std::io::Result<()> {
    let path = omarchy_share_portal::portal_file_path();
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}