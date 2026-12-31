use crate::ir::{Function, Instr, Literal, Program};
use crate::{compile, run};

fn compile_ok(src: &str) -> Program {
    match compile(src) {
        Ok(p) => p,
        Err(e) => panic!("expected compile success, got error: {e}\n--- source ---\n{src}"),
    }
}

fn run_ok(src: &str) -> String {
    let program = compile_ok(src);
    match run(&program) {
        Ok(out) => out,
        Err(e) => panic!("expected run success, got error: {e}\n--- source ---\n{src}"),
    }
}

fn compile_err(src: &str) -> String {
    match compile(src) {
        Ok(_) => panic!("expected compile error, but compilation succeeded\n--- source ---\n{src}"),
        Err(e) => e,
    }
}

fn assert_err_has(src: &str, needles: &[&str]) -> String {
    let err = compile_err(src);
    for needle in needles {
        assert!(
            err.contains(needle),
            "error {err:?} does not contain {needle:?}\n--- source ---\n{src}"
        );
    }
    err
}

fn with_fmt(body: &str) -> String {
    format!("package main\n\nimport \"fmt\"\n\nfunc main() {{\n{body}\n}}\n")
}

fn plain(body: &str) -> String {
    format!("package main\n\nfunc main() {{\n{body}\n}}\n")
}

fn assert_contains_seq<T: PartialEq + std::fmt::Debug>(haystack: &[T], needle: &[T]) {
    if needle.is_empty() {
        return;
    }
    let found = haystack.windows(needle.len()).any(|w| w == needle);
    assert!(found, "sequence {needle:?} not found in {haystack:?}");
}

#[test]
fn hello_world_ir_and_run() {
    let src =
        "package main\n\nimport \"fmt\"\n\nfunc main() {\n\tfmt.Println(\"hello, world\")\n}\n";
    let p = compile_ok(src);
    assert!(p.init.is_empty());
    assert_eq!(p.functions.len(), 1);
    let main = &p.functions["main"];
    assert!(main.params.is_empty());
    assert!(main.results.is_empty());
    assert_eq!(
        main.code,
        vec![
            Instr::Load("fmt.Println".to_string()),
            Instr::Push(Literal::Str("hello, world".to_string())),
            Instr::Call(1),
            Instr::Drop,
            Instr::Return(0),
        ]
    );
    assert_eq!(run(&p).unwrap(), "hello, world\n");
}

#[test]
fn int_literal_forms_compile_and_run() {
    let src = with_fmt(
        "\tfmt.Println(0, 1, 42, 0x1f, 0XFF, 0b1010, 0B11, 0o17, 0O10, 017, 1_000_000, 0x_ff)\n\
         \tfmt.Println(-5, +7, -9223372036854775808, 9223372036854775807)\n",
    );
    assert_eq!(
        run_ok(&src),
        "0 1 42 31 255 10 3 15 8 15 1000000 255\n\
         -5 7 -9223372036854775808 9223372036854775807\n"
    );

    let p = compile_ok(&plain("\tx := 0x2a\n\t_ = x\n"));
    assert_contains_seq(
        &p.functions["main"].code,
        &[
            Instr::Push(Literal::Int(42)),
            Instr::Bind(vec!["x".to_string()], true),
        ],
    );
}

#[test]
fn float_and_bool_literals() {
    let src = with_fmt(
        "\tfmt.Println(1.5, .5, 2., 1e3, 1.5e-1, 0x1p2)\n\
         \tfmt.Println(true, false, !true, !false, 1.5+2.5, 4.0/2.0)\n",
    );
    assert_eq!(
        run_ok(&src),
        "1.5 0.5 2 1000 0.15 4\ntrue false false true 4 2\n"
    );
}

#[test]
fn rune_literals() {
    let src = with_fmt(
        "\tfmt.Println('a', '\\n', '\\t', '\\x41', '\\101', '\\u00e9', '\\U0001F600', '\\'', '\\\\', '0')\n",
    );
    assert_eq!(run_ok(&src), "97 10 9 65 65 233 128512 39 92 48\n");

    let p = compile_ok(&plain("\tc := 'A'\n\t_ = c\n"));
    assert_contains_seq(
        &p.functions["main"].code,
        &[
            Instr::Push(Literal::Int(65)),
            Instr::Bind(vec!["c".to_string()], true),
        ],
    );
}

#[test]
fn string_literals_and_escapes() {
    let src = with_fmt(
        "\tfmt.Println(\"hello\\nworld\")\n\
         \tfmt.Println(\"tab\\there\")\n\
         \tfmt.Println(\"\\x41\\u00e9\")\n\
         \tfmt.Println(`raw\\nstring`)\n\
         \tfmt.Println(\"quote: \\\" slash: \\\\\")\n",
    );
    assert_eq!(
        run_ok(&src),
        "hello\nworld\ntab\there\nA\u{e9}\nraw\\nstring\nquote: \" slash: \\\n"
    );
}

