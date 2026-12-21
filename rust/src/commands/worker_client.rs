use std::process::ExitCode;

#[cfg(target_os = "linux")]
pub fn execute(args: std::env::ArgsOs) -> ExitCode {
    use atlas_bridge_core::{rpc, workers};
    match rpc::configured(|protocol| workers::client(protocol, args)) {
        Ok(response) => rpc::print_response(response),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn execute(_args: std::env::ArgsOs) -> ExitCode {
    eprintln!("Worker sockets require Linux");
    ExitCode::FAILURE
}
