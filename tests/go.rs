//! Official Go tests vendored from $(go env GOROOT)/test, plus a small
//! directive-driven harness. Set RGO_TEST_TREE to a directory (or a single
//! .go file) to opt in to additional // run and // errorcheck tests.

use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Run,
    ErrorCheck,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ErrorExpectation {
    line: usize,
    pattern: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TestFile {
    path: PathBuf,
    mode: Mode,
    expected_out: Option<String>,
    errors: Vec<ErrorExpectation>,
}

fn suite_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/go")
        .join(rel)
}

fn parse_mode(source: &str) -> Option<Mode> {
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("package ") {
            break;
        }
        let Some(rest) = trimmed.strip_prefix("//") else {
            continue;
        };
        match rest.trim_start().split_whitespace().next() {
            Some("run") => return Some(Mode::Run),
            Some("errorcheck") => return Some(Mode::ErrorCheck),
            _ => {}
        }
    }
    None
}

fn parse_quoted_pattern(rest: &str) -> String {
    let rest = rest.trim_start();
    let Some(mut chars) = rest.strip_prefix('"').map(|s| s.chars()) else {
        return rest.trim_end().to_string();
    };
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => break,
            },
            c => out.push(c),
        }
    }
    out
}

fn parse_error_expectations(source: &str) -> Vec<ErrorExpectation> {
    let mut expected = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let mut search_from = 0;
        while let Some(offset) = line[search_from..].find("// ERROR") {
            let start = search_from + offset;
            let after = start + "// ERROR".len();
            if line[after..].starts_with(|c: char| c.is_alphanumeric() || c == '_') {
                search_from = after;
                continue;
            }
            let pattern = parse_quoted_pattern(&line[after..]);
            expected.push(ErrorExpectation {
                line: index + 1,
                pattern,
            });
            search_from = after;
        }
    }
    expected
}

static LINE_WORD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bline\s*[:#]?\s*(\d+)\b").unwrap());
static PREFIX_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[^:\s]+\.go:)?(\d+)(?::\d+)?:").unwrap());
static PREFIX_TRIM_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:line\s*[:#]?\s*\d+\s*[:\-]?\s*|(?:[^:\s]+\.go:)?\d+(?::\d+)?:\s*)")
        .unwrap()
});

fn error_line_numbers(line: &str) -> Vec<usize> {
    let mut numbers: Vec<usize> = LINE_WORD_RE
        .captures_iter(line)
        .filter_map(|c| c[1].parse().ok())
        .collect();
    if let Some(c) = PREFIX_LINE_RE.captures(line) {
        if let Ok(n) = c[1].parse() {
            numbers.push(n);
        }
    }
    numbers
}

fn error_message_tail(line: &str) -> &str {
    match PREFIX_TRIM_RE.find(line) {
        Some(m) => &line[m.end()..],
        None => line,
    }
}

fn check_error_messages(error: &str, expected: &[ErrorExpectation]) -> Result<(), String> {
    let mut failures = Vec::new();
    for exp in expected {
        let re = Regex::new(&exp.pattern).map_err(|e| {
            format!(
                "line {}: invalid ERROR regex {:?}: {e}",
                exp.line, exp.pattern
            )
        })?;
        let matched = error.lines().any(|err_line| {
            error_line_numbers(err_line).contains(&exp.line)
                && (re.is_match(err_line) || re.is_match(error_message_tail(err_line)))
        });
        if !matched {
            failures.push(format!(
                "line {}: expected error matching {:?}",
                exp.line, exp.pattern
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "errorcheck mismatch:\n{}\ncompile error was:\n{}",
            failures.join("\n"),
            error
        ))
    }
}

fn compare_output(expected: &str, actual: &str) -> Result<(), String> {
    if expected == actual {
        Ok(())
    } else {
        Err(format!(
            "output mismatch\nexpected: {expected:?}\nactual:   {actual:?}"
        ))
    }
}

fn load_test(path: &Path) -> Result<TestFile, String> {
    let source = fs::read_to_string(path)
        .map_err(|e| format!("{}: cannot read Go source: {e}", path.display()))?;
    let mode = parse_mode(&source)
        .ok_or_else(|| format!("{}: missing // run or // errorcheck directive", path.display()))?;
    let out_path = path.with_extension("out");
    let expected_out = if mode == Mode::Run && out_path.exists() {
        Some(
            fs::read_to_string(&out_path)
                .map_err(|e| format!("{}: cannot read expected output: {e}", out_path.display()))?,
        )
    } else {
        None
    };
    let errors = if mode == Mode::ErrorCheck {
        parse_error_expectations(&source)
    } else {
        Vec::new()
    };
    Ok(TestFile {
        path: path.to_path_buf(),
        mode,
        expected_out,
        errors,
    })
}

fn execute_test(test: &TestFile) -> Result<(), String> {
    let source = fs::read_to_string(&test.path)
        .map_err(|e| format!("{}: cannot read Go source: {e}", test.path.display()))?;
    match test.mode {
        Mode::Run => {
            let program = rgo::compile(&source)
                .map_err(|e| format!("{}: compile failed: {e}", test.path.display()))?;
            let actual = rgo::run(&program)
                .map_err(|e| format!("{}: runtime failed: {e}", test.path.display()))?;
            compare_output(test.expected_out.as_deref().unwrap_or(""), &actual)
                .map_err(|e| format!("{}: {e}", test.path.display()))
        }
        Mode::ErrorCheck => match rgo::compile(&source) {
            Ok(_) => Err(format!(
                "{}: expected compile error, but compilation succeeded",
                test.path.display()
            )),
            Err(err) => check_error_messages(&err, &test.errors)
                .map_err(|e| format!("{}: {e}", test.path.display())),
        },
    }
}

fn run_suite_file(rel: &str) {
    let path = suite_path(rel);
    let test = load_test(&path).unwrap_or_else(|e| panic!("{e}"));
    if let Err(e) = execute_test(&test) {
        panic!("{e}");
    }
}

fn collect_tests(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(".dir") || name.starts_with('.') {
                continue;
            }
            collect_tests(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "go") {
            if let Ok(source) = fs::read_to_string(&path) {
                if parse_mode(&source).is_some() {
                    out.push(path);
                }
            }
        }
    }
    Ok(())
}