#[test]
fn functions_params_results_and_recursion() {
    let src = r#"package main

import "fmt"

func add(a, b int) int { return a + b }

func fact(n int) int {
	if n <= 1 {
		return 1
	}
	return n * fact(n-1)
}

func fib(n int) int {
	if n < 2 {
		return n
	}
	return fib(n-1) + fib(n-2)
}

func main() {
	fmt.Println(add(2, 3), fact(5), fib(10))
}
"#;
    let p = compile_ok(src);
    assert_eq!(p.functions["add"].params, vec!["a", "b"]);
    assert_eq!(
        p.functions["add"].results,
        vec![("".to_string(), "int".to_string())]
    );
    assert_eq!(
        p.functions["add"].code,
        vec![
            Instr::Load("a".to_string()),
            Instr::Load("b".to_string()),
            Instr::Binary("+".to_string()),
            Instr::Return(1),
        ]
    );
    assert_contains_seq(
        &p.functions["fact"].code,
        &[
            Instr::Load("fact".to_string()),
            Instr::Load("n".to_string()),
            Instr::Push(Literal::Int(1)),
            Instr::Binary("-".to_string()),
            Instr::Call(1),
            Instr::Binary("*".to_string()),
            Instr::Return(1),
        ],
    );
    assert_eq!(run(&p).unwrap(), "5 120 55\n");
}

#[test]
fn function_values_apply_and_closures() {
    let src = r#"package main

import "fmt"

func apply(f func(int) int, x int) int { return f(x) }

func makeAdder(base int) func(int) int {
	return func(x int) int { return base + x }
}

func makeCounter() func() int {
	n := 0
	return func() int {
		n++
		return n
	}
}

func main() {
	add5 := makeAdder(5)
	fmt.Println(add5(3), apply(add5, 7))
	fmt.Println(func(x int) int { return x * 2 }(21))
	c := makeCounter()
	fmt.Println(c(), c(), c())
}
"#;
    let p = compile_ok(src);
    assert_eq!(p.functions["apply"].params, vec!["f", "x"]);
    assert_eq!(
        p.functions["apply"].results,
        vec![("".to_string(), "int".to_string())]
    );
    let closure_func = Function {
        params: vec!["x".to_string()],
        results: vec![("".to_string(), "int".to_string())],
        code: vec![
            Instr::Load("base".to_string()),
            Instr::Load("x".to_string()),
            Instr::Binary("+".to_string()),
            Instr::Return(1),
        ],
    };
    assert!(
        p.functions["makeAdder"]
            .code
            .contains(&Instr::Closure(closure_func))
    );
    assert_eq!(run(&p).unwrap(), "8 12\n42\n1 2 3\n");
}

#[test]
fn closures_capture_and_mutate_outer_variables() {
    let src = r#"package main

import "fmt"

func main() {
	x := 10
	f := func() { x += 5 }
	g := func() int { return x }
	f()
	f()
	fmt.Println(g(), x)
	nested := func(a int) func(int) int {
		return func(b int) int { return a + b + x }
	}
	fmt.Println(nested(1)(2))
}
"#;
    assert_eq!(run_ok(src), "20 20\n23\n");
}

#[test]
fn closures_in_loops_bind_per_iteration() {
    let src = r#"package main

import "fmt"

func main() {
	var fs []func() int
	for i := 0; i < 3; i++ {
		fs = append(fs, func() int { return i })
	}
	fmt.Println(fs[0](), fs[1](), fs[2]())

	var gs []func() int
	for _, v := range []int{10, 20, 30} {
		gs = append(gs, func() int { return v })
	}
	fmt.Println(gs[0](), gs[1](), gs[2]())
}
"#;
    assert_eq!(run_ok(src), "0 1 2\n10 20 30\n");
}

#[test]
fn multiple_return_values_and_named_results() {
    let src = r#"package main

import "fmt"

func divmod(a, b int) (q, r int) {
	q = a / b
	r = a % b
	return
}

func swap(a, b int) (int, int) {
	return b, a
}

func sum2(a, b int) (s int) {
	s = a + b
	return
}

func main() {
	q, r := divmod(17, 5)
	fmt.Println(q, r)
	x, y := swap(1, 2)
	fmt.Println(x, y)
	var a, b int = swap(3, 4)
	fmt.Println(a, b)
	a, b = swap(a, b)
	fmt.Println(a, b)
	fmt.Println(divmod(9, 2))
	fmt.Println(sum2(4, 5))
	fmt.Println(swap(divmod(10, 3)))
}
"#;
    let p = compile_ok(src);
    assert_eq!(
        p.functions["divmod"].results,
        vec![
            ("q".to_string(), "int".to_string()),
            ("r".to_string(), "int".to_string()),
        ]
    );
    assert_eq!(
        p.functions["sum2"].results,
        vec![("s".to_string(), "int".to_string())]
    );
    assert!(p.functions["divmod"].code.contains(&Instr::Return(0)));
    assert_eq!(run(&p).unwrap(), "3 2\n2 1\n4 3\n3 4\n4 1\n9\n1 3\n");
}

