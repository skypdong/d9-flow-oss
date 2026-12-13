//! Closed, model-free analysis-fixture entrypoint; no child process, network client or source access.

use d9_flow_server::analysis_worker::{emit_fixture, read_input};
use d9_flow_server::worker_simulator::{STAGE_DELAY, emit_profile};
use std::{ffi::OsStr, io, process::ExitCode};

/**
 * Selects only the fixed three-stage SAMPLE fixture or exact profile canary argument.
 * Returns: completion without echoing rejected input or accepting arbitrary executable options.
 */
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        let input = read_input(io::stdin().lock())?;
        emit_fixture(&input, io::stdout().lock(), STAGE_DELAY)
    } else if args.len() == 1 && args[0] == OsStr::new("profile") {
        emit_profile(io::stdout().lock())
    } else {
        Err("Only the fixed analysis fixture or profile mode is supported.".into())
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