fn discover_tests(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    if root.is_file() {
        let source = fs::read_to_string(root).map_err(|e| format!("{}: {e}", root.display()))?;
        if parse_mode(&source).is_some() {
            found.push(root.to_path_buf());
        }
    } else if root.is_dir() {
        collect_tests(root, &mut found)?;
    } else {
        return Err(format!("{}: test tree does not exist", root.display()));
    }
    found.sort();
    Ok(found)
}

macro_rules! vendored_tests {
    ($($name:ident => $path:literal),+ $(,)?) => {
        $(
            #[test]
            fn $name() {
                run_suite_file($path);
            }
        )+
    };
}

vendored_tests! {
    helloworld => "helloworld.go",
    int_lit => "int_lit.go",
    char_lit => "char_lit.go",
    printbig => "printbig.go",
    decl => "decl.go",
    func6 => "func6.go",
    func7 => "func7.go",
    closure1 => "closure1.go",
    simassign => "simassign.go",
    if_stmt => "if.go",
    turing => "turing.go",
    varinit => "varinit.go",
    bug028 => "fixedbugs/bug028.go",
}

#[test]
fn external_test_tree() {
    let Some(root) = std::env::var_os("RGO_TEST_TREE") else {
        return;
    };
    if root.is_empty() {
        return;
    }
    let root = PathBuf::from(root);
    let files = discover_tests(&root)
        .unwrap_or_else(|e| panic!("RGO_TEST_TREE {}: {e}", root.display()));
    let mut failures = Vec::new();
    for path in &files {
        let result = load_test(path).and_then(|test| execute_test(&test));
        if let Err(e) = result {
            failures.push(e);
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} external Go tests failed:\n\n{}",
        failures.len(),
        files.len(),
        failures.join("\n\n")
    );
}

#[cfg(test)]
mod harness_tests {
    use super::*;

    #[test]
    fn parses_directives() {
        assert_eq!(parse_mode("// run\n\npackage main\n"), Some(Mode::Run));
        assert_eq!(
            parse_mode("// errorcheck -0 -m\npackage main\n"),
            Some(Mode::ErrorCheck)
        );
        assert_eq!(parse_mode("// rundir\npackage main\n"), None);
        assert_eq!(parse_mode("// errorcheckdir\npackage main\n"), None);
        assert_eq!(parse_mode("package main\n// run\n"), None);
    }

    #[test]
    fn parses_error_expectations() {
        let source = "package main\nfunc f() {\n\tx := y // ERROR \"undefined: y\"\n\tz := 1 // ERROR `bad`\n}\n";
        assert_eq!(
            parse_error_expectations(source),
            vec![
                ErrorExpectation {
                    line: 3,
                    pattern: "undefined: y".to_string(),
                },
                ErrorExpectation {
                    line: 4,
                    pattern: "`bad`".to_string(),
                },
            ]
        );
    }

    #[test]
    fn checks_errors_at_matching_line() {
        let expected = vec![ErrorExpectation {
            line: 4,
            pattern: "^undefined: y$".to_string(),
        }];
        assert!(check_error_messages("line 4: undefined: y", &expected).is_ok());
        assert!(check_error_messages("main.go:4:5: undefined: y", &expected).is_ok());
        assert!(check_error_messages("4: undefined: y", &expected).is_ok());
        assert!(check_error_messages("line 5: undefined: y", &expected).is_err());
        assert!(check_error_messages("line 4: undefined: z", &expected).is_err());
    }

    #[test]
    fn compares_output_exactly() {
        assert!(compare_output("hello\n", "hello\n").is_ok());
        assert!(compare_output("hello\n", "hello").is_err());
        assert!(compare_output("", "").is_ok());
    }

    #[test]
    fn discovers_supported_tests_recursively() {
        let root = std::env::temp_dir().join(format!(
            "rgo_go_suite_discovery_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.go"), "// run\npackage main\n").unwrap();
        fs::write(root.join("sub/b.go"), "// errorcheck\npackage main\n").unwrap();
        fs::write(root.join("sub/c.go"), "// rundir\npackage main\n").unwrap();
        fs::write(root.join("sub/d.txt"), "// run\n").unwrap();
        let found = discover_tests(&root).unwrap();
        assert_eq!(found, vec![root.join("a.go"), root.join("sub/b.go")]);
        let _ = fs::remove_dir_all(&root);
    }
}
