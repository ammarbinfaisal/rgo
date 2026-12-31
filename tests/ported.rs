//! Ported checks from the official Go compiler test suite.
//!
//! Each test is a compact, self-contained adaptation of an individual check
//! from `$(go env GOROOT)/test` (Go 1.26.2). The snippets are rewritten to
//! expose behavior through `fmt.Println` or through a compile diagnostic, and
//! are intentionally much smaller than their upstream fixtures; no upstream
//! test file is copied wholesale.
//!
//! Attribution and provenance: every test names its source file and checks.
//! Upstream Go tests are Copyright The Go Authors and are distributed under a
//! BSD-style license; see the LICENSE file included by the suite agent.

use rgo::{compile, run};

fn run_go(source: &str) -> String {
    let program = match compile(source) {
        Ok(program) => program,
        Err(message) => panic!("compile failed: {message}"),
    };
    match run(&program) {
        Ok(output) => output,
        Err(message) => panic!("runtime failed: {message}\n--- Go source ---\n{source}"),
    }
}

fn assert_go_output(source: &str, expected: &str) {
    let actual = run_go(source);
    assert_eq!(
        actual.as_str(),
        expected,
        "unexpected combined output\n--- Go source ---\n{source}\n--- actual ---\n{actual:?}\n--- expected ---\n{expected:?}"
    );
}

#[test]
fn const_integer_and_float_checks() {
    // Adapted from $GOROOT/test/const.go, "Test simple boolean and numeric
    // constants" (the ints and floats checks). Copyright 2009 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    // Adaptation: chuge is 1<<40 instead of 1<<100 so it stays within rgo's
    // i64 literal range while preserving the constant-folding checks.
    let source = r#"package main

import "fmt"

const (
	chuge   = 1 << 40
	chuge_1 = chuge - 1
	c1      = chuge >> 40
	c3div2  = 3 / 2
)

const (
	f0    = 0.0
	fm1   = -1.
	f3div2 = 3. / 2.
	f1e3  float64 = 1e3
)

func main() {
	fmt.Println(c1 == 1, chuge > chuge_1)
	fmt.Println(chuge_1+1 == chuge, c3div2 == 1)
	var i int = f0
	fmt.Println(i, fm1, f3div2, f1e3)
	fmt.Println(f0 == 0, f3div2 == 1.5, f1e3 == 1000)
}
"#;
    assert_go_output(
        source,
        "true true\ntrue true\n0 -1 1.5 1000\ntrue true true\n",
    );
}

#[test]
fn integer_division_and_modulus() {
    // Adapted from $GOROOT/test/ken/divmod.go, "Test integer division and
    // modulus" (the ideals and int checks for +5/-5 and +3/-3).
    // Copyright 2009 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    let source = r#"package main

import "fmt"

func main() {
	n1, n2 := 5, -5
	d1, d2 := 3, -3
	fmt.Println(n1/d1, n1%d1, n2/d1, n2%d1)
	fmt.Println(n1/d2, n1%d2, n2/d2, n2%d2)
}
"#;
    assert_go_output(source, "1 2 -1 -2\n-1 2 1 -2\n");
}

#[test]
fn shift_and_bitwise_expressions() {
    // Adapted from $GOROOT/test/ken/shift.go, "Test shift" (constant and
    // variable shift checks, including negative right shift), and
    // $GOROOT/test/codegen/bits.go (bitwise &, |, ^, &^ expressions).
    // Copyright 2009, 2018 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    let source = r#"package main

import "fmt"

func main() {
	x := 1234
	fmt.Println(x<<5, x>>5, (-1234)>>5, x<<2+1)
	fmt.Println(x&15, x|1, x^255, x&^1)
}
"#;
    assert_go_output(source, "39488 38 -39 4937\n2 1235 1069 1234\n");
}

#[test]
fn string_concatenation_len_compare() {
    // Adapted from $GOROOT/test/ken/string.go, "Test string operations
    // including printing" (raw string literals, concatenation, catequal,
    // comparison, and len checks). Copyright 2009 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    let source = r#"package main

import "fmt"

func main() {
	a := `abc`
	b := `xyz`
	c := a + b
	c += b
	fmt.Println(c, len(c))
	fmt.Println(a == `abc`, a != b, a < b, c == a+b+b)
}
"#;
    assert_go_output(source, "abcxyzxyz 9\ntrue true true true\n");
}

