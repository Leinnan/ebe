# Box3D's API, described

`box3d_api.json` describes the functions, structs, unions, enumerations, typedefs and
constants of Box3D's headers (`../box3d/include/box3d`): C types as the headers write them,
enumeration and macro values as a C program printed them, and the first paragraph of each
declaration's documentation. `crates/ebe-engine/tests/c_bindings` turns it into
`src/sys/ffi.ebe`, `src/enums.ebe` and `native/shim/inline.c`.

It is made with clang, on macOS, when Box3D is updated:

    EBE_DUMP_BOX3D_API=1 cargo test -p ebe-engine --test box3d dump_api -- --ignored
    UPDATE_EXPECT=1 cargo test -p ebe-engine --test box3d

Macros that depend on the length unit a program sets (`B3_LINEAR_SLOP`, `B3_HUGE`, ...) or on
how Box3D is compiled are left out.