#[test]
fn multi_return_via_function_values_uses_bind_expansion() {
    let src = r#"package main

import "fmt"

func pair() (int, int) { return 7, 8 }

func main() {
	p := pair
	a, b := p()
	fmt.Println(a, b)
	p2 := func() (int, int) { return 9, 10 }
	c, d := p2()
	fmt.Println(c, d)
}
"#;
    let p = compile_ok(src);
    assert_eq!(run(&p).unwrap(), "7 8\n9 10\n");
}

#[test]
fn var_const_groups_iota_and_zero_values() {
    let src = r#"package main

import "fmt"

const (
	A = iota
	B
	C
)

const (
	X, Y = iota, iota + 10
	Z, W
)

const Single = iota

const (
	_ = iota
	Ten = iota * 10
	Twenty
)

const (
	KB = 1 << (10 * (iota + 1))
	MB
)

var (
	g1 = 100
	g2 int
	g3, g4 = 7, 8
)
var gv int = 42

func main() {
	const (
		LA = iota
		LB
	)
	var x int
	var y = 5
	var (
		p, q = 1, 2
		r int
	)
	fmt.Println(A, B, C, X, Y, Z, W, Single, Ten, Twenty, KB, MB)
	fmt.Println(g1, g2, g3, g4, gv)
	fmt.Println(LA, LB, x, y, p, q, r)
}
"#;
    let p = compile_ok(src);
    let init = &p.init;
    assert_contains_seq(
        init,
        &[
            Instr::Push(Literal::Int(0)),
            Instr::Bind(vec!["A".to_string()], true),
        ],
    );
    assert_contains_seq(
        init,
        &[
            Instr::Zero("int".to_string()),
            Instr::Bind(vec!["g2".to_string()], true),
        ],
    );
    assert_eq!(
        run(&p).unwrap(),
        "0 1 2 0 10 1 11 0 10 20 1024 1048576\n100 0 7 8 42\n0 1 0 5 1 2 0\n"
    );
}

#[test]
fn globals_are_shared_by_functions_and_mutable() {
    let src = r#"package main

import "fmt"

var counter = 1
var text = "x"

func bump() {
	counter += 2
}

func main() {
	fmt.Println(counter, text)
	bump()
	fmt.Println(counter)
	counter = 10
	fmt.Println(counter)
}
"#;
    let p = compile_ok(src);
    assert_contains_seq(
        &p.init,
        &[
            Instr::Push(Literal::Int(1)),
            Instr::Bind(vec!["counter".to_string()], true),
        ],
    );
    assert_eq!(run(&p).unwrap(), "1 x\n3\n10\n");
}

#[test]
fn global_closures_and_composite_literals() {
    let src = r#"package main

import "fmt"

var add = func(a, b int) int { return a + b }
var nums = []int{1, 2, 3}

func main() {
	fmt.Println(add(2, 3), nums)
}
"#;
    let p = compile_ok(src);
    assert!(p.functions["main"].code.contains(&Instr::Call(2)));
    assert_eq!(run(&p).unwrap(), "5 [1 2 3]\n");
}

#[test]
fn init_functions_run_after_globals_before_main() {
    let src = r#"package main

import "fmt"

var order = []int{}
var seed = 7

func init() {
	order = append(order, seed)
	fmt.Println("init1", seed)
}

func init() {
	order = append(order, 2)
	fmt.Println("init2", len(order))
}

func main() {
	fmt.Println("main", len(order))
}
"#;
    let p = compile_ok(src);
    assert!(p.functions.contains_key("init"));
    assert!(p.init.contains(&Instr::Load("init".to_string())));
    assert_contains_seq(
        &p.init,
        &[Instr::Load("init".to_string()), Instr::Call(0), Instr::Drop],
    );
    assert_eq!(run(&p).unwrap(), "init1 7\ninit2 2\nmain 2\n");
}

#[test]
fn if_else_chains_and_initializer_scope() {
    let src = r#"package main

import "fmt"

func main() {
	x := 5
	if x > 10 {
		fmt.Println("big")
	} else if x > 3 {
		fmt.Println("mid")
	} else {
		fmt.Println("small")
	}
	if y := x * 2; y == 10 {
		fmt.Println("y", y)
	} else {
		fmt.Println("no")
	}
	if false {
		fmt.Println("bad")
	} else {
		fmt.Println("ok")
	}
	x = 20
	if x > 10 {
		fmt.Println("big")
	} else {
		fmt.Println("small")
	}
}
"#;
    let p = compile_ok(src);
    assert!(
        p.functions["main"]
            .code
            .iter()
            .any(|i| matches!(i, Instr::JumpFalse(_)))
    );
    assert_eq!(run(&p).unwrap(), "mid\ny 10\nok\nbig\n");
}

