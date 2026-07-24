mod agents;
mod claude_usage;
mod cli;
mod client;
mod http;
mod palette;
mod server;

use std::process::ExitCode;

fn main() -> ExitCode {
    match cli::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("katu: {err:#}");
            ExitCode::FAILURE
        }
    }
}
