//! Pure-std command-line argument parser for the Tython CLI.

use crate::diagnostics::DiagFormat;

const TOP_HELP: &str = "\
usage: tython [-h] {check,build,run,lsp} ...

Tython typed transpiler CLI

commands:
  check   Type-check .typy files or directories
  build   Transpile .typy files to .py (and optionally .pyi)
  run     Check, transpile, and run a .typy script
  lsp     Start the Tython Language Server (LSP) over stdio

options:
  -h, --help  Show this help message and exit";

const CHECK_HELP: &str = "\
usage: tython check [-h] [--format {pretty,short}] paths [paths ...]
options:
  -h, --help               Show this help message and exit
  --format {pretty,short}  Diagnostic output format (default: pretty)";

const BUILD_HELP: &str = "\
usage: tython build [-h] [--format {pretty,short}] [-o OUT_DIR] [--emit-pyi] [--no-standalone-runtime] [-f] paths [paths ...]
options:
  -h, --help                Show this help message and exit
  --format {pretty,short}   Diagnostic output format (default: pretty)
  -o, --out-dir OUT_DIR     Output directory
  --emit-pyi                Also emit .pyi stub files
  --no-standalone-runtime   Emit tython_runtime.py and import _tython_check
  -f, --force               Overwrite existing non-generated files";

const RUN_HELP: &str = "\
usage: tython run [-h] [--format {pretty,short}] file ...
options:
  -h, --help               Show this help message and exit
  --format {pretty,short}  Diagnostic output format (default: pretty)";

const LSP_HELP: &str = "\
usage: tython lsp [-h] [--stdio]
options:
  -h, --help  Show this help message and exit
  --stdio     Communicate over standard input/output (default)";

/// Parsed CLI subcommand and its validated options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand
{
    Check { paths: Vec<String>, format: DiagFormat },
    Build { paths: Vec<String>, out_dir: Option<String>, emit_pyi: bool, standalone_runtime: bool, force: bool, format: DiagFormat },
    Run { file: String, trailing: Vec<String>, format: DiagFormat },
    Lsp { stdio: bool },
}

/// Result of parsing CLI arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseOutcome
{
    Command(CliCommand),
    Help(String),
    Error(String),
}

fn err_msg(msg: &str, help: &str) -> ParseOutcome { ParseOutcome::Error(format!("error: {msg}\n\n{help}")) }

fn parse_format_val(val: &str, help: &str) -> Result<DiagFormat, ParseOutcome>
{
    match val
    {
        "pretty" => Ok(DiagFormat::Pretty),
        "short" => Ok(DiagFormat::Short),
        _ => Err(err_msg(&format!("invalid --format value '{val}' (expected 'pretty' or 'short')"), help)),
    }
}

fn try_parse_format(args: &[String], i: usize, help: &str) -> Option<Result<(DiagFormat, usize), ParseOutcome>>
{
    let arg = &args[i];
    if arg == "--format"
    {
        let Some(val) = args.get(i + 1) else { return Some(Err(err_msg("'--format' requires a value ('pretty' or 'short')", help))); };
        return Some(parse_format_val(val, help).map(|f| (f, 2)));
    }
    if let Some(val) = arg.strip_prefix("--format=") { return Some(parse_format_val(val, help).map(|f| (f, 1))); }
    None
}

/// Parse CLI arguments (excluding program name) into a `ParseOutcome`.
pub fn parse_args(args: &[String]) -> ParseOutcome
{
    let Some(first) = args.first() else { return err_msg("a subcommand is required", TOP_HELP); };
    if first == "-h" || first == "--help" { return ParseOutcome::Help(TOP_HELP.to_string()); }
    if first.starts_with('-') { return err_msg(&format!("unrecognized option '{first}'"), TOP_HELP); }
    let rest = &args[1..];
    match first.as_str() { "check" => parse_check(rest), "build" => parse_build(rest), "run" => parse_run(rest), "lsp" => parse_lsp(rest), other => err_msg(&format!("unknown subcommand '{other}'"), TOP_HELP) }
}

