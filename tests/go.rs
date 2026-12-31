//! Official Go tests vendored from $(go env GOROOT)/test, plus a small
//! directive-driven harness. Set RGO_TEST_TREE to a directory (or a single
//! .go file) and run with --ignored to opt in to additional // run, // compile,
//! and bare // errorcheck tests. Unsupported directives and flags fail clearly.

use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Run,
    Compile,
    ErrorCheck,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Directive {
    mode: Mode,
    flags: Vec<String>,
}

const UNSUPPORTED_DIRECTIVES: &[&str] = &[
    "rundir",
    "errorcheckdir",
    "runoutput",
    "build",
    "builddir",
    "asmcheck",
    "asmcheckdir",
    "cgo",
    "nasc",
    "prof",
    "linkshared",
    "stdout",
    "stderr",
    "exitstatus",
    "env",
    "ignore",
    "skip",
];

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

fn parse_directive(source: &str) -> Result<Option<Directive>, String> {
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("package ") {
            break;
        }
        let Some(rest) = trimmed.strip_prefix("//") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let Some(head) = parts.next() else {
            continue;
        };
        let mode = match head {
            "run" => Mode::Run,
            "compile" => Mode::Compile,
            "errorcheck" => Mode::ErrorCheck,
            _ if UNSUPPORTED_DIRECTIVES.contains(&head) => {
                return Err(format!("unsupported test directive // {head}"));
            }
            _ => continue,
        };
        return Ok(Some(Directive {
            mode,
            flags: parts.map(str::to_owned).collect(),
        }));
    }
    Ok(None)
}

fn parse_mode(source: &str) -> Option<Mode> {
    parse_directive(source).ok().flatten().map(|d| d.mode)
}