#[test]
fn for_loop_forms_break_and_continue() {
    let src = r#"package main

import "fmt"

func main() {
	sum := 0
	for i := 0; i < 5; i++ {
		sum += i
	}
	fmt.Println(sum)

	n := 0
	for n < 3 {
		n++
	}
	fmt.Println(n)

	count := 0
	for {
		count++
		if count == 4 {
			break
		}
	}
	fmt.Println(count)

	total := 0
	for i := 0; i < 5; i++ {
		if i%2 == 0 {
			continue
		}
		total += i
	}
	fmt.Println(total)

	outer := 0
	for i := 0; i < 3; i++ {
		for j := 0; j < 3; j++ {
			if j == 1 {
				continue
			}
			if i == 2 {
				break
			}
			outer++
		}
	}
	fmt.Println(outer)
}
"#;
    assert_eq!(run_ok(src), "10\n3\n4\n4\n4\n");
}

#[test]
fn loop_break_continue_scoping_across_nested_blocks_and_switch() {
    let src = r#"package main

import "fmt"

func main() {
	s := 0
	for i := 0; i < 4; i++ {
		switch i {
		case 1:
			continue
		case 2:
			break
		default:
			s += i
		}
		if i > 10 {
			s = 999
		}
		s += 10
	}
	fmt.Println(s)

	total := 0
	for i := 0; i < 10; i++ {
		{
			if i == 2 {
				continue
			}
			if i == 5 {
				break
			}
			total += i
		}
	}
	fmt.Println(total)
}
"#;
    // First loop: i=0 s=10; i=1 continue; i=2 break switch then s+=10 =>20;
    // i=3 s+=3 =>23, s+=10 =>33.
    // Second loop: 0+1+3+4 = 8.
    assert_eq!(run_ok(src), "33\n8\n");
}

#[test]
fn range_loops_all_forms() {
    let src = r#"package main

import "fmt"

func main() {
	sum := 0
	for i, v := range []int{10, 20, 30} {
		sum += i * v
	}
	fmt.Println(sum)

	arr := [3]int{4, 5, 6}
	total := 0
	for _, v := range arr {
		total += v
	}
	fmt.Println(total)

	letters := 0
	for i, c := range "abc" {
		letters += i + int(c)
	}
	fmt.Println(letters)

	n := 0
	for i := range 4 {
		n += i
	}
	fmt.Println(n)

	k := -1
	var v int
	for k, v = range arr {
		n += k + v
	}
	fmt.Println(k, v, n)

	cnt := 0
	for range []int{1, 2, 3} {
		cnt++
	}
	fmt.Println(cnt)

	brk := 0
	for i, v := range []int{1, 2, 3, 4} {
		if i == 2 {
			break
		}
		brk += v
	}
	fmt.Println(brk)

	cont := 0
	for i, v := range []int{1, 2, 3, 4} {
		if i%2 == 0 {
			continue
		}
		cont += v
	}
	fmt.Println(cont)

	keyOnly := 0
	for i := range []int{1, 2, 3} {
		keyOnly += i
	}
	fmt.Println(keyOnly)
}
"#;
    assert_eq!(run_ok(src), "80\n15\n297\n6\n2 6 24\n3\n3\n6\n3\n");
}

#[test]
fn range_expression_is_evaluated_once() {
    let src = r#"package main

import "fmt"

var calls = 0

func get() []int {
	calls++
	return []int{5, 6}
}

func main() {
	for _, v := range get() {
		calls += v
	}
	fmt.Println(calls)
}
"#;
    assert_eq!(run_ok(src), "12\n");
}

#[test]
fn switch_forms_fallthrough_and_default_order() {
    let src = r#"package main

import "fmt"

func classify(n int) string {
	switch {
	case n < 0:
		return "neg"
	case n == 0:
		return "zero"
	default:
		return "pos"
	}
}

func main() {
	fmt.Println(classify(-3), classify(0), classify(9))

	x := 2
	switch x {
	case 1, 2:
		fmt.Println("one-two")
		fallthrough
	case 3:
		fmt.Println("three")
	default:
		fmt.Println("default")
	}

	switch y := 3; y {
	case 1:
		fmt.Println("bad")
	default:
		fmt.Println("y", y)
	}

	switch {
	case false:
		fmt.Println("no")
	}

	switch z := 2; z {
	default:
		fmt.Println("def")
	case 2:
		fmt.Println("two")
	}

	switch 5 {
	case 1:
		a := 10
		fmt.Println(a)
	case 5:
		a := 20
		fmt.Println(a)
	}

	fmt.Println("done")
}
"#;
    assert_eq!(
        run_ok(src),
        "neg zero pos\none-two\nthree\ny 3\ntwo\n20\ndone\n"
    );
}

