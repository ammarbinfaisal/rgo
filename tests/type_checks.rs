use rgo::compile;

fn assert_compile_error(source: &str) {
    match compile(source) {
        Ok(_) => panic!("expected compile error for source:\n{source}"),
        Err(message) => assert!(
            !message.trim().is_empty(),
            "expected a non-empty compile diagnostic for source:\n{source}"
        ),
    }
}

#[test]
fn rejects_string_plus_int() {
    assert_compile_error(
        r#"package main

func main() {
    s := "go"
    n := 41
    _ = s + n
}
"#,
    );
}

#[test]
fn rejects_wrong_assignment_type() {
    assert_compile_error(
        r#"package main

func main() {
    var n int
    n = "not an int"
}
"#,
    );
}

#[test]
fn rejects_non_boolean_if_condition() {
    assert_compile_error(
        r#"package main

func main() {
    if "yes" {
    }
}
"#,
    );
}
