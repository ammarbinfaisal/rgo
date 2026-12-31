use rgo::ir::{Function, Instr, Literal, Program};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

const HELLO_GO: &str = r#"package main

import "fmt"

func main() {
    fmt.Println("Hello, World!")
}
"#;

const INVALID_GO: &str = r#"package main

func main() {
    x :=
}
"#;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = env::temp_dir().join(format!(
            "rgo-cli-test-{}-{}-{}",
            std::process::id(),
            label,
            id
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn write(&self, name: &str, content: &str) -> PathBuf {
        let path = self.path(name);
        fs::write(&path, content).expect("write temp file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn rgo(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rgo"))
        .args(args)
        .output()
        .expect("run rgo binary")
}

fn path_str(path: &Path) -> &str {
    path.to_str().expect("temporary path is valid UTF-8")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn run_executes_go_source_and_prints_output() {
    let dir = TempDir::new("run-hello");
    let source = dir.write("main.go", HELLO_GO);

    let output = rgo(&["run", path_str(&source)]);

    assert!(
        output.status.success(),
        "rgo run failed: stderr={}",
        stderr(&output)
    );
    assert_eq!(stdout(&output), "Hello, World!\n");
    assert_eq!(stderr(&output), "");
}

#[test]
fn run_reports_compile_errors() {
    let dir = TempDir::new("run-invalid");
    let source = dir.write("bad.go", INVALID_GO);

    let output = rgo(&["run", path_str(&source)]);

    assert!(!output.status.success());
    assert!(!stderr(&output).trim().is_empty());
    assert_eq!(stdout(&output), "");
}

#[test]
fn run_missing_file_fails() {
    let dir = TempDir::new("run-missing");
    let missing = dir.path("does-not-exist.go");

    let output = rgo(&["run", path_str(&missing)]);

    assert!(!output.status.success());
    assert!(!stderr(&output).trim().is_empty());
}

#[test]
fn check_accepts_valid_source() {
    let dir = TempDir::new("check-valid");
    let source = dir.write("main.go", HELLO_GO);

    let output = rgo(&["check", path_str(&source)]);

    assert!(
        output.status.success(),
        "rgo check failed: stderr={}",
        stderr(&output)
    );
    assert_eq!(stdout(&output), "");
    assert_eq!(stderr(&output), "");
}

#[test]
fn check_rejects_invalid_source() {
    let dir = TempDir::new("check-invalid");
    let source = dir.write("bad.go", INVALID_GO);

    let output = rgo(&["check", path_str(&source)]);

    assert!(!output.status.success());
    assert!(!stderr(&output).trim().is_empty());
}

#[test]
fn build_writes_json_ir_that_exec_runs() {
    let dir = TempDir::new("build-exec");
    let source = dir.write("main.go", HELLO_GO);
    let artifact = dir.path("main.rgo");

    let build = rgo(&["build", path_str(&source), "-o", path_str(&artifact)]);

    assert!(
        build.status.success(),
        "rgo build failed: stderr={}",
        stderr(&build)
    );
    assert_eq!(stdout(&build), "");
    assert_eq!(stderr(&build), "");

    let json = fs::read_to_string(&artifact).expect("read built artifact");
    let program: Program = serde_json::from_str(&json).expect("artifact is valid JSON IR");
    assert!(
        !serde_json::to_string(&program)
            .expect("serialize parsed program")
            .is_empty()
    );

    let exec = rgo(&["exec", path_str(&artifact)]);

    assert!(
        exec.status.success(),
        "rgo exec failed: stderr={}",
        stderr(&exec)
    );
    assert_eq!(stdout(&exec), "Hello, World!\n");
    assert_eq!(stderr(&exec), "");
}

#[test]
fn build_accepts_output_option_before_source() {
    let dir = TempDir::new("build-order");
    let source = dir.write("main.go", HELLO_GO);
    let artifact = dir.path("main.rgo");

    let build = rgo(&["build", "-o", path_str(&artifact), path_str(&source)]);

    assert!(
        build.status.success(),
        "rgo build failed: stderr={}",
        stderr(&build)
    );
    assert!(artifact.is_file());
    let json = fs::read_to_string(&artifact).expect("read built artifact");
    let _: Program = serde_json::from_str(&json).expect("artifact is valid JSON IR");
}

#[test]
fn build_reports_compile_errors_and_does_not_write_output() {
    let dir = TempDir::new("build-invalid");
    let source = dir.write("bad.go", INVALID_GO);
    let artifact = dir.path("bad.rgo");

    let output = rgo(&["build", path_str(&source), "-o", path_str(&artifact)]);

    assert!(!output.status.success());
    assert!(!stderr(&output).trim().is_empty());
    assert!(!artifact.exists());
}

#[test]
fn build_requires_output_option() {
    let dir = TempDir::new("build-no-output");
    let source = dir.write("main.go", HELLO_GO);

    let output = rgo(&["build", path_str(&source)]);

    assert!(!output.status.success());
    assert!(stderr(&output).to_lowercase().contains("usage"));
}

#[test]
fn build_missing_source_fails() {
    let dir = TempDir::new("build-missing");
    let missing = dir.path("missing.go");
    let artifact = dir.path("out.rgo");

    let output = rgo(&["build", path_str(&missing), "-o", path_str(&artifact)]);

    assert!(!output.status.success());
    assert!(!stderr(&output).trim().is_empty());
    assert!(!artifact.exists());
}

#[test]
fn exec_reports_invalid_program_file() {
    let dir = TempDir::new("exec-invalid");
    let artifact = dir.write("bad.rgo", "{ not valid json");

    let output = rgo(&["exec", path_str(&artifact)]);

    assert!(!output.status.success());
    assert!(!stderr(&output).trim().is_empty());
    assert_eq!(stdout(&output), "");
}

#[test]
fn exec_missing_file_fails() {
    let dir = TempDir::new("exec-missing");
    let missing = dir.path("missing.rgo");

    let output = rgo(&["exec", path_str(&missing)]);

    assert!(!output.status.success());
    assert!(!stderr(&output).trim().is_empty());
}

#[test]
fn exec_reports_runtime_panic() {
    let dir = TempDir::new("exec-panic");
    let program = Program {
        functions: BTreeMap::from([(
            "main".to_string(),
            Function {
                params: Vec::new(),
                results: Vec::new(),
                code: vec![
                    Instr::Push(Literal::Int(1)),
                    Instr::Push(Literal::Int(0)),
                    Instr::Binary("/".to_string()),
                    Instr::Drop,
                    Instr::Return(0),
                ],
            },
        )]),
        init: Vec::new(),
    };
    let artifact = dir.write(
        "panic.rgo",
        &serde_json::to_string(&program).expect("serialize program"),
    );

    let output = rgo(&["exec", path_str(&artifact)]);

    assert!(!output.status.success());
    assert!(!stderr(&output).trim().is_empty());
}

#[test]
fn missing_command_fails_with_usage() {
    let output = rgo(&[]);

    assert!(!output.status.success());
    assert!(stderr(&output).to_lowercase().contains("usage"));
}

#[test]
fn unknown_command_fails_with_usage() {
    let output = rgo(&["frobnicate"]);

    assert!(!output.status.success());
    assert!(stderr(&output).to_lowercase().contains("usage"));
}

#[test]
fn subcommands_reject_missing_or_extra_arguments() {
    let dir = TempDir::new("arg-errors");
    let source = dir.write("main.go", HELLO_GO);

    for args in [
        vec!["run"],
        vec!["run", path_str(&source), "extra"],
        vec!["check"],
        vec!["check", path_str(&source), "extra"],
        vec!["exec"],
        vec!["exec", "one.rgo", "extra"],
        vec!["build"],
        vec!["build", "-o"],
    ] {
        let output = rgo(&args);
        assert!(
            !output.status.success(),
            "expected failure for args {args:?}"
        );
        assert!(
            stderr(&output).to_lowercase().contains("usage"),
            "expected usage for args {args:?}, stderr={}",
            stderr(&output)
        );
    }
}

#[test]
fn help_prints_usage() {
    let output = rgo(&["--help"]);

    assert!(output.status.success());
    assert!(stdout(&output).to_lowercase().contains("usage"));
}
