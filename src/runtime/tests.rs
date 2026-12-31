//! Black-box unit tests for the stack bytecode VM.
//!
//! These tests are written against the public IR and `run` contract only, so
//! they double as executable documentation of the runtime semantics.

use crate::ir::*;
use crate::run;
use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// Tiny assembler helpers
// ---------------------------------------------------------------------------

fn p(lit: Literal) -> Instr {
    Instr::Push(lit)
}
fn pi(n: i64) -> Instr {
    p(Literal::Int(n))
}
fn pf(n: f64) -> Instr {
    p(Literal::Float(n))
}
fn ps(s: &str) -> Instr {
    p(Literal::Str(s.to_string()))
}
fn pb(b: bool) -> Instr {
    p(Literal::Bool(b))
}
fn pnil() -> Instr {
    p(Literal::Nil)
}
fn ld(name: &str) -> Instr {
    Instr::Load(name.to_string())
}
fn bind(names: &[&str], declare: bool) -> Instr {
    Instr::Bind(names.iter().map(|s| s.to_string()).collect(), declare)
}
fn call(n: usize) -> Instr {
    Instr::Call(n)
}
fn defer(n: usize) -> Instr {
    Instr::Defer(n)
}
fn ret(n: usize) -> Instr {
    Instr::Return(n)
}
fn drop() -> Instr {
    Instr::Drop
}
fn bin(op: &str) -> Instr {
    Instr::Binary(op.to_string())
}
fn un(op: &str) -> Instr {
    Instr::Unary(op.to_string())
}
fn zero(ty: &str) -> Instr {
    Instr::Zero(ty.to_string())
}
fn list(ty: &str, n: usize) -> Instr {
    Instr::List(ty.to_string(), n)
}
fn idx() -> Instr {
    Instr::Index
}
fn store_idx() -> Instr {
    Instr::StoreIndex
}
fn slice() -> Instr {
    Instr::Slice
}
fn closure(f: Function) -> Instr {
    Instr::Closure(f)
}

#[derive(Default)]
struct Asm {
    code: Vec<Instr>,
}

impl Asm {
    fn new() -> Self {
        Self::default()
    }
    fn add(&mut self, instr: Instr) -> &mut Self {
        self.code.push(instr);
        self
    }
    fn adds(&mut self, instrs: Vec<Instr>) -> &mut Self {
        self.code.extend(instrs);
        self
    }
    fn pos(&self) -> usize {
        self.code.len()
    }
    fn jump(&mut self) -> usize {
        let at = self.pos();
        self.code.push(Instr::Jump(0));
        at
    }
    fn jump_false(&mut self) -> usize {
        let at = self.pos();
        self.code.push(Instr::JumpFalse(0));
        at
    }
    fn patch(&mut self, at: usize, target: usize) {
        match &mut self.code[at] {
            Instr::Jump(pc) | Instr::JumpFalse(pc) => *pc = target,
            other => panic!("cannot patch {other:?}"),
        }
    }
    fn finish(self) -> Vec<Instr> {
        self.code
    }
}

/// `Load(builtin), args..., Call(argc)` without dropping the result.
fn call_expr(name: &str, args: Vec<Instr>) -> Vec<Instr> {
    let n = args.len();
    let mut out = vec![ld(name)];
    out.extend(args);
    out.push(call(n));
    out
}

/// `Load(builtin), args..., Call(argc), Drop`.
fn call_stmt(name: &str, args: Vec<Instr>) -> Vec<Instr> {
    let mut out = call_expr(name, args);
    out.push(drop());
    out
}

/// `fmt.Println(args...);` as a statement.
fn println_stmt(args: Vec<Instr>) -> Vec<Instr> {
    call_stmt("fmt.Println", args)
}

/// `fmt.Println(expr_code...);` where each argument has its own instruction
/// sequence (evaluated left-to-right on the stack).
fn println_exprs(args: Vec<Vec<Instr>>) -> Vec<Instr> {
    let n = args.len();
    let mut out = vec![ld("fmt.Println")];
    for a in args {
        out.extend(a);
    }
    out.push(call(n));
    out.push(drop());
    out
}

/// `fmt.Printf(format, args...);` as a statement.
fn printf_stmt(fmt: &str, args: Vec<Instr>) -> Vec<Instr> {
    let mut all = vec![ps(fmt)];
    all.extend(args);
    call_stmt("fmt.Printf", all)
}

fn main_program(body: Vec<Instr>) -> Program {
    let mut functions = BTreeMap::new();
    functions.insert(
        "main".to_string(),
        Function {
            params: vec![],
            results: vec![],
            code: body,
        },
    );
    Program {
        functions,
        init: vec![],
    }
}

fn main_with_init(init: Vec<Instr>, body: Vec<Instr>) -> Program {
    let mut p = main_program(body);
    p.init = init;
    p
}

fn user_func(params: &[&str], results: &[(&str, &str)], code: Vec<Instr>) -> Function {
    Function {
        params: params.iter().map(|s| s.to_string()).collect(),
        results: results
            .iter()
            .map(|(n, t)| (n.to_string(), t.to_string()))
            .collect(),
        code,
    }
}

fn program_with(main: Vec<Instr>, mut funcs: Vec<(&str, Function)>) -> Program {
    let mut functions = BTreeMap::new();
    functions.insert(
        "main".to_string(),
        Function {
            params: vec![],
            results: vec![],
            code: main,
        },
    );
    for (name, f) in funcs.drain(..) {
        functions.insert(name.to_string(), f);
    }
    Program {
        functions,
        init: vec![],
    }
}

fn run_ok(program: &Program) -> String {
    match run(program) {
        Ok(out) => out,
        Err(e) => panic!("expected success, got error: {e}"),
    }
}

fn run_err(program: &Program) -> String {
    match run(program) {
        Ok(out) => panic!("expected error, got success with output: {out:?}"),
        Err(e) => e,
    }
}

// ---------------------------------------------------------------------------
// Basics and printing
// ---------------------------------------------------------------------------

#[test]
fn prints_integer_literal() {
    let code = println_stmt(vec![pi(42)]);
    assert_eq!(run_ok(&main_program(code)), "42\n");
}

#[test]
fn fmt_println_multiple_values_and_empty() {
    let code = println_stmt(vec![pi(1), ps("two"), pb(true), pf(2.5), pnil()]);
    assert_eq!(run_ok(&main_program(code)), "1 two true 2.5 <nil>\n");

    let code = println_stmt(vec![]);
    assert_eq!(run_ok(&main_program(code)), "\n");
}

#[test]
fn builtin_print_and_println() {
    let mut body = call_stmt("print", vec![ps("a"), pi(1), pi(2), ps("b")]);
    body.extend(call_stmt("println", vec![pi(3), ps("x")]));
    assert_eq!(run_ok(&main_program(body)), "a1 2b3 x\n");
}

#[test]
fn fmt_print_println_return_counts_and_tuple_bind() {
    let mut a = Asm::new();
    a.adds(call_expr("fmt.Println", vec![ps("hi")]));
    a.add(bind(&["n", "err"], true));
    a.adds(println_stmt(vec![ld("n"), ld("err")]));
    a.add(ret(0));
    let f = user_func(&[], &[], a.finish());
    let p = program_with(vec![], vec![("main", f)]);
    assert_eq!(run_ok(&p), "hi\n3 <nil>\n");
}

#[test]
fn fmt_sprintf_sprint_sprintln() {
    let mut body = println_exprs(vec![call_expr(
        "fmt.Sprintf",
        vec![ps("%d %s"), pi(7), ps("x")],
    )]);
    body.extend(println_exprs(vec![call_expr(
        "fmt.Sprint",
        vec![ps("a"), pi(1), pi(2), ps("b"), pb(true)],
    )]));
    body.extend(println_exprs(vec![call_expr(
        "fmt.Sprintln",
        vec![ps("a"), ps("b")],
    )]));
    assert_eq!(run_ok(&main_program(body)), "7 x\na1 2btrue\na b\n\n");
}

