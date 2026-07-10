use anyhow::{bail, Result};
use clap::{Parser, Subcommand};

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
    /// Print a pane's scrollback, e.g. `katu capture | claude "explain this error"`
    Capture {
        /// Pane to capture (only pane 1 exists until splits land)
        #[arg(long, default_value_t = 1)]
        pane: u32,
        /// Session to capture (defaults to $KATU_SESSION)
        #[arg(long)]
        session: Option<String>,
    },
    /// Split the current pane (planned for v0.2)
    Split {
        #[arg(long, conflicts_with = "horizontal")]
        vertical: bool,
        #[arg(long)]
        horizontal: bool,
    },
    /// Manage windows (planned for v0.2)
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
    let cli = Cli::parse();
    match cli.command {
        None => client::join(None),
        Some(Command::Start { name, detached }) => client::start(name, detached),
        Some(Command::Join { name }) => client::join(name),
        Some(Command::List) => client::list(),
        Some(Command::Stop { name, all }) => client::stop(name, all),
        Some(Command::Capture { pane, session }) => client::capture(session, pane),
        Some(Command::Split { .. }) => {
            bail!("pane splits are not implemented yet (planned for v0.2)")
        }
        Some(Command::Window { .. }) => {
            bail!("multiple windows are not implemented yet (planned for v0.2)")
        }
        Some(Command::Server) => server::run(),
    }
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
