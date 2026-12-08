# What vendor/tracy builds, and where it comes from

## `tracy`

`LICENSE` (3-clause BSD) and `public/` of wolfpld/tracy at tag `v0.15.0` (commit
`f2a4f2529e7e71844c9e434b877770a21ecf7587`, 2026-11-05), unmodified: the client, its
headers, and the copies of libbacktrace, LZ4, rpmalloc and moodycamel's queue it includes.
Left out: `public/TracyClient.F90` (the Fortran bindings) and everything outside `public/`
(the GUI, the capture and export tools, the manual).

`ebe.toml` compiles only `public/TracyClient.cpp`, which `#include`s the other `.cpp` files of
the client, as Tracy's manual recommends. The C API is `public/tracy/TracyC.h`;
`src/sys/sys.ebe` declares the part of it the package uses, and a test checks those names
against the header.

To update, replace `LICENSE` and `public/` with those of a newer release (and delete
`TracyClient.F90` again), check `TracyC.h` for changed signatures, and change the version in
`ebe.toml`, both READMEs and the doc comments of `src/`: the GUI that connects has to be the
same minor version.

## `stub/stub.c`

Empty definitions of the functions `tracy::sys` declares, compiled instead of Tracy for the
browser (`[native.emscripten]`), where Tracy does not run. `tracy::ENABLED` is false there, so
nothing calls them; they let a program that uses the package link. The same test checks that
the file defines every declared function and nothing else.