#[test]
fn fmt_printf_verbs() {
    let mut body = printf_stmt("%d %s %t %v\n", vec![pi(-42), ps("go"), pb(true), pnil()]);
    body.extend(printf_stmt(
        "%05d %+d %-4d|\n",
        vec![pi(42), pi(7), pi(3)],
    ));
    body.extend(printf_stmt(
        "%x %X %#x %o %b %c\n",
        vec![pi(255), pi(255), pi(255), pi(8), pi(5), pi(65)],
    ));
    body.extend(printf_stmt(
        "%q %q %U %%\n",
        vec![ps("a\nb"), pi(65), pi(65)],
    ));
    body.extend(printf_stmt(
        "%.2f %8.2f %-8.1f| %.3g\n",
        vec![pf(3.14159), pf(2.5), pf(1.25), pf(1234.5)],
    ));
    assert_eq!(
        run_ok(&main_program(body)),
        "-42 go true <nil>\n\
         00042 +7 3   |\n\
         ff FF 0xff 10 101 A\n\
         \"a\\nb\" 'A' U+0041 %\n\
         3.14     2.50 1.2     | 1.23e+03\n"
    );
}

#[test]
fn fmt_printf_missing_args_are_diagnosed_not_panicking() {
    let body = printf_stmt("%d %d %s\n", vec![pi(1)]);
    let out = run_ok(&main_program(body));
    assert!(out.contains("%!d(MISSING)"), "out={out:?}");
    assert!(out.contains("%!s(MISSING)"), "out={out:?}");
}

#[test]
fn float_default_formatting_matches_go_percent_v() {
    let args = vec![
        pf(2.0),
        pf(2.5),
        pf(1.0 / 3.0),
        pf(100000.0),
        pf(1000000.0),
        pf(0.0001),
        pf(0.00001),
    ];
    let body = println_stmt(args);
    assert_eq!(
        run_ok(&main_program(body)),
        "2 2.5 0.3333333333333333 100000 1e+06 0.0001 1e-05\n"
    );
}

#[test]
fn special_floats() {
    let mut body = println_exprs(vec![call_expr("math.NaN", vec![])]);
    body.extend(println_exprs(vec![call_expr("math.Inf", vec![pi(1)])]));
    body.extend(println_exprs(vec![call_expr("math.Inf", vec![pi(-1)])]));
    body.extend(println_exprs(vec![vec![pf(1.0), pf(0.0), bin("/")]]));
    assert_eq!(run_ok(&main_program(body)), "NaN\n+Inf\n-Inf\n+Inf\n");
}

#[test]
fn drop_expression_statement() {
    let body = vec![pi(1), pi(2), bin("+"), drop()];
    assert_eq!(run_ok(&main_program(body)), "");
}

// ---------------------------------------------------------------------------
// Arithmetic, bitwise, shifts and conversions
// ---------------------------------------------------------------------------

#[test]
fn integer_arithmetic_ops() {
    let mut body = Vec::new();
    for (a, b, op) in [
        (7, 3, "+"),
        (7, 3, "-"),
        (7, 3, "*"),
        (7, 3, "/"),
        (7, 3, "%"),
        (-7, 3, "/"),
        (-7, 3, "%"),
        (7, -3, "/"),
        (7, -3, "%"),
    ] {
        body.extend(println_exprs(vec![vec![pi(a), pi(b), bin(op)]]));
    }
    assert_eq!(
        run_ok(&main_program(body)),
        "10\n4\n21\n2\n1\n-2\n-1\n-2\n1\n"
    );
}

#[test]
fn integer_division_by_zero_is_a_runtime_error() {
    for op in ["/", "%"] {
        let body = vec![pi(1), pi(0), bin(op), drop()];
        let err = run_err(&main_program(body));
        assert!(err.contains("panic") && err.contains("divide by zero"), "{err}");
    }
}

#[test]
fn integer_overflow_wraps_instead_of_panicking() {
    let mut body = println_exprs(vec![vec![pi(i64::MAX), pi(1), bin("+")]]);
    body.extend(println_exprs(vec![vec![pi(i64::MIN), pi(-1), bin("/")]]));
    body.extend(println_exprs(vec![vec![pi(i64::MIN), pi(-1), bin("%")]]));
    body.extend(println_exprs(vec![vec![pi(1), pi(63), bin("<<")]]));
    body.extend(println_exprs(vec![vec![pi(1), pi(64), bin("<<")]]));
    body.extend(println_exprs(vec![vec![pi(-8), pi(1), bin(">>")]]));
    assert_eq!(
        run_ok(&main_program(body)),
        "-9223372036854775808\n-9223372036854775808\n0\n-9223372036854775808\n0\n-4\n"
    );
}

#[test]
fn bitwise_ops_and_unary() {
    let mut body = println_exprs(vec![vec![pi(0b1100), pi(0b1010), bin("&")]]);
    body.extend(println_exprs(vec![vec![pi(0b1100), pi(0b1010), bin("|")]]));
    body.extend(println_exprs(vec![vec![pi(0b1100), pi(0b1010), bin("^")]]));
    body.extend(println_exprs(vec![vec![
        pi(0b1100),
        pi(0b0100),
        bin("&^"),
    ]]));
    body.extend(println_exprs(vec![vec![pi(5), un("-")]]));
    body.extend(println_exprs(vec![vec![pi(5), un("+")]]));
    body.extend(println_exprs(vec![vec![pi(0), un("^")]]));
    body.extend(println_exprs(vec![vec![pb(true), un("!")]]));
    body.extend(println_exprs(vec![vec![pf(1.5), un("-")]]));
    assert_eq!(
        run_ok(&main_program(body)),
        "8\n14\n6\n8\n-5\n5\n-1\nfalse\n-1.5\n"
    );
}

#[test]
fn negative_shift_count_is_an_error() {
    let body = vec![pi(1), pi(-1), bin("<<"), drop()];
    let err = run_err(&main_program(body));
    assert!(err.contains("negative shift"), "{err}");
}

#[test]
fn shifts_respect_typed_width_and_negative_right_shift_is_arithmetic() {
    let mut body = println_exprs(vec![vec![pi(-8), pi(2), bin(">>")]]);
    let left: Vec<Instr> = call_expr("uint8", vec![pi(1)])
        .into_iter()
        .chain(vec![pi(8), bin("<<")])
        .collect();
    body.extend(println_exprs(vec![left]));
    let right: Vec<Instr> = call_expr("int8", vec![pi(-1)])
        .into_iter()
        .chain(vec![pi(1), bin(">>")])
        .collect();
    body.extend(println_exprs(vec![right]));
    assert_eq!(run_ok(&main_program(body)), "-2\n0\n-1\n");
}

#[test]
fn float_arithmetic_and_mixed_numeric() {
    let mut body = println_exprs(vec![vec![pf(7.0), pf(2.0), bin("/")]]);
    body.extend(println_exprs(vec![vec![pi(7), pf(2.0), bin("/")]]));
    body.extend(println_exprs(vec![vec![pf(7.5), pi(2), bin("*")]]));
    body.extend(println_exprs(vec![vec![pf(7.5), pi(2), bin("-")]]));
    body.extend(println_exprs(vec![vec![pf(-7.5), pi(2), bin("%")]]));
    body.extend(println_exprs(vec![vec![pf(1.5), pf(2.5), bin(">=")]]));
    body.extend(println_exprs(vec![vec![pi(3), pf(2.5), bin(">")]]));
    assert_eq!(
        run_ok(&main_program(body)),
        "3.5\n3.5\n15\n5.5\n-1.5\nfalse\ntrue\n"
    );
}

#[test]
fn numeric_casts_truncate_and_respect_widths() {
    let mut body = println_exprs(vec![call_expr("int", vec![pf(3.9)])]);
    body.extend(println_exprs(vec![call_expr("int", vec![pf(-3.9)])]));
    body.extend(println_exprs(vec![call_expr("float64", vec![pi(3)])]));
    body.extend(println_exprs(vec![call_expr("int8", vec![pi(200)])]));
    body.extend(println_exprs(vec![call_expr("uint8", vec![pi(300)])]));
    body.extend(println_exprs(vec![call_expr("byte", vec![pi(257)])]));
    body.extend(println_exprs(vec![call_expr("int16", vec![pi(40000)])]));
    body.extend(println_exprs(vec![call_expr("uint16", vec![pi(-1)])]));
    let mut cast = vec![ld("int32")];
    cast.extend(call_expr("uint32", vec![pi(-1)]));
    cast.push(call(1));
    body.extend(println_exprs(vec![cast]));
    assert_eq!(
        run_ok(&main_program(body)),
        "3\n-3\n3\n-56\n44\n1\n-25536\n65535\n-1\n"
    );
}

