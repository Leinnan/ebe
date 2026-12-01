# Language tests

Tests of the Ebe language and compiler written in Ebe: each package under `src/` holds the
tests of one part of the language. Run them here with `ebe test`, or from the repository with
`cargo test -p ebe-engine --test ebe_suites`, which also runs them with the LLVM backend when
the compiler is built with it.

Tests of the core library live next to its code in `core/`, as `*_test.ebe` files. What a
test cannot check from inside a program (compile errors, exit codes, the tools) stays in
`crates/*/tests`.
