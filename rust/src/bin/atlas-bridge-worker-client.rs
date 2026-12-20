#![forbid(unsafe_code)]
use std::process::ExitCode;

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    use atlas_bridge_core::{rpc, workers};
    match rpc::configured(workers::client) {
        Ok(response) => rpc::print_response(response),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> ExitCode {
    eprintln!("Worker sockets require Linux");
    ExitCode::FAILURE
}