#[test]
fn typed_integer_arithmetic_wraps_and_prints_unsigned() {
    // var x int8 = 0; x = x + 127; x = x + 1 -> -128
    let mut body = vec![
        zero("int8"),
        bind(&["x"], true),
        ld("x"),
        pi(127),
        bin("+"),
        bind(&["x"], false),
        ld("x"),
        pi(1),
        bin("+"),
        bind(&["x"], false),
    ];
    body.extend(println_stmt(vec![ld("x")]));
    // uint(0) - 1
    let mut sub = call_expr("uint", vec![pi(0)]);
    sub.push(pi(1));
    sub.push(bin("-"));
    body.extend(println_exprs(vec![sub]));
    // uint64(-1)
    body.extend(println_exprs(vec![call_expr("uint64", vec![pi(-1)])]));
    // uint8(200) and uint8(200)+100
    body.extend(println_exprs(vec![call_expr("uint8", vec![pi(200)])]));
    let mut wrapped = call_expr("uint8", vec![pi(200)]);
    wrapped.push(pi(100));
    wrapped.push(bin("+"));
    body.extend(println_exprs(vec![wrapped]));
    assert_eq!(
        run_ok(&main_program(body)),
        "-128\n18446744073709551615\n18446744073709551615\n200\n44\n"
    );
}

#[test]
fn comparison_and_boolean_ops() {
    let mut body = Vec::new();
    for (a, b, op) in [
        (1, 2, "<"),
        (2, 2, "<="),
        (3, 2, ">"),
        (2, 2, ">="),
        (2, 2, "=="),
        (2, 3, "!="),
    ] {
        body.extend(println_exprs(vec![vec![pi(a), pi(b), bin(op)]]));
    }
    body.extend(println_exprs(vec![vec![pb(true), pb(false), bin("&&")]]));
    body.extend(println_exprs(vec![vec![pb(true), pb(false), bin("||")]]));
    body.extend(println_exprs(vec![vec![ps("a"), ps("b"), bin("<")]]));
    body.extend(println_exprs(vec![vec![ps("a"), ps("a"), bin("==")]]));
    assert_eq!(
        run_ok(&main_program(body)),
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\nfalse\ntrue\ntrue\ntrue\n"
    );
}

// ---------------------------------------------------------------------------
// Strings
// ---------------------------------------------------------------------------

#[test]
fn string_utf8_bytes_len_index_slice_concat_compare() {
    let mut body = Vec::new();
    body.extend(println_exprs(vec![call_expr("len", vec![ps("héllo")])]));
    body.extend(println_exprs(vec![vec![ps("héllo"), pi(1), idx()]]));
    body.extend(println_exprs(vec![vec![
        ps("héllo"),
        pnil(),
        pi(1),
        slice(),
    ]]));
    body.extend(println_exprs(vec![vec![
        ps("héllo"),
        pi(1),
        pi(3),
        slice(),
    ]]));
    body.extend(println_exprs(vec![vec![
        ps("héllo"),
        pi(3),
        pnil(),
        slice(),
    ]]));
    body.extend(println_exprs(vec![vec![ps("hé"), ps("llo"), bin("+")]]));
    body.extend(println_exprs(vec![vec![ps("abc"), ps("abd"), bin("<")]]));
    assert_eq!(
        run_ok(&main_program(body)),
        "6\n195\nh\né\nllo\nhéllo\ntrue\n"
    );
}

#[test]
fn string_slice_and_index_out_of_bounds_are_errors() {
    let cases = vec![
        vec![ps("abc"), pi(4), pnil(), slice(), drop()],
        vec![ps("abc"), pi(-1), idx(), drop()],
        vec![ps("abc"), pi(2), pi(1), slice(), drop()],
    ];
    for body in cases {
        let err = run_err(&main_program(body));
        assert!(err.contains("panic"), "{err}");
    }
}

#[test]
fn string_byte_and_rune_conversions() {
    let mut body = Vec::new();
    // b := []byte("hé")
    body.extend(call_expr("[]byte", vec![ps("hé")]));
    body.push(bind(&["b"], true));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("b")])]));
    body.extend(println_exprs(vec![vec![ld("b"), pi(0), idx()]]));
    body.extend(println_exprs(vec![vec![ld("b"), pi(1), idx()]]));
    body.extend(println_exprs(vec![vec![ld("b"), pi(2), idx()]]));
    body.extend(println_exprs(vec![call_expr("string", vec![ld("b")])]));
    // r := []rune("hé")
    body.extend(call_expr("[]rune", vec![ps("hé")]));
    body.push(bind(&["r"], true));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("r")])]));
    body.extend(println_exprs(vec![vec![ld("r"), pi(0), idx()]]));
    body.extend(println_exprs(vec![vec![ld("r"), pi(1), idx()]]));
    body.extend(println_exprs(vec![call_expr("string", vec![ld("r")])]));
    body.extend(println_exprs(vec![call_expr("string", vec![pi(65)])]));
    body.extend(println_exprs(vec![call_expr("string", vec![pi(0x1F600)])]));
    assert_eq!(
        run_ok(&main_program(body)),
        "3\n104\n195\n169\nhé\n2\n104\n233\nhé\nA\n😀\n"
    );
}

#[test]
fn string_index_assignment_is_an_error() {
    let body = vec![ps("abc"), pi(0), pi(65), store_idx(), drop()];
    assert!(run(&main_program(body)).is_err());
}

// ---------------------------------------------------------------------------
// Arrays, slices, append/copy/make
// ---------------------------------------------------------------------------

#[test]
fn array_literal_len_cap_index_store() {
    let mut body = vec![pi(1), pi(2), pi(3), list("[3]int", 3), bind(&["a"], true)];
    body.extend(println_stmt(vec![ld("a")]));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("a")])]));
    body.extend(println_exprs(vec![call_expr("cap", vec![ld("a")])]));
    body.extend(println_exprs(vec![vec![ld("a"), pi(1), idx()]]));
    body.extend(vec![ld("a"), pi(1), pi(9), store_idx(), drop()]);
    body.extend(println_stmt(vec![ld("a")]));
    assert_eq!(run_ok(&main_program(body)), "[1 2 3]\n3\n3\n2\n[1 9 3]\n");
}

#[test]
fn array_value_semantics_on_copy_and_assignment() {
    let mut body = vec![pi(1), pi(2), list("[2]int", 2), bind(&["a"], true)];
    body.extend(vec![ld("a"), bind(&["b"], true)]);
    body.extend(vec![ld("b"), pi(0), pi(9), store_idx(), drop()]);
    body.extend(println_stmt(vec![ld("a"), ld("b")]));
    body.extend(vec![
        zero("[2]int"),
        bind(&["c"], true),
        ld("a"),
        bind(&["c"], false),
        ld("c"),
        pi(1),
        pi(7),
        store_idx(),
        drop(),
    ]);
    body.extend(println_stmt(vec![ld("a"), ld("c")]));
    assert_eq!(run_ok(&main_program(body)), "[1 2] [9 2]\n[1 2] [1 7]\n");
}

#[test]
fn array_literal_pads_with_zero_and_supports_ellipsis_length() {
    let mut body = vec![pi(5), list("[4]int", 1), bind(&["a"], true)];
    body.extend(println_stmt(vec![ld("a")]));
    body.extend(vec![
        pi(1),
        pi(2),
        pi(3),
        list("[...]int", 3),
        bind(&["b"], true),
    ]);
    body.extend(println_stmt(vec![ld("b")]));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("b")])]));
    assert_eq!(run_ok(&main_program(body)), "[5 0 0 0]\n[1 2 3]\n3\n");
}

#[test]
fn array_equality_and_zero_value() {
    let mut body = vec![zero("[2]int"), bind(&["a"], true)];
    body.extend(println_stmt(vec![ld("a")]));
    body.extend(println_exprs(vec![vec![
        pi(1),
        pi(2),
        list("[2]int", 2),
        pi(1),
        pi(2),
        list("[2]int", 2),
        bin("=="),
    ]]));
    body.extend(println_exprs(vec![vec![
        pi(1),
        pi(2),
        list("[2]int", 2),
        pi(1),
        pi(3),
        list("[2]int", 2),
        bin("!="),
    ]]));
    assert_eq!(run_ok(&main_program(body)), "[0 0]\ntrue\ntrue\n");
}

