# sdl3::sys

Package `sdl3::sys` of the library `sdl3` 3.4.20. Import it with `use sdl3::sys;`.

SDL's C API under its C names. Prefer the safe functions of `sdl3`.

## Generated bindings

The C library's own functions and constants, under their C names. Prefer the safe API above where it covers what you need.

- `pub fn SDL_Init(flags: u32) -> bool`: Initialize the SDL library. See SDL_Quit.