#[test]
fn operators_precedence_and_short_circuit() {
    let src = r#"package main

import "fmt"

var calls = 0

func side(v bool) bool {
	calls++
	return v
}

func main() {
	fmt.Println(2+3*4, (2+3)*4, 17/5, 17%5, -17/5, -17%5)
	fmt.Println(1<<3, 32>>2, 6&3, 6|3, 6^3, 6&^3, ^0)
	fmt.Println(1 < 2, 2 <= 2, 3 > 4, 4 >= 4, 5 == 5, 5 != 5)
	fmt.Println("a"+"b", 1 == 1 && 2 == 2, false || true, !false)

	calls = 0
	fmt.Println(false && side(true), calls)
	fmt.Println(true || side(false), calls)
	fmt.Println(true && side(false), calls)
	fmt.Println(false || side(true), calls)
	fmt.Println(side(false) && side(true), calls)
	fmt.Println(side(true) || side(false), calls)

	x := 10
	x += 5
	x -= 3
	x *= 2
	x /= 4
	x %= 5
	x <<= 3
	x >>= 1
	x |= 1
	x &= 7
	x ^= 2
	x &^= 1
	fmt.Println(x)
}
"#;
    let p = compile_ok(src);
    assert!(
        p.functions["main"]
            .code
            .iter()
            .any(|i| matches!(i, Instr::JumpFalse(_)))
    );
    assert_eq!(
        run(&p).unwrap(),
        "14 20 3 2 -3 -2\n\
         8 8 2 7 5 4 -1\n\
         true true false true true false\n\
         ab true true true\n\
         false 0\n\
         true 0\n\
         false 1\n\
         true 2\n\
         false 3\n\
         true 4\n\
         6\n"
    );
}

#[test]
fn compound_assignments_and_index_targets() {
    let src = r#"package main

import "fmt"

func main() {
	a := []int{1, 2, 3}
	a[0] = 10
	a[1] += 5
	a[2]++
	a[1] *= 2
	fmt.Println(a)

	i := 0
	arr := []int{1, 2, 3}
	i++
	arr[i] += 10
	arr[i] *= 2
	arr[i]--
	arr[i] <<= 1
	fmt.Println(arr, i)

	m := []int{5, 6, 7}
	j := 1
	m[j], m[0] = m[0], m[j]
	fmt.Println(m)

	x, y := 1, 2
	x, y = y, x
	fmt.Println(x, y)

	arr2 := []int{0, 0}
	arr2[0], arr2[1] = 7, 8
	fmt.Println(arr2)
}
"#;
    // arr: i=1, arr[1]: 2+10=12, *2=24, --=23, <<=1 => 46
    assert_eq!(run_ok(src), "[10 14 4]\n[1 46 3] 1\n[6 5 7]\n2 1\n[7 8]\n");
}

#[test]
fn assignment_evaluation_order_with_index_expressions() {
    let src = r#"package main

import "fmt"

var trace = []int{}

func idx(n int) int {
	trace = append(trace, n)
	return n
}

func val(n int) int {
	trace = append(trace, n)
	return n * 10
}

func main() {
	a := []int{1, 2, 3}
	a[idx(0)], a[idx(1)] = val(5), val(6)
	fmt.Println(a, trace)

	trace = []int{}
	b := []int{10, 20}
	b[idx(1)] += val(2)
	fmt.Println(b, trace)
}
"#;
    assert_eq!(run_ok(src), "[50 60 3] [0 1 5 6]\n[10 40] [1 2]\n");
}

#[test]
fn slices_literals_slicing_and_builtins() {
    let src = r#"package main

import "fmt"

func main() {
	s := []int{1, 2, 3, 4, 5}
	fmt.Println(s, len(s))
	fmt.Println(s[1:4], s[:2], s[3:], s[:])
	fmt.Println(s[0], s[4])

	t := s[1:3]
	t[0] = 99
	fmt.Println(s[1], t)

	arr := [4]int{1, 2, 3, 4}
	fmt.Println(arr)
	sl := arr[1:3]
	sl[0] = 20
	fmt.Println(arr, sl)
	arr[0] = 9
	fmt.Println(arr[0], arr[3])

	keyed := []int{2: 7, 0: 3}
	fmt.Println(keyed, len(keyed))

	arr2 := [5]int{1, 2}
	fmt.Println(arr2, len(arr2))

	inf := [...]int{4, 5, 6}
	fmt.Println(inf, len(inf))

	nested := [][]int{{1, 2}, {3}}
	fmt.Println(nested, len(nested))
	fmt.Println(len([]int{}))

	a := []int{1, 2}
	a = append(a, 3, 4)
	fmt.Println(a, len(a))

	b := make([]int, 3)
	fmt.Println(b, len(b))
	b[1] = 5
	fmt.Println(b)

	c := make([]int, 2, 5)
	fmt.Println(c, len(c), cap(c))

	dst := make([]int, 3)
	n := copy(dst, []int{7, 8, 9})
	fmt.Println(n, dst)
}
"#;
    let p = compile_ok(src);
    assert_contains_seq(
        &p.functions["main"].code,
        &[
            Instr::Push(Literal::Int(1)),
            Instr::Push(Literal::Int(2)),
            Instr::Push(Literal::Int(3)),
            Instr::Push(Literal::Int(4)),
            Instr::Push(Literal::Int(5)),
            Instr::List("[]int".to_string(), 5),
            Instr::Bind(vec!["s".to_string()], true),
        ],
    );
    assert_eq!(
        run(&p).unwrap(),
        "[1 2 3 4 5] 5\n\
         [2 3 4] [1 2] [4 5] [1 2 3 4 5]\n\
         1 5\n\
         99 [99 3]\n\
         [1 2 3 4]\n\
         [1 20 3 4] [20 3]\n\
         9 4\n\
         [3 0 7] 3\n\
         [1 2 0 0 0] 5\n\
         [4 5 6] 3\n\
         [[1 2] [3]] 2\n\
         0\n\
         [1 2 3 4] 4\n\
         [0 0 0] 3\n\
         [0 5 0]\n\
         [0 0] 2 5\n\
         3 [7 8 9]\n"
    );
}

