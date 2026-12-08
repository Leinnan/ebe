# gl

OpenGL 3.3 core and OpenGL ES 3.0 (WebGL 2) for Ebe: the part of the API both share, so one
renderer runs on the desktop and in the browser. The functions keep their C names in `ffi`
(calls go in `unchecked`), the constants drop the `GL_` (`gl::TEXTURE_2D`), and safe values
sit on top:

| | |
|---|---|
| `Texture` | 2D textures, cube maps, 2D arrays and 3D textures of a `Format` (`Rgba8`, `Srgba8` for colour, `Rgba16F`, `R16F`, …), with mips, `set_filter`, `set_wrap` and partial uploads (`update`, `update_layer`); `Texture::white()` is a 1×1 white one. |
| `Buffer`, `VertexArray` | Vertex, index and uniform buffers, and the attribute layout that reads them. |
| `Program` | A vertex and a fragment shader linked, attribute locations (`ATTRIB_POSITION` and the rest) bound before linking, uniforms set by location. |
| `Target` | A framebuffer with colour textures and a depth texture or renderbuffer, or multisampled, with `blit_to` for resolves; `read_pixels` for captures. |
| `State` | Blending, depth, culling and the viewport, cached and set together; `set_blend`, `set_depth`, `clear`, and `reset_2d_state` for a 2D batch. |
| `GpuTimer` | A ring of `TIME_ELAPSED` queries (`EXT_disjoint_timer_query_webgl2` in the browser) for GPU timings that do not stall. |

`gl::glsl(source)` puts the platform's `#version` line in front of a shader: GLSL 3.30 on the
desktop, GLSL ES 3.00 with high precision in the browser. Write shaders once in the dialect
both share.

A GL context must be current on the calling thread first: `gamekit_sdl::open_window` makes
one, or `sdl3::GlContext::new(window)` for a program that opens its own window.

```toml
[dependencies]
gl = { path = "../../vendor/gl" }
```

Built on it: [`engine3d_sdl`](../engine3d_sdl) (3D), [`canvas`](../canvas) (2D and debug 3D)
and [`imgui_sdl3_gl`](../imgui_sdl3_gl).