#[test]
fn functions_and_named_results() {
    // Adapted from $GOROOT/test/func.go, "Test simple functions" (checks
    // f3, f4, f7, and f9: parameters, multiple results, named results, naked
    // return, and int conversion). Copyright 2009 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    // Adaptation: float32 is written as float64 to match rgo's f64 numeric
    // representation.
    let source = r#"package main

import "fmt"

func f3(a, b int) int { return a + b }

func f4(a, b int, c float64) int { return (a+b)/2 + int(c) }

func f7(a int) (x int, y float64) { return 7, 7.0 }

func f9(a int) (i int, f float64) {
	i = 9
	f = 9.0
	return
}

func main() {
	fmt.Println(f3(1, 2), f4(0, 2, 3.0))
	r7, s7 := f7(1)
	r9, s9 := f9(1)
	fmt.Println(r7, int(s7), r9, int(s9))
}
"#;
    assert_go_output(source, "3 4\n7 7 9 9\n");
}

#[test]
fn recursive_factorial() {
    // Adapted from $GOROOT/test/peano.go, "Test that heavy recursion works"
    // (the factorial table check: 0! through 9!). Copyright 2009 The Go
    // Authors. Go BSD-style license; see LICENSE (included by the suite
    // agent).
    // Adaptation: recursion is over int instead of the pointer-based unary
    // Peano representation.
    let source = r#"package main

import "fmt"

func fact(n int) int {
	if n == 0 {
		return 1
	}
	return n * fact(n-1)
}

func main() {
	for i := 0; i <= 9; i++ {
		fmt.Println(i, fact(i))
	}
}
"#;
    assert_go_output(
        source,
        "0 1\n1 1\n2 2\n3 6\n4 24\n5 120\n6 720\n7 5040\n8 40320\n9 362880\n",
    );
}

#[test]
fn closure_accumulator() {
    // Adapted from $GOROOT/test/closure.go, "Test the behavior of closures"
    // (the accum accumulator generator, expected results 2, 4, 6, 9), and
    // $GOROOT/test/closure1.go (closure mutating a captured outer variable).
    // Copyright 2009, 2015 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    let source = r#"package main

import "fmt"

func accum(n int) func(int) int {
	return func(i int) int {
		n += i
		return n
	}
}

func main() {
	a := accum(0)
	b := accum(1)
	fmt.Println(a(2), b(3))
	fmt.Println(a(4), b(5))
	x := 10
	f := func() { x += 5 }
	f()
	fmt.Println(x)
}
"#;
    assert_go_output(source, "2 4\n6 9\n15\n");
}

#[test]
fn nested_closure_capture() {
    // Adapted from $GOROOT/test/closure.go, "Test the behavior of closures"
    // (f captures i and j, changes i, and its nested g observes both captured
    // variables after j is updated). Copyright 2009 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    let source = r#"package main

import "fmt"

func main() {
	i, j := 1, 2
	f := func() int {
		i = 4
		g := func() int {
			return i + j
		}
		return g()
	}
	j = 5
	r := f()
	fmt.Println(r, i)
}
"#;
    assert_go_output(source, "9 4\n");
}

#[test]
fn slice_make_append_len_cap() {
    // Adapted from $GOROOT/test/append.go, "Semi-exhaustive test for the
    // append predeclared function" (append of multiple elements and append
    // onto a make-created zeroed slice, cf. "int16 f", "make e", "make f").
    // Copyright 2010 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    // Adaptation: element type is int rather than int16.
    let source = r#"package main

import "fmt"

func main() {
	s := []int{0, 1, 2}
	s = append(s, 3, 4)
	fmt.Println(len(s), s[0], s[1], s[2], s[3], s[4])

	m := make([]int, 2, 5)
	m[1] = 7
	m = append(m, 9)
	fmt.Println(m[0], m[1], m[2], len(m), cap(m))
}
"#;
    assert_go_output(source, "5 0 1 2 3 4\n0 7 9 3 5\n");
}

#[test]
fn slice_reslicing_len_cap() {
    // Adapted from $GOROOT/test/ken/sliceslice.go, "Test slicing and
    // re-slicing" (tstb/tstf checks: len(by) == hb-lb, cap(by) ==
    // len(bx)-lb, and matching elements after slicing). Copyright 2009 The Go
    // Authors. Go BSD-style license; see LICENSE (included by the suite
    // agent).
    // Adaptation: the []int slice literal replaces the package-level
    // make([]byte, 10) and make([]float64, 10) fixtures.
    let source = r#"package main

import "fmt"

func main() {
	s := []int{10, 20, 30, 40, 50}
	t := s[1:4]
	fmt.Println(len(t), cap(t), t[0], t[2])
	u := t[1:]
	v := s[:2]
	fmt.Println(u[0], len(u), len(v), cap(v))
}
"#;
    assert_go_output(source, "3 4 20 40\n30 2 2 5\n");
}

