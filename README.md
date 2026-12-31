# rgo

rgo is a Rust compiler and bytecode runtime for a subset of Go. It reads a single Go file and can run it immediately or save the compiled instructions for later execution. Building rgo requires a Rust 2024 toolchain and a C compiler for the Tree-sitter Go grammar. The CLI and the default tests run without a Go installation.

## Try it

From the repository root, run these commands.

```sh
cargo build --locked
target/debug/rgo check tests/go/helloworld.go
target/debug/rgo run tests/go/helloworld.go
target/debug/rgo build tests/go/helloworld.go -o target/hello.rgo
target/debug/rgo exec target/hello.rgo
```

Both execution commands print `hello, world`. The `.rgo` file contains JSON bytecode. The format can change between versions. Use the same version of rgo to build and execute it.

## Tests

```sh
cargo test --locked
cargo test --test ported
cargo test --test go
```

[tests/ported.rs](tests/ported.rs) adapts 22 checks from the Go compiler tests into Rust assertions. Each test identifies the upstream source and supplies a small Go program to the public API. [tests/go](tests/go) contains unchanged fixtures from Go 1.26.2 and the [Go license](tests/go/LICENSE). The Rust harness compares output byte for byte for `// run`, including the final newline. For `// errorcheck` it checks diagnostic locations and regular expressions. The VM and compiler also have direct unit tests.

To try additional cases, point the optional test at a file or a directory containing supported single-file tests.

```sh
RGO_TEST_TREE=tests/go cargo test --test go external_test_tree -- --ignored
```

The harness also recognizes bare `// compile`. Compiler flags, multi-file test directories, build constraints and architecture-specific checks are outside its scope. The entire upstream Go suite is much larger than the cases covered here.

## Architecture

- [Compiler](src/compiler.rs) parses Go with Tree-sitter, resolves names, evaluates constants and emits stack instructions. The [type checker](src/types.rs) checks a subset of Go's static rules.
- [Bytecode](src/ir.rs) holds package initialization code and function bodies. Branches use instruction indices. A closure carries a function body and captures its lexical environment at execution time.
- [Runtime](src/runtime.rs) executes package initialization followed by `main`. It maintains call frames, lexical scopes, result values and deferred calls. The public entry points are `rgo::compile(&str)` and `rgo::run(&Program)`. Execution collects output in a string and returns an error on failure.

## Scope

This is an experimental single-file compiler. Its core features include functions and closures, named and multiple results, assignments, control flow, arrays and slices, and deferred calls. It implements selected built-ins and library functions directly in Rust. There is no general package loader, Go standard library, native code generator, goroutine scheduler or tracing garbage collector.

Type checking, numeric precision, byte strings and formatting have known gaps. Some invalid programs can pass `check`, and some unsupported operations are diagnosed only during execution. The VM limits instruction count and recursion depth. Run trusted inputs only.
