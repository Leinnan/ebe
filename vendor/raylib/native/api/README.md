# raylib's API, described

`raylib_api.json` and `rlgl_api.json` describe the functions, structs and enumerations of
`../raylib/src/raylib.h` and `../raylib/src/rlgl.h`. They are the output of raylib's own
parser, `tools/rlparser/rlparser.c` from the raylib 6.2 repository, run on the vendored
headers:

```sh
cc -O1 -o rlparser rlparser.c
./rlparser -i ../raylib/src/raylib.h -o raylib_api.json -f JSON -d RLAPI
./rlparser -i ../raylib/src/rlgl.h -o rlgl_api.json -f JSON -d RLAPI -t "RLGL IMPLEMENTATION"
```

`raylib_api.json` is the same file raylib ships in `tools/rlparser/output`.
`crates/ebe-engine/tests/raylib_bindings` turns both into `src/ffi.ebe`, `src/structs.ebe`
and `src/enums.ebe`; regenerate them after updating raylib with
`UPDATE_EXPECT=1 cargo test -p ebe-engine --test raylib`.