#[test]
fn array_literal_indexing() {
    // Adapted from $GOROOT/test/ken/simparray.go, "Test simple operations on
    // arrays" (indexed stores and reads, sum check), and $GOROOT/test/switch.go
    // (the switch-on-array composite literal [3]int{1, 2, 3}).
    // Copyright 2009 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    let source = r#"package main

import "fmt"

func main() {
	a := [5]int{1, 2, 3, 4, 5}
	var z [3]int
	a[2] = 30
	z[1] = a[4] + 5
	fmt.Println(len(a), a[0], a[2], a[4])
	fmt.Println(len(z), z[0], z[1], z[2])
}
"#;
    assert_go_output(source, "5 1 30 5\n3 0 10 0\n");
}

#[test]
fn multiple_assignment_eval_order() {
    // Adapted from $GOROOT/test/reorder.go, "Test reordering of assignments"
    // (p1 and p2: i, x[i] = 1, 100 and x[i], i = 100, 1), and
    // $GOROOT/test/simassign.go, "Test simultaneous assignment" (swap and
    // multi-result swap function). Copyright 2009, 2011 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    let source = r#"package main

import "fmt"

func swap(x, y int) (u, v int) {
	return y, x
}

func main() {
	x := []int{1, 2, 3}
	i := 0
	i, x[i] = 1, 100
	fmt.Println(i, x[0], x[1], x[2])

	x = []int{1, 2, 3}
	i = 0
	x[i], i = 100, 1
	fmt.Println(i, x[0], x[1], x[2])

	a, b := 1, 2
	a, b = b, a
	fmt.Println(a, b)
	u, v := swap(a, b)
	fmt.Println(u, v)
}
"#;
    assert_go_output(source, "1 100 2 3\n1 100 2 3\n2 1\n1 2\n");
}

#[test]
fn blank_identifier_multiple_returns() {
    // Adapted from $GOROOT/test/blank.go, "Test behavior of the blank
    // identifier" (a, _ := f(); b, _ := g(); _, a = f(); _, b = g() checks).
    // Copyright 2009 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    let source = r#"package main

import "fmt"

func f() (int, int) { return 1, 2 }

func g() (float64, float64) { return 3, 4 }

func main() {
	a, _ := f()
	b, _ := g()
	fmt.Println(a, int(b))
	var c int
	_, c = f()
	_, d := g()
	fmt.Println(c, int(d))
}
"#;
    assert_go_output(source, "1 3\n2 4\n");
}

#[test]
fn iota_implicit_repetition() {
    // Adapted from $GOROOT/test/iota.go, "Test iota" (the A..F repeated
    // expression block, including 1<<iota and iota*iota, and the X..Z block
    // that repeats 0). Copyright 2009 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    let source = r#"package main

import "fmt"

const (
	A = 1 << iota
	B
	C
	D
	E = iota * iota
	F
)

const (
	X = 0
	Y
	Z
)

func main() {
	fmt.Println(A, B, C, D, E, F)
	fmt.Println(X, Y, Z)
}
"#;
    assert_go_output(source, "1 2 4 8 16 25\n0 0 0\n");
}

#[test]
fn for_loop_control_forms() {
    // Adapted from $GOROOT/test/for.go, "Test for loops" (the infinite loop
    // with break, the all-three form with continue, and the condition-only
    // loop accumulating by 9 until reaching 100). Copyright 2009 The Go
    // Authors. Go BSD-style license; see LICENSE (included by the suite
    // agent).
    let source = r#"package main

import "fmt"

func main() {
	i := 0
	for {
		i = i + 1
		if i > 5 {
			break
		}
	}

	sum := 0
	for j := 0; j <= 10; j++ {
		if j%2 == 0 {
			continue
		}
		sum = sum + j
	}

	k := 0
	for k < 100 {
		k = k + 9
	}
	fmt.Println(i, sum, k)
}
"#;
    assert_go_output(source, "6 25 108\n");
}

#[test]
fn labeled_break_continue() {
    // Adapted from $GOROOT/test/fixedbugs/bug070.go (outer labeled loop broken
    // from the inner loop) and $GOROOT/test/label.go (L7/L8: valid labeled
    // break and continue targets). Copyright 2009, 2011 The Go Authors.
    // Both use the Go BSD-style license; see LICENSE (included by the suite
    // agent).
    let source = r#"package main

import "fmt"

func main() {
	count := 0
outer:
	for k := 0; k < 3; k++ {
		for i := 0; i < 3; i++ {
			count++
			if i == 1 {
				break outer
			}
		}
	}
	fmt.Println(count)

	sum := 0
outer2:
	for i := 0; i < 4; i++ {
		for j := 0; j < 4; j++ {
			if j == 2 {
				continue outer2
			}
			sum += j
		}
	}
	fmt.Println(sum)
}
"#;
    assert_go_output(source, "2\n4\n");
}