#[test]
fn array_slicing_shares_backing_array() {
    let mut body = vec![pi(1), pi(2), pi(3), list("[3]int", 3), bind(&["a"], true)];
    body.extend(vec![ld("a"), pnil(), pi(2), slice(), bind(&["s"], true)]);
    body.extend(vec![ld("s"), pi(0), pi(8), store_idx(), drop()]);
    body.extend(println_stmt(vec![ld("a"), ld("s")]));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("s")])]));
    body.extend(println_exprs(vec![call_expr("cap", vec![ld("s")])]));
    assert_eq!(run_ok(&main_program(body)), "[8 2 3] [8 2]\n2\n3\n");
}

#[test]
fn slice_literal_len_cap_and_print() {
    let mut body = vec![pi(1), pi(2), pi(3), list("[]int", 3), bind(&["s"], true)];
    body.extend(println_stmt(vec![ld("s")]));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("s")])]));
    body.extend(println_exprs(vec![call_expr("cap", vec![ld("s")])]));
    assert_eq!(run_ok(&main_program(body)), "[1 2 3]\n3\n3\n");
}

#[test]
fn slices_share_backing_and_append_respects_len_and_cap() {
    let mut body = Vec::new();
    body.extend(call_expr("make", vec![ps("[]int"), pi(2), pi(4)]));
    body.push(bind(&["s"], true));
    body.extend(vec![ld("s"), pi(0), pi(1), store_idx(), drop()]);
    body.extend(vec![ld("s"), pi(1), pi(2), store_idx(), drop()]);
    body.extend(vec![ld("s"), pnil(), pnil(), slice(), bind(&["t"], true)]);
    body.extend(vec![ld("t"), pi(1), pi(7), store_idx(), drop()]);
    body.extend(println_stmt(vec![ld("s")]));
    body.extend(call_expr("append", vec![ld("t"), pi(3)]));
    body.push(bind(&["t"], false));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("s")])]));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("t")])]));
    body.extend(println_exprs(vec![call_expr("cap", vec![ld("t")])]));
    body.extend(println_stmt(vec![ld("t")]));
    body.extend(println_exprs(vec![call_expr(
        "append",
        vec![ld("t"), pi(4), pi(5)],
    )]));
    body.extend(println_stmt(vec![ld("s")]));
    body.extend(vec![zero("[]int"), bind(&["n"], true)]);
    body.extend(call_expr("append", vec![ld("n"), pi(9)]));
    body.push(bind(&["n"], false));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("n")])]));
    body.extend(println_exprs(vec![call_expr("cap", vec![ld("n")])]));
    assert_eq!(
        run_ok(&main_program(body)),
        "[1 7]\n2\n3\n4\n[1 7 3]\n[1 7 3 4 5]\n[1 7]\n1\n1\n"
    );
}

#[test]
fn nil_slice_behavior() {
    let mut body = vec![zero("[]int"), bind(&["s"], true)];
    body.extend(println_exprs(vec![call_expr("len", vec![ld("s")])]));
    body.extend(println_exprs(vec![call_expr("cap", vec![ld("s")])]));
    body.extend(println_stmt(vec![ld("s")]));
    body.extend(println_exprs(vec![vec![ld("s"), pnil(), bin("==")]]));
    body.extend(println_exprs(vec![vec![
        list("[]int", 0),
        pnil(),
        bin("=="),
    ]]));
    body.extend(call_expr("append", vec![ld("s"), pi(3), pi(4)]));
    body.push(bind(&["s"], false));
    body.extend(println_stmt(vec![ld("s")]));
    body.extend(println_exprs(vec![vec![ld("s"), pnil(), bin("==")]]));
    assert_eq!(
        run_ok(&main_program(body)),
        "0\n0\n[]\ntrue\nfalse\n[3 4]\nfalse\n"
    );
}

#[test]
fn slicing_slice_offsets_and_extends_to_cap() {
    let mut body = Vec::new();
    body.extend(call_expr("make", vec![ps("[]int"), pi(5), pi(5)]));
    body.push(bind(&["s"], true));
    for i in 0..5 {
        body.extend(vec![ld("s"), pi(i), pi(i * 10), store_idx(), drop()]);
    }
    body.extend(vec![ld("s"), pi(1), pi(3), slice(), bind(&["u"], true)]);
    body.extend(println_stmt(vec![ld("u")]));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("u")])]));
    body.extend(println_exprs(vec![call_expr("cap", vec![ld("u")])]));
    body.extend(vec![ld("u"), pnil(), pi(4), slice(), bind(&["v"], true)]);
    body.extend(println_stmt(vec![ld("v")]));
    assert_eq!(
        run_ok(&main_program(body)),
        "[10 20]\n2\n4\n[10 20 30 40]\n"
    );
    let bad = vec![
        pi(1),
        pi(2),
        list("[]int", 2),
        pi(0),
        pi(3),
        slice(),
        drop(),
    ];
    let err = run_err(&main_program(bad));
    assert!(err.contains("panic"), "{err}");
}

#[test]
fn make_zero_initializes_and_validates_bounds() {
    let mut body = Vec::new();
    body.extend(call_expr("make", vec![ps("[]int"), pi(3)]));
    body.push(bind(&["s"], true));
    body.extend(println_stmt(vec![ld("s")]));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("s")])]));
    body.extend(println_exprs(vec![call_expr("cap", vec![ld("s")])]));
    assert_eq!(run_ok(&main_program(body)), "[0 0 0]\n3\n3\n");

    let bad1 = call_stmt("make", vec![ps("[]int"), pi(-1)]);
    assert!(run(&main_program(bad1)).is_err());
    let bad2 = call_stmt("make", vec![ps("[]int"), pi(3), pi(2)]);
    assert!(run(&main_program(bad2)).is_err());
}

#[test]
fn append_multiple_values_and_array_element_copies() {
    let mut body = Vec::new();
    body.extend(call_expr("make", vec![ps("[]int"), pi(0), pi(2)]));
    body.push(bind(&["s"], true));
    body.extend(call_expr("append", vec![ld("s"), pi(1), pi(2)]));
    body.push(bind(&["s"], false));
    body.extend(println_stmt(vec![ld("s")]));
    body.extend(vec![pi(1), pi(2), list("[2]int", 2), bind(&["a"], true)]);
    body.extend(call_expr("append", vec![zero("[][]int"), ld("a")]));
    body.push(bind(&["as"], true));
    body.extend(vec![ld("a"), pi(0), pi(9), store_idx(), drop()]);
    body.extend(println_stmt(vec![ld("as")]));
    assert_eq!(run_ok(&main_program(body)), "[1 2]\n[[1 2]]\n");
}

#[test]
fn append_zero_values_returns_same_slice() {
    let mut body = call_expr("make", vec![ps("[]int"), pi(1), pi(3)]);
    body.push(bind(&["s"], true));
    body.extend(vec![ld("s"), pi(0), pi(5), store_idx(), drop()]);
    body.extend(call_expr("append", vec![ld("s")]));
    body.push(bind(&["t"], true));
    body.extend(println_stmt(vec![ld("t")]));
    body.extend(println_exprs(vec![call_expr("cap", vec![ld("t")])]));
    assert_eq!(run_ok(&main_program(body)), "[5]\n3\n");
}