#[test]
fn make_and_type_conversion_ir_matches_contract() {
    let src = r#"package main

func main() {
	n := 3
	s := make([]int, n)
	x := 1
	y := int(x)
	z := float64(x)
	p := new(int)
	_, _, _, _ = s, y, z, p
}
"#;
    let p = compile_ok(src);
    let code = &p.functions["main"].code;
    assert_contains_seq(
        code,
        &[
            Instr::Load("make".to_string()),
            Instr::Push(Literal::Str("[]int".to_string())),
            Instr::Load("n".to_string()),
            Instr::Call(2),
            Instr::Bind(vec!["s".to_string()], true),
        ],
    );
    assert_contains_seq(
        code,
        &[
            Instr::Load("int".to_string()),
            Instr::Load("x".to_string()),
            Instr::Call(1),
            Instr::Bind(vec!["y".to_string()], true),
        ],
    );
    assert_contains_seq(
        code,
        &[
            Instr::Load("float64".to_string()),
            Instr::Load("x".to_string()),
            Instr::Call(1),
            Instr::Bind(vec!["z".to_string()], true),
        ],
    );
    assert_contains_seq(
        code,
        &[
            Instr::Load("new".to_string()),
            Instr::Push(Literal::Str("int".to_string())),
            Instr::Call(1),
            Instr::Bind(vec!["p".to_string()], true),
        ],
    );
}

#[test]
fn store_index_and_slice_instruction_shapes() {
    let src = r#"package main

func main() {
	a := []int{1, 2, 3}
	i := 0
	v := 2
	a[i] = v
	_ = a[1:2]
	_ = a[:2]
	_ = a[1:]
	_ = a[:]
}
"#;
    let p = compile_ok(src);
    let code = &p.functions["main"].code;
    assert_contains_seq(
        code,
        &[
            Instr::Load("a".to_string()),
            Instr::Load("i".to_string()),
            Instr::Load("v".to_string()),
            Instr::StoreIndex,
        ],
    );
    assert_contains_seq(
        code,
        &[
            Instr::Load("a".to_string()),
            Instr::Push(Literal::Int(1)),
            Instr::Push(Literal::Int(2)),
            Instr::Slice,
        ],
    );
    assert_contains_seq(
        code,
        &[
            Instr::Load("a".to_string()),
            Instr::Push(Literal::Nil),
            Instr::Push(Literal::Int(2)),
            Instr::Slice,
        ],
    );
    assert_contains_seq(
        code,
        &[
            Instr::Load("a".to_string()),
            Instr::Push(Literal::Int(1)),
            Instr::Push(Literal::Nil),
            Instr::Slice,
        ],
    );
    assert_contains_seq(
        code,
        &[
            Instr::Load("a".to_string()),
            Instr::Push(Literal::Nil),
            Instr::Push(Literal::Nil),
            Instr::Slice,
        ],
    );
}

#[test]
fn defer_order_arguments_and_named_results() {
    let src = r#"package main

import "fmt"

func main() {
	x := 1
	defer fmt.Println("x =", x)
	x = 2
	defer func(n int) { fmt.Println("closure", n) }(x)
	x = 3
	fmt.Println("body", x)
}
"#;
    assert_eq!(run_ok(src), "body 3\nclosure 2\nx = 1\n");

    let nested = r#"package main

import "fmt"

func f() (r int) {
	defer func() { r += 10 }()
	r = 5
	return
}

func main() {
	defer fmt.Println("last")
	for i := 0; i < 3; i++ {
		defer fmt.Println("d", i)
	}
	fmt.Println("first", f())
}
"#;
    // f's defer runs when f returns -> 15. main's defers run LIFO:
    // d 2, d 1, d 0, last.
    assert_eq!(run_ok(nested), "first 15\nd 2\nd 1\nd 0\nlast\n");
}

