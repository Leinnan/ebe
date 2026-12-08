# Flecs native sources

The files under `flecs/` are verbatim from
[SanderMertens/flecs v4.2.0](https://github.com/SanderMertens/flecs/tree/6566d4b7bdc597d0b74d5e0a4104d4ae6ac49402).
They retain the upstream [MIT license](flecs/LICENSE).

| Upstream path | SHA-256 |
| --- | --- |
| `distr/flecs.c` | `56aad77cf5f9c958425a1fc0a5e53ef03f32f9e93f81fcb7c41bc409c2615a60` |
| `distr/flecs.h` | `5cb63ed919653774b50371128c6908560f90a7fdfb7ca3f7e0fe1e0e30f6a76f` |
| `LICENSE` | `5f89f3edd5d1e458cd48509818e23b57d85869f7d57d0ebe31bcfd3a73e5dd60` |

The package selects the OS implementation, cached queries, systems, and pipeline
add-ons. Ebe compiles native sources at `-O2` and this package selects `FLECS_NDEBUG`
for both Ebe build profiles. `bridge.c` keeps the descriptor and iterator layouts
on the C side. The two sides of the binding share pointers, scalar IDs, and callbacks.

To update Flecs, replace the three upstream files, update the version and hashes,
check the bridge and FFI declarations against the new header, and run the package
tests and movement example on the supported targets.
