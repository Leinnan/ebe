# What vendor/lua builds, and where it comes from

## `lua`

The `.c` and `.h` files of Lua 5.4.8 (lua.org) as the `lua-src` crate 550.0.0 ships them in
`lua-5.4.8/`, unmodified. Left out: `lua.c` and `luac.c` (the programs), `linit.c` (which
opens every library) and the libraries a sandboxed script must not reach, `liolib.c`,
`loslib.c`, `loadlib.c` and `ldblib.c`. `LICENSE` is the notice at the end of `lua.h`; Lua
is MIT licensed.

`ebe.toml` defines `luai_makeseed(L)=0`, which fixes the seed of string hashes (Lua takes it
from the clock and from addresses), so that `pairs` visits a table with string keys in the
same order on every run.

## `ebe_lua.c`

The package's own C side: the sandbox (`ebe_lua_new` opens the base, coroutine, table,
string, math and utf8 libraries, removes `dofile` and `loadfile`, wraps `load` to take text
only and seeds `math.random`), the one dispatcher every registered Ebe function is called
through, protected versions of what can run a metamethod, the instruction budget, and the
macros of `lua.h` as functions. `src/ffi.ebe` declares what the package uses of it and of
`lua.h`.

To update, replace the files of `lua/` with those of a newer 5.4 release (leaving out the
same files), check `lua.h` for changed signatures, `LUA_REGISTRYINDEX` (`LUAI_MAXSTACK`) and
`luai_makeseed`, and change the version in `ebe.toml`, both READMEs and `LICENSE`.
