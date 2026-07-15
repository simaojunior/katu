use std::io::IsTerminal;

use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use katu_core::config::Config;
use katu_core::protocol::SessionCommand;

use crate::{client, server};

/// Katu — a minimalist terminal multiplexer with first-class AI context.
///
/// Running `katu` with no command attaches to the most recently used
/// session, creating one if none exists.
#[derive(Debug, Parser)]
#[command(name = "katu", version, about)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create a new session and attach to it
    Start {
        /// Session name (defaults to "main")
        name: Option<String>,
        /// Create the session without attaching
        #[arg(long)]
        detached: bool,
    },
    /// Attach to an existing session
    #[command(alias = "attach")]
    Join {
        /// Session name (defaults to the most recently used session)
        name: Option<String>,
    },
    /// List sessions
    #[command(alias = "ls")]
    List,
    /// Kill a session, or the whole server with --all
    Stop {
        /// Session name (may be omitted when only one session is running)
        name: Option<String>,
        /// Kill the server and all background sessions
        #[arg(long)]
        all: bool,
    },
    /// Launch an AI agent: a floating popup inside a session, or a
    /// dedicated `ai-<dir>` session for the current directory
    Ai {
        /// Open a full window instead of the popup
        #[arg(long)]
        window: bool,
    },
    /// Test API endpoints from a mini TUI: build a request, send it,
    /// inspect the response — a floating popup inside a session
    Http {
        /// Open a full window instead of the popup
        #[arg(long)]
        window: bool,
        /// Run the TUI in this terminal even inside a session — what
        /// the popup/window pane itself runs (hence hidden: without it
        /// they would re-dispatch to the server forever).
        #[arg(long, hide = true)]
        tui: bool,
    },
    /// List AI agents running inside katu sessions
    Agents {
        /// Pick an agent with fzf and jump to it
        #[arg(long)]
        pick: bool,
    },
    /// Re-read katu.toml into the running server without restarting sessions
    Reload,
    /// Recreate sessions saved at the last clean shutdown (starts the
    /// server if it isn't running)
    Resurrect,
    /// Print a shell completion script, e.g. `katu completions fish > ~/.config/fish/completions/katu.fish`
    Completions { shell: Shell },
    /// Print a pane's scrollback, e.g. `katu capture | claude "explain this error"`
    Capture {
        /// Pane to capture (only pane 1 exists until splits land)
        #[arg(long, default_value_t = 1)]
        pane: u32,
        /// Session to capture (defaults to $KATU_SESSION)
        #[arg(long)]
        session: Option<String>,
    },
    /// Split the current pane (side by side by default)
    Split {
        /// Vertical divider: panes end up side by side (default)
        #[arg(long, conflicts_with = "horizontal")]
        vertical: bool,
        /// Horizontal divider: panes end up stacked
        #[arg(long)]
        horizontal: bool,
    },
    /// Manage windows
    Window {
        #[command(subcommand)]
        command: WindowCommand,
    },
    /// Run the background server (started automatically on demand)
    #[command(name = "__server", hide = true)]
    Server,
}

#[derive(Debug, Subcommand)]
pub enum WindowCommand {
    /// Create a new window
    New,
}

pub fn run() -> Result<()> {
    // Intercepted before clap ever sees them: only the exact bare forms,
    // so `katu start --help` etc. still get clap's normal, complete
    // per-subcommand help untouched.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() == 1 {
        match args[0].as_str() {
            "--version" | "-V" => {
                print_version();
                return Ok(());
            }
            "--help" | "-h" | "help" => {
                print_short_help();
                return Ok(());
            }
            _ => {}
        }
    }

    let cli = Cli::parse();
    match cli.command {
        None => client::join(None),
        Some(Command::Start { name, detached }) => client::start(name, detached),
        Some(Command::Join { name }) => client::join(name),
        Some(Command::List) => client::list(),
        Some(Command::Stop { name, all }) => client::stop(name, all),
        Some(Command::Ai { window }) => client::ai(window),
        Some(Command::Http { window, tui }) => client::http(window, tui),
        Some(Command::Agents { pick }) => client::agents(pick),
        Some(Command::Reload) => client::reload(),
        Some(Command::Resurrect) => client::resurrect(),
        Some(Command::Completions { shell }) => {
            let mut cmd = Cli::command();
            let name = cmd.get_name().to_string();
            clap_complete::generate(shell, &mut cmd, name, &mut std::io::stdout());
            Ok(())
        }
        Some(Command::Capture { pane, session }) => client::capture(session, pane),
        Some(Command::Split { horizontal, .. }) => client::command(if horizontal {
            SessionCommand::SplitHorizontal
        } else {
            SessionCommand::SplitVertical
        }),
        Some(Command::Window {
            command: WindowCommand::New,
        }) => client::command(SessionCommand::NewWindow),
        Some(Command::Server) => server::run(),
    }
}

/// `katu 0.1.0` on its own line, always — anything scripted against
/// `katu --version` keeps working unchanged. The brand tagline is a
/// second line, and only when it won't land in a pipe.
fn print_version() {
    println!("katu {}", env!("CARGO_PKG_VERSION"));
    if std::io::stdout().is_terminal() {
        println!(
            "\x1b[38;2;200;90;60m>_\x1b[0m \x1b[38;2;229;223;211mTupi-Guarani for \"good, proper, well made\"\x1b[0m"
        );
    }
}

/// A short semantic map instead of clap's full generated help — the
/// complete reference lives in docs/manual.md; `katu <command> --help`
/// still gives clap's normal, complete help for that one command.
fn print_short_help() {
    let config_path = Config::default_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "~/.config/katu/katu.toml".to_string());
    println!("Usage: katu <command> [options]");
    println!();
    println!("Main commands:");
    println!("  start [name]   Create a new session and attach to it");
    println!("  join  [name]   Attach to an existing session");
    println!("  list           List sessions and their AI context state");
    println!("  stop  [name]   Kill a session, or everything with --all");
    println!("  http           Test API endpoints from a mini TUI");
    println!();
    println!("Default bindings (inside a session):");
    println!(r"  alt + \          Split vertically");
    println!("  alt + -          Split horizontally");
    println!("  alt + n          New window");
    println!("  alt + r          HTTP request tool");
    println!("  ctrl+space, d    Detach");
    println!();
    println!("Edit {config_path} to customize keybindings and themes.");
    println!("Run `katu <command> --help` for full options, or see docs/manual.md.");
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