fn parse_quoted_patterns(rest: &str) -> Vec<String> {
    let rest = rest.trim_start();
    if !rest.starts_with('"') {
        return vec![rest.trim_end().to_string()];
    }
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;
    let mut patterns = Vec::new();
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if chars[i] != '"' {
            break;
        }
        i += 1;
        let mut out = String::new();
        while i < chars.len() {
            let c = chars[i];
            i += 1;
            match c {
                '"' => break,
                '\\' => {
                    if i == chars.len() {
                        break;
                    }
                    let escaped = chars[i];
                    i += 1;
                    match escaped {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        other => {
                            out.push('\\');
                            out.push(other);
                        }
                    }
                }
                c => out.push(c),
            }
        }
        patterns.push(out);
    }
    if patterns.is_empty() {
        vec![rest.trim_end().to_string()]
    } else {
        patterns
    }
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
            for pattern in parse_quoted_patterns(&line[after..]) {
                expected.push(ErrorExpectation {
                    line: index + 1,
                    pattern,
                });
            }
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
    if let Some(c) = PREFIX_LINE_RE.captures(line)
        && let Ok(n) = c[1].parse()
    {
        numbers.push(n);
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
    if expected.is_empty() {
        return Err(format!(
            "errorcheck has no // ERROR expectations; refusing to accept an arbitrary compile error:\n{error}"
        ));
    }
    let regexes: Vec<Regex> = expected
        .iter()
        .map(|exp| {
            Regex::new(&exp.pattern).map_err(|e| {
                format!(
                    "line {}: invalid ERROR regex {:?}: {e}",
                    exp.line, exp.pattern
                )
            })
        })
        .collect::<Result<_, _>>()?;
    let diagnostics: Vec<&str> = error
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let matches: Vec<Vec<usize>> = expected
        .iter()
        .zip(&regexes)
        .map(|(exp, re)| {
            diagnostics
                .iter()
                .enumerate()
                .filter(|(_, diag)| {
                    error_line_numbers(diag).contains(&exp.line)
                        && (re.is_match(diag) || re.is_match(error_message_tail(diag)))
                })
                .map(|(index, _)| index)
                .collect()
        })
        .collect();
    let mut assigned_to: Vec<Option<usize>> = vec![None; diagnostics.len()];
    let mut matched_expectations = vec![false; expected.len()];
    fn augment(
        exp: usize,
        matches: &[Vec<usize>],
        assigned_to: &mut [Option<usize>],
        seen: &mut [bool],
    ) -> bool {
        for &diag in &matches[exp] {
            if seen[diag] {
                continue;
            }
            seen[diag] = true;
            let available = match assigned_to[diag] {
                None => true,
                Some(other) => augment(other, matches, assigned_to, seen),
            };
            if available {
                assigned_to[diag] = Some(exp);
                return true;
            }
        }
        false
    }
    for (exp, matched) in matched_expectations.iter_mut().enumerate() {
        let mut seen = vec![false; diagnostics.len()];
        if augment(exp, &matches, &mut assigned_to, &mut seen) {
            *matched = true;
        }
    }
    let mut failures = Vec::new();
    for (exp, matched) in expected.iter().zip(&matched_expectations) {
        if !matched {
            failures.push(format!(
                "line {}: expected error matching {:?}",
                exp.line, exp.pattern
            ));
        }
    }
    let mut matched_diagnostics = vec![false; diagnostics.len()];
    for diag in assigned_to.into_iter().flatten() {
        matched_diagnostics[diag] = true;
    }
    for (diag, matched) in diagnostics.iter().zip(&matched_diagnostics) {
        if !matched {
            failures.push(format!("unmatched diagnostic: {diag}"));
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
    let directive = parse_directive(&source)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .ok_or_else(|| {
            format!(
                "{}: missing supported // run, // compile, or // errorcheck directive",
                path.display()
            )
        })?;
    if !directive.flags.is_empty() {
        return Err(format!(
            "{}: unsupported directive flags: {}",
            path.display(),
            directive.flags.join(" ")
        ));
    }
    let mode = directive.mode;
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
    if mode == Mode::ErrorCheck && errors.is_empty() {
        return Err(format!(
            "{}: errorcheck test has no // ERROR expectations",
            path.display()
        ));
    }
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
        Mode::Compile => rgo::compile(&source)
            .map(|_| ())
            .map_err(|e| format!("{}: compile failed: {e}", test.path.display())),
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
            let source = fs::read_to_string(&path)
                .map_err(|e| format!("{}: cannot read Go source: {e}", path.display()))?;
            match parse_directive(&source) {
                Ok(Some(_)) => out.push(path),
                Ok(None) => {}
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
    }
    Ok(())
}

fn discover_tests(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    if root.is_file() {
        let source = fs::read_to_string(root).map_err(|e| format!("{}: {e}", root.display()))?;
        match parse_directive(&source).map_err(|e| format!("{}: {e}", root.display()))? {
            Some(_) => found.push(root.to_path_buf()),
            None => {
                return Err(format!(
                    "{}: missing supported // run, // compile, or // errorcheck directive",
                    root.display()
                ));
            }
        }
    } else if root.is_dir() {
        collect_tests(root, &mut found)?;
    } else {
        return Err(format!("{}: test tree does not exist", root.display()));
    }
    if found.is_empty() {
        return Err(format!(
            "{}: no supported // run, // compile, or // errorcheck tests found",
            root.display()
        ));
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
    func1 => "func1.go",
    func6 => "func6.go",
    func7 => "func7.go",
    closure1 => "closure1.go",
    simassign => "simassign.go",
    if_stmt => "if.go",
    turing => "turing.go",
    varinit => "varinit.go",
    bug028 => "fixedbugs/bug028.go",
    ken_divmod => "ken/divmod.go",
    ken_for => "ken/for.go",
    ken_litfun => "ken/litfun.go",
    ken_mfunc => "ken/mfunc.go",
    ken_robfor => "ken/robfor.go",
    ken_shift => "ken/shift.go",
    ken_simpfun => "ken/simpfun.go",
    ken_simpswitch => "ken/simpswitch.go",
    ken_simpvar => "ken/simpvar.go",
    ken_slicearray => "ken/slicearray.go",
    ken_sliceslice => "ken/sliceslice.go",
}

#[test]
#[ignore = "opt-in: set RGO_TEST_TREE and run with --ignored"]
fn external_test_tree() {
    let root = std::env::var_os("RGO_TEST_TREE")
        .unwrap_or_else(|| panic!("RGO_TEST_TREE is not set; set it and run with --ignored"));
    if root.is_empty() {
        panic!("RGO_TEST_TREE is empty; expected a Go test file or directory");
    }
    let root = PathBuf::from(root);
    let files =
        discover_tests(&root).unwrap_or_else(|e| panic!("RGO_TEST_TREE {}: {e}", root.display()));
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

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("rgo_go_suite_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn parses_directives() {
        assert_eq!(parse_mode("// run\n\npackage main\n"), Some(Mode::Run));
        assert_eq!(
            parse_mode("// compile\npackage main\n"),
            Some(Mode::Compile)
        );
        assert_eq!(
            parse_mode("// errorcheck -0 -m\npackage main\n"),
            Some(Mode::ErrorCheck)
        );
        assert_eq!(parse_mode("// rundir\npackage main\n"), None);
        assert_eq!(parse_mode("// errorcheckdir\npackage main\n"), None);
        assert_eq!(parse_mode("package main\n// run\n"), None);
        assert_eq!(
            parse_directive("// errorcheck -0 -m\npackage main\n"),
            Ok(Some(Directive {
                mode: Mode::ErrorCheck,
                flags: vec!["-0".to_string(), "-m".to_string()],
            }))
        );
        assert!(parse_directive("// rundir\npackage main\n").is_err());
    }

    #[test]
    fn parses_multiple_error_patterns() {
        let source = "package main\nfunc f() {\n\tx := y // ERROR \"undefined: y\"\n\tz := 1 // ERROR `bad`\n\tw := 2 // ERROR \"first\" \"second\"\n}\n";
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
                ErrorExpectation {
                    line: 5,
                    pattern: "first".to_string(),
                },
                ErrorExpectation {
                    line: 5,
                    pattern: "second".to_string(),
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
    fn reports_unmatched_expectations_and_diagnostics() {
        let expected = vec![ErrorExpectation {
            line: 4,
            pattern: "^undefined: y$".to_string(),
        }];
        let err =
            check_error_messages("line 4: undefined: y\nline 5: stray", &expected).unwrap_err();
        assert!(err.contains("unmatched diagnostic: line 5: stray"));
        assert!(check_error_messages("line 4: stray", &expected).is_err());
        let err = check_error_messages("arbitrary compile error", &[]).unwrap_err();
        assert!(err.contains("no // ERROR expectations"));
    }

    #[test]
    fn does_not_count_one_diagnostic_twice() {
        let duplicate = vec![
            ErrorExpectation {
                line: 4,
                pattern: "^undefined: y$".to_string(),
            },
            ErrorExpectation {
                line: 4,
                pattern: "undefined".to_string(),
            },
        ];
        assert!(check_error_messages("line 4: undefined: y", &duplicate).is_err());
        assert!(
            check_error_messages("line 4: undefined: y\nline 4: undefined: y", &duplicate).is_ok()
        );
        let two_patterns = vec![
            ErrorExpectation {
                line: 7,
                pattern: "foo".to_string(),
            },
            ErrorExpectation {
                line: 7,
                pattern: "bar".to_string(),
            },
        ];
        assert!(check_error_messages("line 7: foo bar", &two_patterns).is_err());
        assert!(check_error_messages("line 7: foo\nline 7: bar", &two_patterns).is_ok());
    }

    #[test]
    fn compares_output_exactly() {
        assert!(compare_output("hello\n", "hello\n").is_ok());
        assert!(compare_output("hello\n", "hello").is_err());
        assert!(compare_output("", "").is_ok());
    }

    #[test]
    fn discovers_supported_tests_recursively() {
        let root = temp_root("discovery");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.go"), "// run\npackage main\n").unwrap();
        fs::write(root.join("sub/b.go"), "// errorcheck\npackage main\n").unwrap();
        fs::write(root.join("sub/c.go"), "// compile\npackage main\n").unwrap();
        fs::write(root.join("sub/d.go"), "// helper only\npackage main\n").unwrap();
        fs::write(root.join("sub/e.txt"), "// run\n").unwrap();
        let found = discover_tests(&root).unwrap();
        assert_eq!(
            found,
            vec![
                root.join("a.go"),
                root.join("sub/b.go"),
                root.join("sub/c.go")
            ]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_empty_and_unsupported_external_requests() {
        let empty = temp_root("empty");
        let err = discover_tests(&empty).unwrap_err();
        assert!(err.contains("no supported"), "{err}");
        let _ = fs::remove_dir_all(&empty);

        let root = temp_root("unsupported");
        fs::write(root.join("x.go"), "// rundir\npackage main\n").unwrap();
        let err = discover_tests(&root).unwrap_err();
        assert!(err.contains("unsupported test directive"), "{err}");
        let err = discover_tests(&root.join("x.go")).unwrap_err();
        assert!(err.contains("unsupported test directive"), "{err}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn load_supports_compile_and_rejects_unsupported_flags() {
        let root = temp_root("load");
        let compile_path = root.join("ok.go");
        fs::write(&compile_path, "// compile\npackage main\nfunc main( {\n").unwrap();
        let test = load_test(&compile_path).unwrap();
        assert_eq!(test.mode, Mode::Compile);
        assert!(test.expected_out.is_none());
        assert!(test.errors.is_empty());
        let err = execute_test(&test).unwrap_err();
        assert!(err.contains("compile failed"), "{err}");

        let flagged = root.join("flagged.go");
        fs::write(&flagged, "// run -race\npackage main\n").unwrap();
        let err = load_test(&flagged).unwrap_err();
        assert!(err.contains("unsupported directive flags"), "{err}");
        assert!(err.contains("-race"), "{err}");

        let no_expectations = root.join("no_expectations.go");
        fs::write(&no_expectations, "// errorcheck\npackage main\n").unwrap();
        let err = load_test(&no_expectations).unwrap_err();
        assert!(err.contains("no // ERROR expectations"), "{err}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn func1_is_vendored_errorcheck_case() {
        let test = load_test(&suite_path("func1.go")).unwrap();
        assert_eq!(test.mode, Mode::ErrorCheck);
        assert_eq!(
            test.errors,
            vec![ErrorExpectation {
                line: 17,
                pattern: "duplicate argument a|definition|redeclared".to_string(),
            }]
        );
    }
}