fn parse_check(args: &[String]) -> ParseOutcome
{
    let (mut paths, mut format, mut after_sep, mut i) = (Vec::new(), DiagFormat::Pretty, false, 0);
    while i < args.len()
    {
        let arg = &args[i];
        if !after_sep
        {
            if arg == "-h" || arg == "--help" { return ParseOutcome::Help(CHECK_HELP.to_string()); }
            if arg == "--" { after_sep = true; i += 1; continue; }
            if let Some(r) = try_parse_format(args, i, CHECK_HELP) { match r { Ok((f, step)) => { format = f; i += step; continue; } Err(e) => return e } }
            if arg.starts_with('-') { return err_msg(&format!("unrecognized option '{arg}'"), CHECK_HELP); }
        }
        paths.push(arg.clone());
        i += 1;
    }
    if paths.is_empty() { return err_msg("missing required paths", CHECK_HELP); }
    ParseOutcome::Command(CliCommand::Check { paths, format })
}

fn parse_build(args: &[String]) -> ParseOutcome
{
    let (mut paths, mut out_dir, mut format) = (Vec::new(), None, DiagFormat::Pretty);
    let (mut emit_pyi, mut standalone_runtime, mut force) = (false, true, false);
    let (mut after_sep, mut i) = (false, 0);
    while i < args.len()
    {
        let arg = &args[i];
        if !after_sep
        {
            if arg == "-h" || arg == "--help" { return ParseOutcome::Help(BUILD_HELP.to_string()); }
            if arg == "--" { after_sep = true; i += 1; continue; }
            if let Some(r) = try_parse_format(args, i, BUILD_HELP) { match r { Ok((f, step)) => { format = f; i += step; continue; } Err(e) => return e } }
            if arg == "-o" || arg == "--out-dir"
            {
                let Some(val) = args.get(i + 1) else { return err_msg(&format!("'{arg}' requires a directory"), BUILD_HELP); };
                out_dir = Some(val.clone()); i += 2; continue;
            }
            if let Some(val) = arg.strip_prefix("--out-dir=").or_else(|| arg.strip_prefix("-o="))
            {
                if val.is_empty() { return err_msg(&format!("'{arg}' requires a directory"), BUILD_HELP); }
                out_dir = Some(val.to_string()); i += 1; continue;
            }
            if arg == "--emit-pyi" { emit_pyi = true; i += 1; continue; }
            if arg == "--no-standalone-runtime" { standalone_runtime = false; i += 1; continue; }
            if arg == "-f" || arg == "--force" { force = true; i += 1; continue; }
            if arg.starts_with('-') { return err_msg(&format!("unrecognized option '{arg}'"), BUILD_HELP); }
        }
        paths.push(arg.clone());
        i += 1;
    }
    if paths.is_empty() { return err_msg("missing required paths", BUILD_HELP); }
    ParseOutcome::Command(CliCommand::Build { paths, out_dir, emit_pyi, standalone_runtime, force, format })
}

fn parse_run(args: &[String]) -> ParseOutcome
{
    let (mut format, mut after_sep, mut i) = (DiagFormat::Pretty, false, 0);
    while i < args.len()
    {
        let arg = &args[i];
        if !after_sep
        {
            if arg == "-h" || arg == "--help" { return ParseOutcome::Help(RUN_HELP.to_string()); }
            if arg == "--" { after_sep = true; i += 1; continue; }
            if let Some(r) = try_parse_format(args, i, RUN_HELP) { match r { Ok((f, step)) => { format = f; i += step; continue; } Err(e) => return e } }
            if arg.starts_with('-') { return err_msg(&format!("unrecognized option '{arg}'"), RUN_HELP); }
        }
        return ParseOutcome::Command(CliCommand::Run { file: arg.clone(), trailing: args[i + 1..].to_vec(), format });
    }
    err_msg("missing required file", RUN_HELP)
}

fn parse_lsp(args: &[String]) -> ParseOutcome
{
    let mut stdio = true;
    for arg in args
    {
        if arg == "-h" || arg == "--help" { return ParseOutcome::Help(LSP_HELP.to_string()); }
        if arg == "--stdio" { stdio = true; continue; }
        return err_msg(&format!("unrecognized argument '{arg}'"), LSP_HELP);
    }
    ParseOutcome::Command(CliCommand::Lsp { stdio })
}
