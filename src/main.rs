use rgo::ir::Program;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::process::ExitCode;

const USAGE: &str = "\
Usage:
  rgo run <source.go>
  rgo build <source.go> -o <output.rgo>
  rgo exec <program.rgo>
  rgo check <source.go>
  rgo --help";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            let mut stderr = io::stderr().lock();
            let _ = writeln!(stderr, "error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn dispatch(args: &[String]) -> Result<(), String> {
    let Some(command) = args.first().map(String::as_str) else {
        return Err(usage_error("missing command"));
    };
    let rest = &args[1..];

    match command {
        "-h" | "--help" | "help" => {
            if rest.is_empty() {
                write_stdout(&format!("{USAGE}\n"))
            } else {
                Err(usage_error("unexpected arguments after help option"))
            }
        }
        "run" => cmd_run(rest),
        "check" => cmd_check(rest),
        "build" => cmd_build(rest),
        "exec" => cmd_exec(rest),
        other => Err(usage_error(&format!("unknown command '{other}'"))),
    }
}

fn cmd_run(args: &[String]) -> Result<(), String> {
    let path = single_arg(args, "run")?;
    let source = read_file(path)?;
    let program = rgo::compile(&source).map_err(|error| format!("compile error: {error}"))?;
    let output = rgo::run(&program).map_err(|error| format!("runtime error: {error}"))?;
    write_stdout(&output)
}

fn cmd_check(args: &[String]) -> Result<(), String> {
    let path = single_arg(args, "check")?;
    let source = read_file(path)?;
    rgo::compile(&source).map_err(|error| format!("compile error: {error}"))?;
    Ok(())
}

fn cmd_build(args: &[String]) -> Result<(), String> {
    let mut source: Option<&str> = None;
    let mut output: Option<&str> = None;
    let mut index = 0;

    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "-o" {
            if output.is_some() {
                return Err(usage_error("duplicate -o option"));
            }
            index += 1;
            let Some(path) = args.get(index).map(String::as_str) else {
                return Err(usage_error("option -o requires an output path"));
            };
            output = Some(path);
        } else if arg.starts_with('-') {
            return Err(usage_error(&format!("unknown option '{arg}'")));
        } else if source.is_some() {
            return Err(usage_error("unexpected extra source file"));
        } else {
            source = Some(arg);
        }
        index += 1;
    }

    let source = source.ok_or_else(|| usage_error("missing source file"))?;
    let output = output.ok_or_else(|| usage_error("missing -o <output> option"))?;

    let source_text = read_file(source)?;
    let program = rgo::compile(&source_text).map_err(|error| format!("compile error: {error}"))?;
    let mut json = serde_json::to_string_pretty(&program)
        .map_err(|error| format!("failed to serialize program: {error}"))?;
    json.push('\n');
    fs::write(output, json).map_err(|error| format!("failed to write '{output}': {error}"))
}

fn cmd_exec(args: &[String]) -> Result<(), String> {
    let path = single_arg(args, "exec")?;
    let text = read_file(path)?;
    let program: Program = serde_json::from_str(&text)
        .map_err(|error| format!("failed to parse program '{path}': {error}"))?;
    let output = rgo::run(&program).map_err(|error| format!("runtime error: {error}"))?;
    write_stdout(&output)
}

fn single_arg<'a>(args: &'a [String], command: &str) -> Result<&'a str, String> {
    match args {
        [arg] => Ok(arg.as_str()),
        [] => Err(usage_error(&format!("missing argument for '{command}'"))),
        _ => Err(usage_error(&format!(
            "unexpected extra arguments for '{command}'"
        ))),
    }
}

fn read_file(path: &str) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("failed to read '{path}': {error}"))
}

fn write_stdout(text: &str) -> Result<(), String> {
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
        .map_err(|error| format!("failed to write output: {error}"))
}

fn usage_error(message: &str) -> String {
    format!("{message}\n\n{USAGE}")
}