#[test]
fn copy_builtin_handles_overlap_and_string_source() {
    let mut body = Vec::new();
    body.extend(call_expr("make", vec![ps("[]int"), pi(3)]));
    body.push(bind(&["dst"], true));
    body.extend(vec![
        ld("copy"),
        ld("dst"),
        pi(7),
        pi(8),
        list("[]int", 2),
        call(2),
    ]);
    body.push(bind(&["n"], true));
    body.extend(println_stmt(vec![ld("n"), ld("dst")]));
    body.extend(vec![
        pi(1),
        pi(2),
        pi(3),
        pi(4),
        list("[]int", 4),
        bind(&["s"], true),
    ]);
    body.push(ld("copy"));
    body.extend(vec![ld("s"), pi(1), pnil(), slice()]);
    body.extend(vec![ld("s"), pnil(), pi(3), slice()]);
    body.push(call(2));
    body.push(drop());
    body.extend(println_stmt(vec![ld("s")]));
    body.extend(call_expr("make", vec![ps("[]byte"), pi(3)]));
    body.push(bind(&["buf"], true));
    body.extend(call_expr("copy", vec![ld("buf"), ps("abc")]));
    body.push(drop());
    body.extend(println_exprs(vec![call_expr("string", vec![ld("buf")])]));
    assert_eq!(
        run_ok(&main_program(body)),
        "2 [7 8 0]\n[1 1 2 3]\nabc\n"
    );
}

#[test]
fn slice_nil_bounds_defaults() {
    let mut body = vec![pi(1), pi(2), pi(3), list("[]int", 3), bind(&["s"], true)];
    body.extend(println_exprs(vec![vec![ld("s"), pnil(), pi(2), slice()]]));
    body.extend(println_exprs(vec![vec![ld("s"), pi(1), pnil(), slice()]]));
    body.extend(println_exprs(vec![vec![
        ld("s"),
        pnil(),
        pnil(),
        slice(),
    ]]));
    assert_eq!(run_ok(&main_program(body)), "[1 2]\n[2 3]\n[1 2 3]\n");
}

#[test]
fn slice_bounds_errors_do_not_panic_host() {
    let cases = vec![
        vec![list("[]int", 0), pi(0), idx(), drop()],
        vec![
            pi(1),
            pi(2),
            list("[]int", 2),
            pi(-1),
            idx(),
            drop(),
        ],
        vec![
            pi(1),
            pi(2),
            list("[]int", 2),
            pi(5),
            pi(0),
            store_idx(),
            drop(),
        ],
        vec![
            pi(1),
            pi(2),
            list("[]int", 2),
            pi(0),
            pi(3),
            slice(),
            drop(),
        ],
    ];
    for c in cases {
        let err = run_err(&main_program(c));
        assert!(err.contains("panic"), "{err}");
    }
}

// ---------------------------------------------------------------------------
// Maps (make/Zero/Index/StoreIndex/len/delete)
// ---------------------------------------------------------------------------

#[test]
fn maps_basic_operations_and_sorted_printing() {
    let mut body = Vec::new();
    body.extend(call_expr("make", vec![ps("map[string]int")]));
    body.push(bind(&["m"], true));
    body.extend(vec![ld("m"), ps("b"), pi(2), store_idx(), drop()]);
    body.extend(vec![ld("m"), ps("a"), pi(1), store_idx(), drop()]);
    body.extend(println_stmt(vec![ld("m")]));
    body.extend(println_exprs(vec![vec![ld("m"), ps("a"), idx()]]));
    body.extend(println_exprs(vec![vec![ld("m"), ps("zzz"), idx()]]));
    body.extend(println_exprs(vec![call_expr("len", vec![ld("m")])]));
    body.extend(call_stmt("delete", vec![ld("m"), ps("a")]));
    body.extend(println_stmt(vec![ld("m")]));
    body.extend(println_exprs(vec![vec![ld("m"), ps("a"), idx()]]));
    assert_eq!(
        run_ok(&main_program(body)),
        "map[a:1 b:2]\n1\n0\n2\nmap[b:2]\n0\n"
    );
}

#[test]
fn nil_map_zero_behavior_and_assignment_error() {
    let mut body = vec![zero("map[string]int"), bind(&["m"], true)];
    body.extend(println_exprs(vec![call_expr("len", vec![ld("m")])]));
    body.extend(println_exprs(vec![vec![ld("m"), ps("x"), idx()]]));
    body.extend(println_stmt(vec![ld("m")]));
    assert_eq!(run_ok(&main_program(body)), "0\n0\nmap[]\n");

    let bad = vec![
        zero("map[string]int"),
        bind(&["m"], true),
        ld("m"),
        ps("x"),
        pi(1),
        store_idx(),
        drop(),
    ];
    let err = run_err(&main_program(bad));
    assert!(err.contains("nil map"), "{err}");
}

// ---------------------------------------------------------------------------
// Zero values and bounds
// ---------------------------------------------------------------------------

#[test]
fn zero_values_for_core_types() {
    let mut body = Vec::new();
    body.extend(vec![zero("int"), bind(&["a"], true)]);
    body.extend(vec![zero("float64"), bind(&["f"], true)]);
    body.extend(vec![zero("bool"), bind(&["b"], true)]);
    body.extend(vec![zero("string"), bind(&["s"], true)]);
    body.extend(vec![zero("[]int"), bind(&["sl"], true)]);
    body.extend(vec![zero("[2]int"), bind(&["arr"], true)]);
    let mut args = vec![
        vec![ld("a")],
        vec![ld("f")],
        vec![ld("b")],
        call_expr("fmt.Sprintf", vec![ps("%q"), ld("s")]),
        vec![ld("sl")],
        vec![ld("arr")],
    ];
    let mut all = Vec::new();
    let n = args.len();
    all.push(ld("fmt.Println"));
    for a in args.drain(..) {
        all.extend(a);
    }
    all.push(call(n));
    all.push(drop());
    body.extend(all);
    assert_eq!(run_ok(&main_program(body)), "0 0 false \"\" [] [0 0]\n");
}

// ---------------------------------------------------------------------------
// Scopes, bindings, control flow
// ---------------------------------------------------------------------------

#[test]
fn enter_leave_shadowing_and_bind_rules() {
    let mut body = vec![pi(1), bind(&["x"], true)];
    body.push(Instr::Enter);
    body.extend(vec![pi(2), bind(&["x"], true)]);
    body.extend(println_stmt(vec![ld("x")]));
    body.extend(vec![ld("x"), pi(10), bin("+"), bind(&["x"], false)]);
    body.extend(println_stmt(vec![ld("x")]));
    body.extend(vec![pi(5), bind(&["y"], true)]);
    body.extend(vec![pi(6), bind(&["y"], true)]);
    body.extend(println_stmt(vec![ld("y")]));
    body.push(Instr::Leave);
    body.extend(println_stmt(vec![ld("x")]));
    assert_eq!(run_ok(&main_program(body)), "2\n12\n6\n1\n");

    let bad = vec![
        Instr::Enter,
        pi(5),
        bind(&["y"], true),
        Instr::Leave,
        ld("y"),
        drop(),
    ];
    let err = run_err(&main_program(bad));
    assert!(err.contains("undefined"), "{err}");
}

#[test]
fn bind_assignment_updates_nearest_binding() {
    let mut body = vec![pi(1), bind(&["x"], true)];
    body.push(Instr::Enter);
    body.extend(vec![pi(2), bind(&["x"], true)]);
    body.push(Instr::Enter);
    body.extend(vec![pi(99), bind(&["x"], false)]);
    body.extend(println_stmt(vec![ld("x")]));
    body.push(Instr::Leave);
    body.extend(println_stmt(vec![ld("x")]));
    body.push(Instr::Leave);
    body.extend(println_stmt(vec![ld("x")]));
    assert_eq!(run_ok(&main_program(body)), "99\n99\n1\n");
}

#[test]
fn bind_blank_identifier_discards() {
    let mut body = vec![pi(10), pi(20), bind(&["_", "x"], true)];
    body.extend(println_stmt(vec![ld("x")]));
    body.extend(vec![pi(5), bind(&["_"], false)]);
    assert_eq!(run_ok(&main_program(body)), "20\n");
}

#[test]
fn jumps_and_loops_sum_one_to_ten() {
    let mut a = Asm::new();
    a.adds(vec![
        pi(0),
        bind(&["i"], true),
        pi(0),
        bind(&["sum"], true),
    ]);
    let loop_start = a.pos();
    a.adds(vec![ld("i"), pi(10), bin("<")]);
    let exit = a.jump_false();
    a.adds(vec![
        ld("sum"),
        ld("i"),
        bin("+"),
        bind(&["sum"], false),
    ]);
    a.adds(vec![ld("i"), pi(1), bin("+"), bind(&["i"], false)]);
    let back = a.jump();
    a.patch(back, loop_start);
    let end = a.pos();
    a.patch(exit, end);
    a.adds(println_stmt(vec![ld("sum")]));
    assert_eq!(run_ok(&main_program(a.finish())), "45\n");
}

