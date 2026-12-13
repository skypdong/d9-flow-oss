//! Fixed offline readiness entrypoint; no model, provider, login or application API operation.
use d9_flow_server::analysis_readiness::{
    emit_canary_child, emit_namespace_child, emit_namespace_marker, emit_probe, read_input,
};
use std::{ffi::OsStr, io, process::ExitCode};

/**
 * Selects only bounded stdin probes or the compiled standalone read-only canary child.
 */
fn run() -> Result<u8, String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        let input = read_input(io::stdin().lock())?;
        emit_probe(&input, io::stdout().lock())
    } else if args.len() == 1 && args[0] == OsStr::new("canary-child") {
        emit_canary_child(io::stdout().lock())
    } else if args.len() == 1 && args[0] == OsStr::new("namespace-user-child") {
        emit_namespace_child("unshare-user", io::stdout().lock())
    } else if args.len() == 1 && args[0] == OsStr::new("namespace-user-mount-child") {
        emit_namespace_child("unshare-user-mount", io::stdout().lock())
    } else if args.len() == 1 && args[0] == OsStr::new("namespace-marker") {
        emit_namespace_marker(io::stdout().lock())
    } else {
        Err("Only fixed offline readiness entrypoints are supported.".into())
    }
}

/**
 * Keeps malformed-input diagnostics static and preserves the explicit not-ready exit code.
 */
fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