#[test]
fn block_shadowing_and_scope_restoration() {
    let src = r#"package main

import "fmt"

func main() {
	x := 1
	{
		x := 2
		fmt.Println(x)
		x = 3
		fmt.Println(x)
	}
	fmt.Println(x)

	if x := 10; x > 0 {
		fmt.Println(x)
		x := 20
		fmt.Println(x)
	}
	fmt.Println(x)

	for i := 0; i < 1; i++ {
		x := 5
		fmt.Println(x)
	}
	fmt.Println(x)

	if true {
		y := 7
		fmt.Println(y)
	}
}
"#;
    assert_eq!(run_ok(src), "2\n3\n1\n10\n20\n1\n5\n1\n7\n");
}

#[test]
fn blank_params_and_void_calls() {
    let src = r#"package main

import "fmt"

func ignore(_ int, _ int) {}

func main() {
	ignore(1, 2)
	fmt.Println("ok")
}
"#;
    assert_eq!(run_ok(src), "ok\n");
}

#[test]
fn diagnostics_undefined_and_redeclarations_include_line_numbers() {
    let e = assert_err_has(
        "package main\n\nfunc main() {\n\tprintln(x)\n}\n",
        &["line 4", "undefined", "x"],
    );
    assert!(e.starts_with("line 4"), "unexpected error format: {e}");

    assert_err_has(
        "package main\n\nfunc main() {\n\tnoSuchFunc()\n}\n",
        &["line 4", "undefined", "noSuchFunc"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tx := 1\n\tvar x = 2\n}\n",
        &["line 5", "x", "redeclared"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tx := 1\n\tconst x = 2\n}\n",
        &["line 5", "x", "redeclared"],
    );

    assert_err_has(
        "package main\n\nfunc f() {}\n\nfunc f() {}\n",
        &["line 5", "f", "redeclared"],
    );

    assert_err_has(
        "package main\n\nvar x = 1\nvar x = 2\n",
        &["line 4", "x", "redeclared"],
    );

    assert_err_has(
        "package main\n\nfunc f(x, x int) {}\n",
        &["line 3", "x", "redeclared"],
    );

    assert_err_has(
        "package main\n\nfunc f(x int) (x int) { return }\n",
        &["line 3", "x", "redeclared"],
    );

    assert_err_has(
        "package main\n\nconst A = 1\n\nfunc main() {\n\tA = 2\n}\n",
        &["line 6", "cannot assign", "A"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tx = 1\n}\n",
        &["line 4", "undefined", "x"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\t_ = _\n}\n",
        &["line 4", "_"],
    );
}

#[test]
fn diagnostics_short_var_declaration_rules() {
    assert_err_has(
        "package main\n\nfunc main() {\n\tx := 1\n\tx := 2\n}\n",
        &["line 5", "no new variables", ":="],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\t_ := 1\n}\n",
        &["line 4", "no new variables"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tx, x := 1, 2\n}\n",
        &["line 4", "repeated on left side", ":="],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tx, y := 1\n}\n",
        &["line 4", "assignment mismatch", "2", "1"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tx, y := 1, 2, 3\n}\n",
        &["line 4", "assignment mismatch", "2", "3"],
    );

    // Reusing an existing variable alongside a new one is allowed.
    let out = run_ok(&with_fmt("\tx := 1\n\tx, y := 2, 3\n\tfmt.Println(x, y)\n"));
    assert_eq!(out, "2 3\n");

    // Shadowing an outer variable in a new scope does count as a new variable.
    let out = run_ok(&with_fmt(
        "\tx := 1\n\t{\n\t\tx, y := 2, 3\n\t\tfmt.Println(x, y)\n\t}\n\tfmt.Println(x)\n",
    ));
    assert_eq!(out, "2 3\n1\n");
}

#[test]
fn diagnostics_call_return_and_mismatch_errors() {
    assert_err_has(
        "package main\n\nfunc f(a int) {}\n\nfunc main() {\n\tf(1, 2)\n}\n",
        &["line 6", "too many arguments", "f"],
    );

    assert_err_has(
        "package main\n\nfunc f(a int) {}\n\nfunc main() {\n\tf()\n}\n",
        &["line 6", "not enough arguments", "f"],
    );

    assert_err_has(
        "package main\n\nfunc f() int {\n\tx := 1\n\t_ = x\n}\n",
        &["missing return"],
    );

    assert_err_has(
        "package main\n\nfunc f() int { return 1, 2 }\n",
        &["line 3", "too many return values"],
    );

    assert_err_has(
        "package main\n\nfunc f() (int, int) { return 1 }\n",
        &["line 3", "not enough return values"],
    );

    assert_err_has(
        "package main\n\nfunc f() int { return }\n",
        &["line 3", "not enough return values"],
    );

    assert_err_has(
        "package main\n\nfunc f() {}\n\nfunc main() {\n\tx := f()\n\t_ = x\n}\n",
        &["line 6", "f", "no value"],
    );

    assert_err_has(
        "package main\n\nfunc pair() (int, int) { return 1, 2 }\n\nfunc main() {\n\tx := pair()\n\t_ = x\n}\n",
        &["line 6", "pair", "multiple-value"],
    );
}