#[test]
fn if_else_via_jump_and_jumpfalse() {
    let mut a = Asm::new();
    a.adds(vec![pi(7), bind(&["x"], true)]);
    a.adds(vec![ld("x"), pi(5), bin(">")]);
    let to_else = a.jump_false();
    a.adds(println_stmt(vec![ps("big")]));
    let to_end = a.jump();
    let else_pos = a.pos();
    a.patch(to_else, else_pos);
    a.adds(println_stmt(vec![ps("small")]));
    let end = a.pos();
    a.patch(to_end, end);
    assert_eq!(run_ok(&main_program(a.finish())), "big\n");
}

// ---------------------------------------------------------------------------
// Functions, closures, named results, recursion
// ---------------------------------------------------------------------------

#[test]
fn user_function_call_and_arguments() {
    let add = user_func(
        &["a", "b"],
        &[("", "int")],
        vec![ld("a"), ld("b"), bin("+"), ret(1)],
    );
    let mut body = println_exprs(vec![call_expr("add", vec![pi(2), pi(3)])]);
    body.extend(println_exprs(vec![call_expr("add", vec![pi(-1), pi(1)])]));
    let p = program_with(body, vec![("add", add)]);
    assert_eq!(run_ok(&p), "5\n0\n");
}

#[test]
fn named_results_zero_and_bare_return() {
    let f = user_func(&[], &[("x", "int"), ("s", "string")], vec![ret(0)]);
    let mut body = Vec::new();
    body.extend(call_expr("f", vec![]));
    body.push(bind(&["x", "s"], true));
    body.extend(println_exprs(vec![
        vec![ld("x")],
        call_expr("fmt.Sprintf", vec![ps("%q"), ld("s")]),
    ]));
    let p = program_with(body, vec![("f", f)]);
    assert_eq!(run_ok(&p), "0 \"\"\n");

    let g = user_func(
        &[],
        &[("x", "int")],
        vec![pi(3), bind(&["x"], false), ret(0)],
    );
    let body = println_exprs(vec![call_expr("g", vec![])]);
    let p = program_with(body, vec![("g", g)]);
    assert_eq!(run_ok(&p), "3\n");
}

#[test]
fn multiple_return_values_and_tuple_binding() {
    let pair = user_func(&[], &[("", "int"), ("", "int")], vec![pi(1), pi(2), ret(2)]);
    let forward = user_func(
        &[],
        &[("", "int"), ("", "int")],
        vec![ld("pair"), call(0), ret(1)],
    );
    let mut body = Vec::new();
    body.extend(call_expr("pair", vec![]));
    body.push(bind(&["a", "b"], true));
    body.extend(println_stmt(vec![ld("a"), ld("b")]));
    body.extend(call_expr("pair", vec![]));
    body.push(bind(&["c", "_"], true));
    body.extend(println_stmt(vec![ld("c")]));
    body.extend(call_expr("forward", vec![]));
    body.push(bind(&["x", "y"], true));
    body.extend(println_stmt(vec![ld("x"), ld("y")]));
    let p = program_with(body, vec![("pair", pair), ("forward", forward)]);
    assert_eq!(run_ok(&p), "1 2\n1\n1 2\n");
}

#[test]
fn named_results_multiple_and_return_values_assign_to_named() {
    let f = user_func(
        &[],
        &[("a", "int"), ("b", "string")],
        vec![pi(4), ps("x"), ret(2)],
    );
    let mut body = call_expr("f", vec![]);
    body.push(bind(&["a", "b"], true));
    body.extend(println_stmt(vec![ld("a"), ld("b")]));
    let p = program_with(body, vec![("f", f)]);
    assert_eq!(run_ok(&p), "4 x\n");
}

#[test]
fn closures_capture_environment_by_reference() {
    let inner = user_func(
        &[],
        &[("", "int")],
        vec![
            ld("x"),
            pi(1),
            bin("+"),
            bind(&["x"], false),
            ld("x"),
            ret(1),
        ],
    );
    let make_counter = user_func(
        &[],
        &[("", "func() int")],
        vec![
            Instr::Enter,
            pi(0),
            bind(&["x"], true),
            closure(inner),
            Instr::Leave,
            ret(1),
        ],
    );
    let mut body = Vec::new();
    body.extend(call_expr("makeCounter", vec![]));
    body.push(bind(&["c1"], true));
    body.extend(call_expr("makeCounter", vec![]));
    body.push(bind(&["c2"], true));
    body.extend(println_exprs(vec![vec![ld("c1"), call(0)]]));
    body.extend(println_exprs(vec![vec![ld("c1"), call(0)]]));
    body.extend(println_exprs(vec![vec![ld("c2"), call(0)]]));
    body.extend(println_exprs(vec![vec![ld("c1"), call(0)]]));
    let p = program_with(body, vec![("makeCounter", make_counter)]);
    assert_eq!(run_ok(&p), "1\n2\n1\n3\n");
}

#[test]
fn closure_survives_block_leave_and_shares_outer_variable() {
    let inner = user_func(
        &[],
        &[("", "int")],
        vec![
            ld("x"),
            pi(10),
            bin("+"),
            bind(&["x"], false),
            ld("x"),
            ret(1),
        ],
    );
    let mut body = vec![pi(1), bind(&["x"], true), Instr::Enter];
    body.extend(vec![pi(2), bind(&["x"], true)]);
    body.push(closure(inner));
    body.push(Instr::Leave);
    body.push(bind(&["f"], true));
    body.extend(println_stmt(vec![ld("x")]));
    body.extend(println_exprs(vec![vec![ld("f"), call(0)]]));
    body.extend(println_exprs(vec![vec![ld("f"), call(0)]]));
    assert_eq!(run_ok(&main_program(body)), "1\n12\n22\n");
}

#[test]
fn recursion_factorial_and_fibonacci() {
    let mut fact = Asm::new();
    fact.adds(vec![ld("n"), pi(1), bin("<=")]);
    let base_jump = fact.jump_false();
    fact.adds(vec![pi(1), ret(1)]);
    let recursive_pos = fact.pos();
    fact.patch(base_jump, recursive_pos);
    fact.adds(vec![
        ld("n"),
        ld("fact"),
        ld("n"),
        pi(1),
        bin("-"),
        call(1),
        bin("*"),
        ret(1),
    ]);
    let fact = user_func(&["n"], &[("", "int")], fact.finish());

    let mut fib = Asm::new();
    fib.adds(vec![ld("n"), pi(2), bin("<")]);
    let base_jump = fib.jump_false();
    fib.adds(vec![ld("n"), ret(1)]);
    let recursive_pos = fib.pos();
    fib.patch(base_jump, recursive_pos);
    fib.adds(vec![
        ld("fib"),
        ld("n"),
        pi(1),
        bin("-"),
        call(1),
        ld("fib"),
        ld("n"),
        pi(2),
        bin("-"),
        call(1),
        bin("+"),
        ret(1),
    ]);
    let fib = user_func(&["n"], &[("", "int")], fib.finish());

    let mut body = Vec::new();
    body.extend(println_exprs(vec![call_expr("fact", vec![pi(10)])]));
    body.extend(println_exprs(vec![call_expr("fib", vec![pi(10)])]));
    let p = program_with(body, vec![("fact", fact), ("fib", fib)]);
    assert_eq!(run_ok(&p), "3628800\n55\n");
}

#[test]
fn mutual_recursion() {
    let mut even = Asm::new();
    even.adds(vec![ld("n"), pi(0), bin("==")]);
    let j1 = even.jump_false();
    even.adds(vec![pb(true), ret(1)]);
    let r1 = even.pos();
    even.patch(j1, r1);
    even.adds(vec![ld("odd"), ld("n"), pi(1), bin("-"), call(1), ret(1)]);
    let even = user_func(&["n"], &[("", "bool")], even.finish());

    let mut odd = Asm::new();
    odd.adds(vec![ld("n"), pi(0), bin("==")]);
    let j2 = odd.jump_false();
    odd.adds(vec![pb(false), ret(1)]);
    let r2 = odd.pos();
    odd.patch(j2, r2);
    odd.adds(vec![ld("even"), ld("n"), pi(1), bin("-"), call(1), ret(1)]);
    let odd = user_func(&["n"], &[("", "bool")], odd.finish());

    let mut body = Vec::new();
    body.extend(println_exprs(vec![call_expr("even", vec![pi(10)])]));
    body.extend(println_exprs(vec![call_expr("even", vec![pi(7)])]));
    body.extend(println_exprs(vec![call_expr("odd", vec![pi(9)])]));
    let p = program_with(body, vec![("even", even), ("odd", odd)]);
    assert_eq!(run_ok(&p), "true\nfalse\ntrue\n");
}

