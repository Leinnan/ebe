# SDL's API, described

`sdl3_api.json` describes the functions, structs, unions, enumerations, typedefs and constants
of SDL's headers (`../SDL/include/SDL3`): C types as the headers write them, enumeration and
macro values as a C program printed them, and the first paragraph of each declaration's
documentation. `crates/ebe-engine/tests/c_bindings` turns it into `src/sys/ffi.ebe` and
`src/enums.ebe`. See `../README.md` for how it is made.