#[test]
fn diagnostics_break_continue_and_switch_errors() {
    assert_err_has(
        "package main\n\nfunc main() {\n\tbreak\n}\n",
        &["line 4", "break", "not in a loop"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tcontinue\n}\n",
        &["line 4", "continue", "not in a loop"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tif true { break }\n}\n",
        &["line 4", "break"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tswitch 1 {\n\tdefault:\n\t\tprintln(1)\n\tdefault:\n\t\tprintln(2)\n\t}\n}\n",
        &["line 7", "default"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tswitch 1 {\n\tcase 1:\n\t\tfallthrough\n\tcase 2:\n\t\tfallthrough\n\t}\n}\n",
        &["line 8", "fallthrough"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tfallthrough\n}\n",
        &["line 4", "fallthrough"],
    );
}

#[test]
fn diagnostics_scope_errors() {
    assert_err_has(
        "package main\n\nfunc main() {\n\tif x := 1; x > 0 {\n\t\tprintln(x)\n\t}\n\tprintln(x)\n}\n",
        &["line 7", "undefined", "x"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tfor i := 0; i < 1; i++ {\n\t}\n\tprintln(i)\n}\n",
        &["line 6", "undefined", "i"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\t{\n\t\ty := 1\n\t}\n\tprintln(y)\n}\n",
        &["line 7", "undefined", "y"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tconst A = 1\n\tconst A = 2\n}\n",
        &["line 5", "A", "redeclared"],
    );
}

#[test]
fn diagnostics_const_iota_errors() {
    assert_err_has(
        "package main\n\nconst (\n\tA\n)\n",
        &["line 4", "missing init expr"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tx := iota\n\t_ = x\n}\n",
        &["line 4", "iota", "const"],
    );

    assert_err_has(
        "package main\n\nfunc main() {\n\tx := 999999999999999999999999\n\t_ = x\n}\n",
        &["line 4", "overflow"],
    );
}

#[test]
fn diagnostics_syntax_errors_and_empty_source() {
    let e = compile_err("package main\n\nfunc main( {\n}\n");
    assert!(
        e.contains("line 3") || e.contains("line 4"),
        "unexpected syntax error: {e}"
    );
    assert!(e.contains("syntax error"), "unexpected syntax error: {e}");

    let empty = compile_err("");
    assert!(empty.contains("line 1"), "unexpected empty error: {empty}");

    let comment_only = compile_err("// nothing here\n");
    assert!(
        comment_only.contains("line 1"),
        "unexpected comment-only error: {comment_only}"
    );
}

#[test]
fn unsupported_constructs_return_clean_errors() {
    let unsupported = [
        (
            "package main\n\nfunc f() {}\n\nfunc main() {\n\tgo f()\n}\n",
            "go",
        ),
        ("package main\n\nfunc main() {\n\tselect {}\n}\n", "select"),
        (
            "package main\n\nfunc main() {\n\tx := 1\n\tswitch x.(type) {\n\t}\n}\n",
            "type switch",
        ),
        ("package main\n\nfunc main() {\n\tgoto L\n}\n", "goto"),
        (
            "package main\n\nfunc main() {\n\tm := map[string]int{\"a\": 1}\n\t_ = m\n}\n",
            "map",
        ),
        (
            "package main\n\nfunc main() {\n\ta := []int{1, 2, 3}\n\t_ = a[0:1:2]\n}\n",
            "three-index",
        ),
        ("package main\n\nfunc f(nums ...int) {}\n", "variadic"),
        (
            "package main\n\nfunc main() {\n\ts := []int{1, 2}\n\tt := []int{3}\n\t_ = append(s, t...)\n}\n",
            "variadic",
        ),
    ];
    for (src, needle) in unsupported {
        let err = compile_err(src);
        assert!(
            err.contains("unsupported") || err.contains(needle),
            "expected unsupported error containing {needle:?}, got {err:?}"
        );
        assert!(err.contains("line "), "error missing line number: {err:?}");
    }

    let labeled_break = r#"package main

import "fmt"

func main() {
	count := 0
L:
	for i := 0; i < 3; i++ {
		for j := 0; j < 3; j++ {
			if i == 1 && j == 1 {
				break L
			}
			count++
		}
	}
	fmt.Println(count)
}
"#;
    assert_eq!(run_ok(labeled_break), "4\n");
}

#[test]
fn malformed_sources_never_panic() {
    let cases = [
        "",
        "package",
        "package main\nfunc",
        "package main\nfunc main() { x := }",
        "package main\nfunc main() { if { } }",
        "package main\nfunc main() { for ; ; { } }",
        "package main\nfunc main() { switch { case: } }",
        "package main\nconst ( = )",
        "package main\nfunc main() { a := []int{1, 2,; _ = a }",
        "package main\nfunc main() { fmt.Println(\"unterminated) }",
        "package main\nvar x = \nfunc main() {}",
    ];
    for src in cases {
        let _ = compile(src); // must not panic
    }
}
