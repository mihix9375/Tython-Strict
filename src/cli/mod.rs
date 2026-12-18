//! Command-line interface for Tython (`check`, `build`, `run`, `lsp`).

mod _fs_run;
pub mod args;
pub mod commands;

use std::process::ExitCode;

use args::{parse_args, CliCommand, ParseOutcome};
use commands::{cmd_build, cmd_check, cmd_lsp, cmd_run};

/// Execute the Tython CLI with an explicit argument slice (excluding argv[0]).
pub fn run_with_args(args: &[String]) -> i32
{
    match parse_args(args)
    {
        ParseOutcome::Help(text) => { println!("{text}"); 0 }
        ParseOutcome::Error(err) => { eprintln!("{err}"); 2 }
        ParseOutcome::Command(CliCommand::Check { paths }) => cmd_check(&paths),
        ParseOutcome::Command(CliCommand::Build { paths, out_dir, emit_pyi, standalone_runtime }) =>
        {
            cmd_build(&paths, out_dir.as_deref(), emit_pyi, standalone_runtime)
        }
        ParseOutcome::Command(CliCommand::Run { file, trailing }) => cmd_run(&file, &trailing),
        ParseOutcome::Command(CliCommand::Lsp { .. }) => cmd_lsp(),
    }
}

/// CLI entry point invoked by `tython` and `tython-strict` binaries.
pub fn run() -> ExitCode
{
    let args: Vec<String> = std::env::args().skip(1).collect();
    let byte = u8::try_from(run_with_args(&args)).unwrap_or(1);
    ExitCode::from(byte)
}