#[test]
fn runaway_recursion_is_guarded() {
    let inf = user_func(&[], &[], vec![ld("inf"), call(0), drop(), ret(0)]);
    let body = vec![ld("inf"), call(0), drop()];
    let p = program_with(body, vec![("inf", inf)]);
    let err = run_err(&p);
    assert!(
        err.contains("panic") || err.contains("overflow") || err.contains("recursion"),
        "{err}"
    );
}

#[test]
fn runaway_loop_is_guarded() {
    let err = run_err(&main_program(vec![Instr::Jump(0)]));
    assert!(
        err.contains("limit") || err.contains("panic") || err.contains("runtime"),
        "{err}"
    );
}

// ---------------------------------------------------------------------------
// Defer, panic, recover, os.Exit
// ---------------------------------------------------------------------------

#[test]
fn defer_runs_lifo_and_arguments_evaluated_immediately() {
    let mut body = vec![pi(1), bind(&["x"], true)];
    body.extend(vec![ld("fmt.Println"), ps("first"), ld("x"), defer(2)]);
    body.extend(vec![ld("fmt.Println"), ps("second"), defer(1)]);
    body.extend(vec![pi(2), bind(&["x"], false)]);
    body.extend(println_stmt(vec![ps("body"), ld("x")]));
    body.push(ret(0));
    assert_eq!(run_ok(&main_program(body)), "body 2\nsecond\nfirst 1\n");
}

#[test]
fn defer_in_callee_and_caller_ordering() {
    let f = user_func(
        &[],
        &[],
        vec![
            ld("fmt.Println"),
            ps("f"),
            defer(1),
            ld("fmt.Println"),
            ps("d1"),
            defer(1),
            ld("fmt.Println"),
            ps("d2"),
            defer(1),
            ld("fmt.Println"),
            ps("f-body"),
            call(1),
            drop(),
            ret(0),
        ],
    );
    let mut body = vec![ld("fmt.Println"), ps("m-defer"), defer(1)];
    body.extend(call_stmt("f", vec![]));
    body.extend(println_stmt(vec![ps("after")]));
    body.push(ret(0));
    let p = program_with(body, vec![("f", f)]);
    assert_eq!(
        run_ok(&p),
        "f-body\nd2\nd1\nf\nafter\nm-defer\n"
    );
}

#[test]
fn defer_with_closure_runs_at_return() {
    let closure_fn = user_func(
        &[],
        &[],
        vec![ld("fmt.Println"), ps("closed"), call(1), drop(), ret(0)],
    );
    let mut body = vec![closure(closure_fn), defer(0)];
    body.extend(println_stmt(vec![ps("body")]));
    body.push(ret(0));
    assert_eq!(run_ok(&main_program(body)), "body\nclosed\n");
}

#[test]
fn named_results_modified_by_defer() {
    let inc_once = user_func(
        &[],
        &[],
        vec![ld("x"), pi(1), bin("+"), bind(&["x"], false), ret(0)],
    );
    let f = user_func(
        &[],
        &[("x", "int")],
        vec![
            pi(3),
            bind(&["x"], false),
            closure(inc_once.clone()),
            defer(0),
            ret(0),
        ],
    );
    let g = user_func(
        &[],
        &[("x", "int")],
        vec![closure(inc_once), defer(0), pi(5), ret(1)],
    );
    let mut body = Vec::new();
    body.extend(println_exprs(vec![call_expr("f", vec![])]));
    body.extend(println_exprs(vec![call_expr("g", vec![])]));
    let p = program_with(body, vec![("f", f), ("g", g)]);
    assert_eq!(run_ok(&p), "4\n6\n");
}

#[test]
fn panic_returns_error_string() {
    let mut body = vec![ld("panic"), ps("boom"), call(1), drop()];
    body.push(ret(0));
    let err = run_err(&main_program(body));
    assert!(err.contains("boom"), "{err}");
    assert!(err.contains("panic"), "{err}");
}

#[test]
fn panic_with_int_formats_value() {
    let mut body = vec![ld("panic"), pi(7), call(1), drop()];
    body.push(ret(0));
    let err = run_err(&main_program(body));
    assert!(err.contains("panic: 7"), "{err}");
}

#[test]
fn recover_in_defer_stops_panic_and_main_returns() {
    let deferred = user_func(
        &[],
        &[],
        vec![
            ld("fmt.Println"),
            ps("recovered:"),
            ld("recover"),
            call(0),
            call(2),
            drop(),
            ret(0),
        ],
    );
    let mut body = vec![closure(deferred), defer(0)];
    body.extend(vec![ld("panic"), ps("boom"), call(1), drop()]);
    body.extend(println_stmt(vec![ps("unreachable")]));
    body.push(ret(0));
    assert_eq!(run_ok(&main_program(body)), "recovered: boom\n");
}

#[test]
fn deferred_call_observing_panic_does_not_stop_it() {
    let noisy = user_func(
        &[],
        &[],
        vec![ld("fmt.Println"), ps("deferred"), call(1), drop(), ret(0)],
    );
    let mut body = vec![closure(noisy), defer(0)];
    body.extend(vec![ld("panic"), ps("original"), call(1), drop()]);
    body.push(ret(0));
    let err = run_err(&main_program(body));
    assert!(err.contains("original"), "{err}");
}

#[test]
fn panic_replaces_panic_in_defer() {
    let deferred = user_func(
        &[],
        &[],
        vec![ld("panic"), ps("secondary"), call(1), drop(), ret(0)],
    );
    let mut body = vec![closure(deferred), defer(0)];
    body.extend(vec![ld("panic"), ps("primary"), call(1), drop()]);
    body.push(ret(0));
    let err = run_err(&main_program(body));
    assert!(err.contains("secondary"), "{err}");
}

#[test]
fn os_exit_zero_stops_execution_and_skips_defers() {
    let mut body = vec![ld("fmt.Println"), ps("before"), call(1), drop()];
    body.extend(vec![ld("fmt.Println"), ps("deferred"), defer(1)]);
    body.extend(vec![ld("os.Exit"), pi(0), call(1), drop()]);
    body.extend(println_stmt(vec![ps("after")]));
    body.push(ret(0));
    assert_eq!(run_ok(&main_program(body)), "before\n");
}

#[test]
fn os_exit_nonzero_returns_error() {
    let mut body = vec![ld("os.Exit"), pi(3), call(1), drop()];
    body.push(ret(0));
    let err = run_err(&main_program(body));
    assert!(err.contains("exit status 3"), "{err}");
}

// ---------------------------------------------------------------------------
// Init / globals
// ---------------------------------------------------------------------------

#[test]
fn init_defines_globals_visible_from_main_and_functions() {
    let init = vec![Instr::Enter, pi(10), bind(&["g"], true), Instr::Leave];
    let read_g = user_func(&[], &[("", "int")], vec![ld("g"), ret(1)]);
    let mut body = println_stmt(vec![ld("g")]);
    body.extend(println_exprs(vec![call_expr("readG", vec![])]));
    body.extend(vec![pi(20), bind(&["g"], false)]);
    body.extend(println_stmt(vec![ld("g")]));
    body.extend(println_exprs(vec![call_expr("readG", vec![])]));
    let mut p = main_with_init(init, body);
    p.functions.insert("readG".to_string(), read_g);
    assert_eq!(run_ok(&p), "10\n10\n20\n20\n");
}