#[test]
fn range_slice_forms() {
    // Adapted from $GOROOT/test/range.go, "Test the 'for range' construct"
    // (testslice sum with _, v; testslice1 index-only sum; testslice2 count
    // with no variables; and indexed slice updates while ranging).
    // Copyright 2009 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    let source = r#"package main

import "fmt"

func sum(a []int) int {
	s := 0
	for _, v := range a {
		s += v
	}
	return s
}

func main() {
	a := []int{10, 20, 30, 40}
	fmt.Println(sum(a))

	sumIdx := 0
	for i := range a {
		sumIdx += i
	}
	fmt.Println(sumIdx)

	count := 0
	for range a {
		count++
	}
	fmt.Println(count)

	for i, v := range a {
		a[i] = v / 10
	}
	fmt.Println(a[0], a[1], a[2], a[3])
}
"#;
    assert_go_output(source, "100\n6\n4\n1 2 3 4\n");
}

#[test]
fn range_string_unicode() {
    // Adapted from $GOROOT/test/stringrange.go, "Test range over strings"
    // (byte length versus rune iteration offsets and values; cf. the
    // "abcd☺" makestring/makestring range checks). Copyright 2009 The Go
    // Authors. Go BSD-style license; see LICENSE (included by the suite
    // agent).
    let source = r#"package main

import "fmt"

func main() {
	s := "a☺b"
	fmt.Println(len(s))
	for i, c := range s {
		fmt.Println(i, c)
	}
}
"#;
    assert_go_output(source, "5\n0 97\n1 9786\n4 98\n");
}

#[test]
fn switch_tag_fallthrough() {
    // Adapted from $GOROOT/test/switch.go, "Test switch statements" (tag
    // switch with multiple case values, switch init statement, return from
    // cases, and default-with-fallthrough count check). Copyright 2009 The Go
    // Authors. Go BSD-style license; see LICENSE (included by the suite
    // agent).
    let source = r#"package main

import "fmt"

func classify(n int) string {
	switch n {
	case 0, 1:
		return "small"
	case 2:
		return "two"
	default:
		return "other"
	}
}

func main() {
	result := ""
	switch x := 3; x {
	case 1:
		result = "one"
	case 2, 3:
		result = "two-or-three"
		fallthrough
	case 4:
		result += "+four"
	default:
		result += "+default"
	}
	fmt.Println(result)

	count := 0
	switch {
	default:
		count++
		fallthrough
	case false:
		count++
	}
	fmt.Println(count, classify(1), classify(2), classify(9))
}
"#;
    assert_go_output(source, "two-or-three+four\n2 small two other\n");
}

#[test]
fn defer_lifo_argument_snapshot() {
    // Adapted from $GOROOT/test/defer.go, "Test defer" (test1helper/test1:
    // defer addInt(i) inside a loop evaluates each argument when deferred
    // and runs calls in LIFO order). Copyright 2009 The Go Authors.
    // Go BSD-style license; see LICENSE (included by the suite agent).
    // Adaptation: five iterations instead of ten and fmt.Println instead of
    // concatenating into the global result string.
    let source = r#"package main

import "fmt"

func show(i int) {
	fmt.Println(i)
}

func main() {
	for i := 0; i < 5; i++ {
		defer show(i)
	}
	fmt.Println("body")
}
"#;
    assert_go_output(source, "body\n4\n3\n2\n1\n0\n");
}

#[test]
fn defer_named_results() {
    // Adapted from $GOROOT/test/fixedbugs/issue14725.go (f3: deferred closure
    // assigns named result x after a return) and
    // $GOROOT/test/fixedbugs/issue9738.go (deferred closure observes named
    // result x after return 42). Copyright 2015, 2016 The Go Authors.
    // Both use the Go BSD-style license; see LICENSE (included by the suite
    // agent).
    // Adaptation: panic/recover is omitted; the checks directly print the
    // values returned after deferred assignments to named results.
    let source = r#"package main

import "fmt"

func f() (x int) {
	defer func() {
		x = 1
	}()
	return
}

func g() (x int) {
	defer func() {
		x = 42
	}()
	return 5
}

func main() {
	fmt.Println(f(), g())
}
"#;
    assert_go_output(source, "1 42\n");
}

#[test]
fn compile_rejects_break_outside_loop() {
    // Adapted from $GOROOT/test/label1.go, "Verify that erroneous labels are
    // caught by the compiler" (pass 2: break outside a loop, switch, or
    // select; upstream diagnostic regexp matches "break"). Copyright 2011 The
    // Go Authors. Go BSD-style license; see LICENSE (included by the suite
    // agent).
    let source = r#"package main

func main() {
	break
}
"#;
    let message = match compile(source) {
        Ok(_) => panic!("break outside a loop must be rejected at compile time"),
        Err(message) => message,
    };
    assert!(
        !message.trim().is_empty(),
        "compile diagnostic must not be empty"
    );
    assert!(
        message.to_ascii_lowercase().contains("break"),
        "compile diagnostic should identify the invalid break statement, got: {message:?}"
    );
}
