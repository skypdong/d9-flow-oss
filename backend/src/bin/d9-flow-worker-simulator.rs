//! Closed, model-free simulation entrypoint; no child process, network client or source access.

use d9_flow_server::worker_simulator::{
    STAGE_DELAY, emit_profile, emit_simulation, read_input,
};
use std::{ffi::OsStr, io, process::ExitCode};

/**
 * Selects only the fixed default SAMPLE producer or exact profile canary argument.
 * Returns: completion without echoing rejected input or accepting arbitrary executable options.
 */
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        let input = read_input(io::stdin().lock())?;
        emit_simulation(&input, io::stdout().lock(), STAGE_DELAY)
    } else if args.len() == 1 && args[0] == OsStr::new("profile") {
        emit_profile(io::stdout().lock())
    } else {
        Err("Only the fixed SAMPLE or profile mode is supported.".into())
    }
}

/**
 * Keeps failure diagnostics static and returns an ordinary failing process status.
 * Returns: zero for complete bounded output, otherwise one; no worker request is retried here.
 */
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
