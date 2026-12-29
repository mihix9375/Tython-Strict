//! Command-line interface for Tython (`check`, `build`, `run`, `lsp`).

mod _build_plan;
pub(crate) mod _fs_run;
mod _run_pkg;
pub mod args;
pub mod commands;

use std::process::ExitCode;

use args::{parse_args, CliCommand, ParseOutcome};
use commands::{cmd_build, cmd_check, cmd_lsp, cmd_run};

fn dispatch_args(args: &[String]) -> i32
{
    match parse_args(args)
    {
        ParseOutcome::Help(text) => { println!("{text}"); 0 }
        ParseOutcome::Error(err) => { eprintln!("{err}"); 2 }
        ParseOutcome::Command(CliCommand::Check { paths, format }) => cmd_check(&paths, format),
        ParseOutcome::Command(CliCommand::Build { paths, out_dir, emit_pyi, standalone_runtime, force, format }) =>
        {
            cmd_build(&paths, out_dir.as_deref(), emit_pyi, standalone_runtime, force, format)
        }
        ParseOutcome::Command(CliCommand::Run { file, trailing, format }) => cmd_run(&file, &trailing, format),
        ParseOutcome::Command(CliCommand::Lsp { .. }) => cmd_lsp(),
    }
}

/// Execute the Tython CLI with an explicit argument slice (excluding argv[0]) on a 16 MiB stack.
pub fn run_with_args(args: &[String]) -> i32
{
    let owned = args.to_vec();
    match std::thread::Builder::new()
        .name("tython-cli".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || dispatch_args(&owned))
    {
        Ok(handle) => handle.join().unwrap_or(1),
        Err(_) => dispatch_args(args),
    }
}

/// CLI entry point invoked by `tython` and `tython-strict` binaries.
pub fn run() -> ExitCode
{
    let args: Vec<String> = std::env::args().skip(1).collect();
    let byte = u8::try_from(run_with_args(&args)).unwrap_or(1);
    ExitCode::from(byte)
}
