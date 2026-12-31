//! End-to-end regression tests for Go indexed assignments.

use rgo::{compile, run};

fn assert_go_output(source: &str, expected: &str) {
    let program = match compile(source) {
        Ok(program) => program,
        Err(message) => panic!("compile failed: {message}"),
    };
    match run(&program) {
        Ok(output) => assert_eq!(
            output.as_str(),
            expected,
            "unexpected output\n--- Go source ---\n{source}\n--- actual ---\n{output:?}\n--- expected ---\n{expected:?}"
        ),
        Err(message) => panic!("runtime failed: {message}\n--- Go source ---\n{source}"),
    }
}

#[test]
fn multi_assignment_saves_slice_header_before_write() {
    // Go evaluates slice headers used as index operands before performing
    // any assignments, so s[0] = 3 writes through the original `old` header.
    let source = r#"package main

import "fmt"

func main() {
	s := []int{1}
	old := s
	s, s[0] = []int{2}, 3
	fmt.Println(s[0], old[0])
}
"#;
    assert_go_output(source, "2 3\n");
}

#[test]
fn array_inc_add_and_swap_assignment() {
    let source = r#"package main

import "fmt"

func main() {
	a := [2]int{1, 2}
	a[0]++
	a[1] += 4
	a[0], a[1] = a[1], a[0]
	fmt.Println(a[0], a[1])
}
"#;
    assert_go_output(source, "6 2\n");
}
