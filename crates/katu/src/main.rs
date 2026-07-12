mod agents;
mod cli;
mod client;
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