#[test]
fn init_runs_before_main_and_can_call_init_function_explicitly() {
    let init_fn = user_func(
        &[],
        &[],
        vec![ld("fmt.Println"), ps("init-fn"), call(1), drop(), ret(0)],
    );
    let main_fn = user_func(
        &[],
        &[],
        vec![ld("fmt.Println"), ps("main"), call(1), drop(), ret(0)],
    );
    let p = program_with(vec![], vec![("init", init_fn), ("main", main_fn)]);
    let p = Program {
        functions: p.functions,
        init: vec![ld("init"), call(0), drop()],
    };
    assert_eq!(run_ok(&p), "init-fn\nmain\n");
}

#[test]
fn global_function_value_stored_in_global() {
    let add = user_func(
        &["a", "b"],
        &[("", "int")],
        vec![ld("a"), ld("b"), bin("+"), ret(1)],
    );
    let init = vec![ld("add"), bind(&["f"], true)];
    let body = println_exprs(vec![vec![ld("f"), pi(4), pi(5), call(2)]]);
    let p = program_with(body, vec![("add", add)]);
    let p = Program {
        functions: p.functions,
        init,
    };
    assert_eq!(run_ok(&p), "9\n");
}

// ---------------------------------------------------------------------------
// Builtin packages: math, strings, strconv, min/max/clear
// ---------------------------------------------------------------------------

#[test]
fn math_builtins_and_constants() {
    let mut body = println_exprs(vec![call_expr("math.Sqrt", vec![pf(9.0)])]);
    body.extend(println_exprs(vec![call_expr(
        "math.Pow",
        vec![pf(2.0), pf(10.0)],
    )]));
    body.extend(println_exprs(vec![call_expr("math.Abs", vec![pf(-3.5)])]));
    body.extend(println_exprs(vec![call_expr("math.Floor", vec![pf(2.7)])]));
    body.extend(println_exprs(vec![call_expr("math.Ceil", vec![pf(2.1)])]));
    body.extend(println_exprs(vec![call_expr(
        "math.Max",
        vec![pf(2.0), pf(5.0)],
    )]));
    body.extend(println_exprs(vec![call_expr(
        "math.Min",
        vec![pf(2.0), pf(5.0)],
    )]));
    body.extend(println_stmt(vec![ld("math.Pi")]));
    assert_eq!(
        run_ok(&main_program(body)),
        "3\n1024\n3.5\n2\n3\n5\n2\n3.141592653589793\n"
    );
}

#[test]
fn strings_package_helpers() {
    let mut body = println_exprs(vec![call_expr("strings.ToUpper", vec![ps("héllo")])]);
    body.extend(println_exprs(vec![call_expr(
        "strings.Contains",
        vec![ps("hello"), ps("ell")],
    )]));
    body.extend(println_exprs(vec![call_expr(
        "strings.Index",
        vec![ps("chicken"), ps("ken")],
    )]));
    body.extend(println_exprs(vec![call_expr(
        "strings.Split",
        vec![ps("a,b,c"), ps(",")],
    )]));
    let mut join = vec![ld("strings.Join")];
    join.extend(call_expr("strings.Split", vec![ps("a,b,c"), ps(",")]));
    join.push(ps("-"));
    join.push(call(2));
    body.extend(println_exprs(vec![join]));
    body.extend(println_exprs(vec![call_expr(
        "strings.ReplaceAll",
        vec![ps("a-b-a"), ps("a"), ps("x")],
    )]));
    body.extend(println_exprs(vec![call_expr(
        "strings.TrimSpace",
        vec![ps("  hi \n")],
    )]));
    assert_eq!(
        run_ok(&main_program(body)),
        "HÉLLO\ntrue\n4\n[a b c]\na-b-c\nx-b-x\nhi\n"
    );
}

#[test]
fn strconv_helpers_with_tuple_returns() {
    let mut body = println_exprs(vec![call_expr("strconv.Itoa", vec![pi(-42)])]);
    body.extend(call_expr("strconv.Atoi", vec![ps("123")]));
    body.push(bind(&["n", "err"], true));
    body.extend(println_exprs(vec![
        vec![ld("n")],
        vec![ld("err"), pnil(), bin("==")],
    ]));
    body.extend(call_expr("strconv.Atoi", vec![ps("abc")]));
    body.push(bind(&["n2", "_"], true));
    body.extend(println_exprs(vec![vec![ld("n2"), pnil(), bin("==")]]));
    body.extend(println_exprs(vec![call_expr(
        "strconv.FormatBool",
        vec![pb(true)],
    )]));
    assert_eq!(
        run_ok(&main_program(body)),
        "-42\n123 true\nfalse\ntrue\n"
    );
}

#[test]
fn min_max_builtins() {
    let mut body = println_exprs(vec![call_expr("min", vec![pi(3), pi(1), pi(2)])]);
    body.extend(println_exprs(vec![call_expr("max", vec![pi(3), pi(1), pi(2)])]));
    body.extend(println_exprs(vec![call_expr("min", vec![ps("b"), ps("a")])]));
    body.extend(println_exprs(vec![call_expr(
        "max",
        vec![pf(1.5), pf(2.5)],
    )]));
    assert_eq!(run_ok(&main_program(body)), "1\n3\na\n2.5\n");
}

#[test]
fn clear_builtin_clears_slices() {
    let mut body = vec![pi(1), pi(2), list("[]int", 2), bind(&["s"], true)];
    body.extend(call_stmt("clear", vec![ld("s")]));
    body.extend(println_stmt(vec![ld("s")]));
    assert_eq!(run_ok(&main_program(body)), "[0 0]\n");
}

// ---------------------------------------------------------------------------
// Invalid bytecode / defensive behavior
// ---------------------------------------------------------------------------

#[test]
fn missing_main_is_an_error() {
    let p = Program::default();
    assert!(run(&p).is_err());
}

#[test]
fn invalid_jump_target_is_an_error() {
    let err = run_err(&main_program(vec![Instr::Jump(9999)]));
    assert!(
        err.contains("jump") || err.contains("invalid") || err.contains("pc"),
        "{err}"
    );
}

#[test]
fn stack_underflow_is_an_error() {
    for body in [
        vec![bin("+"), drop()],
        vec![un("-"), drop()],
        vec![drop()],
        vec![pi(1), bind(&["a", "b"], true)],
        vec![call(1), drop()],
        vec![pnil(), defer(1)],
        vec![pi(1), pi(2), call(1), drop()],
    ] {
        assert!(run(&main_program(body.clone())).is_err(), "body={body:?}");
    }
}

#[test]
fn unknown_names_and_bad_operations_are_errors() {
    for body in [
        vec![ld("doesNotExist"), drop()],
        vec![pi(1), pi(2), idx(), drop()],
        vec![ps("x"), pi(5), idx(), drop()],
        vec![ld("undefined_fn"), call(0), drop()],
        vec![pi(1), pi(0), bin("<<<"), drop()],
        vec![pi(1), pb(true), bin("+"), drop()],
        vec![Instr::Leave],
        vec![Instr::Enter, Instr::Leave, Instr::Leave],
    ] {
        assert!(run(&main_program(body.clone())).is_err(), "body={body:?}");
    }
}

#[test]
fn wrong_function_arity_is_an_error() {
    let f = user_func(&["a"], &[("", "int")], vec![ld("a"), ret(1)]);
    let p = program_with(call_stmt("f", vec![pi(1), pi(2)]), vec![("f", f)]);
    let err = run_err(&p);
    assert!(err.contains("argument") || err.contains("arity"), "{err}");
}

#[test]
fn code_running_off_the_end_returns_normally() {
    let empty = main_program(vec![]);
    assert_eq!(run_ok(&empty), "");
    let with_output = main_program(println_stmt(vec![ps("ok")]));
    assert_eq!(run_ok(&with_output), "ok\n");
}

#[test]
fn malformed_list_and_index_errors_do_not_panic() {
    for body in [
        vec![list("[]int", 2), drop()],
        vec![
            pi(1),
            pi(2),
            list("[]int", 2),
            pi(5),
            idx(),
            drop(),
        ],
        vec![
            pi(1),
            pi(2),
            list("[2]int", 2),
            pi(-1),
            idx(),
            drop(),
        ],
        vec![
            pi(1),
            pi(2),
            list("[2]int", 2),
            pi(0),
            pi(3),
            slice(),
            drop(),
        ],
    ] {
        assert!(run(&main_program(body.clone())).is_err(), "body={body:?}");
    }
}
