# wgpu for Ebe

[WebGPU](https://www.w3.org/TR/webgpu/) for the desktop, phones and the browser, under an API
shaped like Rust's [wgpu](https://wgpu.rs). On the desktop, iOS and Android it is wgpu itself
(Vulkan, Metal, Direct3D 12, OpenGL), through its C library
[wgpu-native](https://github.com/gfx-rs/wgpu-native) 29.0.1.1, built from Rust source with the
package. In a browser it is the browser's own WebGPU, through Dawn's
[emdawnwebgpu](https://github.com/google/dawn/tree/main/src/emdawnwebgpu). Both sit behind
the same C header, `webgpu.h`, so one program runs on both.

```toml
[dependencies]
wgpu = { path = "../../vendor/wgpu" }
```

```rust
use wgpu;

const SHADER: str = "
@vertex fn vs(@location(0) at: vec2f) -> @builtin(position) vec4f {
    return vec4f(at, 0.0, 1.0);
}

@fragment fn fs() -> @location(0) vec4f {
    return vec4f(1.0, 0.5, 0.0, 1.0);
}
";

fn main() -> Result<(), wgpu::Error> {
    let instance = wgpu::Instance::new();
    let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions::new())?;
    let device = adapter.request_device(&wgpu::DeviceDescriptor::new())?;
    let queue = device.queue();

    // a texture to draw to, and three corners
    let format = wgpu::TextureFormat::RGBA8Unorm;
    let target = device.create_texture(&wgpu::TextureDescriptor::new(64, 64, format, wgpu::TEXTURE_USAGE_RENDER_ATTACHMENT | wgpu::TEXTURE_USAGE_COPY_SRC));
    let view = target.view();
    let corners = [-0.5f32, -0.5, 0.5, -0.5, 0.0, 0.5];
    let vertices = device.create_buffer_init("corners", wgpu::BUFFER_USAGE_VERTEX, wgpu::bytes_of(corners.as_slice()));

    // a mistake in the WGSL is an `Err` with the compiler's message
    let shader = device.create_shader_module("triangle", SHADER)?;
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: "triangle",
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: "vs",
            constants: [].as_slice(),
            buffers: [wgpu::VertexBufferLayout::new(8, [wgpu::VertexAttribute::new(0, wgpu::VertexFormat::Float32x2, 0)].as_slice())].as_slice(),
        },
        primitive: wgpu::PrimitiveState::new(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::new(),
        fragment: Some(wgpu::FragmentState { module: &shader, entry_point: "fs", constants: [].as_slice(), targets: [wgpu::ColorTargetState::new(format)].as_slice() }),
    })?;

    let encoder = device.create_command_encoder("frame");
    {
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor::new([wgpu::RenderPassColorAttachment::clear(&view, wgpu::Color::black())].as_slice()));
        pass.set_pipeline(&pipeline);
        pass.set_vertex_buffer(0, &vertices, 0, wgpu::WHOLE_SIZE);
        pass.draw(3, 1, 0, 0);
    }

    // read the picture back: a row of 64 RGBA texels is 256 bytes
    let readback = device.create_buffer(&wgpu::BufferDescriptor::new(64 * 64 * 4, wgpu::BUFFER_USAGE_MAP_READ | wgpu::BUFFER_USAGE_COPY_DST));
    encoder.copy_texture_to_buffer(&wgpu::TexelCopyTextureInfo::new(&target), &wgpu::TexelCopyBufferInfo::new(&readback, 256), wgpu::Extent3d::new(64, 64));
    queue.submit(encoder.finish());
    readback.map(&device, wgpu::MAP_MODE_READ, 0, readback.size())?;
    let texels = readback.mapped_range(0, readback.size());
    let middle = (32 * 64 + 32) * 4;
    println("the middle is ({}, {}, {})", texels[middle], texels[middle + 1], texels[middle + 2]);
    readback.unmap();
    Ok(())
}
```

That prints `the middle is (255, 128, 0)`, with no window. A window's surface comes from
[`vendor/wgpu_sdl3`](../wgpu_sdl3/README.md); `vendor/wgpu_sdl3/examples/triangle` draws to one, on the
desktop, on a phone and on a page.

## Building

**Desktop.** wgpu-native is built from the Rust sources in `native/wgpu-native` the first
time a project that uses the package is built, through `[native.desktop.cargo]` (see *Rust
libraries through `cargo`* in `docs/packages-and-native.md`). That needs:

- Rust (https://rustup.rs) and, the first time, wgpu's dependencies from crates.io;
- libclang, because the crate's build script reads the C headers with bindgen:
  `xcode-select --install` on macOS, `apt install libclang-dev` or `dnf install clang-devel`
  on Linux, LLVM on Windows (with `LIBCLANG_PATH` naming its `bin` directory when it is not
  found).

The first build takes a minute or two; later builds reuse the archive (37 MB, of which a
small program keeps about 10 MB). `EBE_CARGO_TARGET_DIR` names a target directory several
projects share, so that each does not build wgpu anew. A program may use this package and
another built from Rust, such as `vendor/iroh`.

wgpu picks the system's own API: Metal on macOS, Direct3D 12 on Windows, Vulkan on Linux.
`EBE_WGPU_BACKEND=vulkan|metal|dx12|gl` in the environment of the program asks for another,
and `Instance::with_backends` does the same in code.

**Phones.** `--target ios`, `ios-sim` and `android` build the same crate for the phone,
through `[native.ios.cargo]` and `[native.android.cargo]`: Metal on iOS, Vulkan (or OpenGL
ES where there is no Vulkan) on Android. Beside the above that needs the Rust standard
library of the target: `rustup target add aarch64-apple-ios aarch64-apple-ios-sim
aarch64-linux-android`. `ebe doctor --target ios` (or `android`) says whether it is there.

**Browser.** `ebe build --target wasm32-emscripten` compiles one C++ file of emdawnwebgpu
and links its JavaScript; there is no Rust in a browser build. The page needs a browser with
WebGPU: where it has none, `Instance::request_adapter` gives `Error::NoAdapter` with the
browser's message. The package links with `-sASYNCIFY`, which is how a request can wait for
its answer (below).

It is built and tested here on macOS (Metal), in the iOS simulator (Metal), on the Android
emulator (Vulkan) and in Chrome. Linux and Windows have not been built yet.

`native/VENDORED.md` says what was copied from where, and how to update either side.

## How Rust's wgpu maps

| Rust `wgpu` | Here | |
|---|---|---|
| `Instance::new(&desc)` | `Instance::new()` | The backends come from `EBE_WGPU_BACKEND`, or `Instance::with_backends(bits)` (desktop). |
| `instance.request_adapter(&options).await` | `instance.request_adapter(&options)?` | Waits for the answer. `RequestAdapterOptions::new()` has WebGPU's defaults; `compatible_surface` is an `Option<&Surface>`. |
| `adapter.request_device(&desc).await` | `adapter.request_device(&desc)?` | Gives the `Device`; `device.queue()` gives its `Queue`. |
| `adapter.get_info()`, `limits()`, `features()` | `info()`, `limits()`, `has_feature(..)`, `features()` | Features are WebGPU's `FeatureName`s; wgpu's own are `NativeFeature`s (desktop). |
| `wgpu::Limits` | `Limits` | Every limit of the header, in snake case. `Limits::unset()` asks for nothing. |
| `device.create_buffer(&desc)` | the same | `BufferDescriptor::new(size, usage)`. |
| `DeviceExt::create_buffer_init` | `device.create_buffer_init(label, usage, bytes)` | `bytes_of(slice)` and `bytes_of_one(&value)` give the bytes of plain values. |
| `buffer.slice(..).map_async(mode, callback)` | `buffer.map(&device, mode, offset, size)?` | Waits. `buffer.map_async(..)` gives a `MapRequest` to ask later (`is_done()`, `result()`), while `device.poll(false)` or the browser runs it. |
| `slice.get_mapped_range()` | `buffer.mapped_range(offset, size)` | A `[u8]` (`mapped_range_mut` a `[mut u8]`), good until `unmap()`. |
| `device.create_texture(&desc)`, `texture.create_view(&desc)` | the same | `TextureDescriptor::new(w, h, format, usage)`; `texture.view()` is the default view. |
| `device.create_sampler(&desc)` | the same | `SamplerDescriptor::new()` is nearest, `linear()` is trilinear. |
| `device.create_shader_module(desc)` | `device.create_shader_module(label, wgsl)?` | WGSL only. A compile error is the `Err`. |
| `BindGroupLayoutEntry { binding, visibility, ty, count }` | `BindGroupLayoutEntry::uniform(..)`, `storage(..)`, `sampler(..)`, `texture(..)`, `depth_texture(..)`, ... | Or the struct with a `BindingType`. No binding arrays. |
| `BindGroupEntry { binding, resource }` | `BindGroupEntry::buffer(..)`, `buffer_range(..)`, `sampler(..)`, `texture(..)` | |
| `device.create_render_pipeline(&desc)` | `device.create_render_pipeline(&desc)?` | A pipeline that does not fit its shader is the `Err`. `layout: None` takes the layout from the shader (`get_bind_group_layout`). |
| `device.create_compute_pipeline(&desc)` | `device.create_compute_pipeline(&desc)?` | |
| `encoder.begin_render_pass(&desc)` | the same | `RenderPassColorAttachment::clear(&view, color)` and `load(&view)`. The pass ends when it is dropped, or at `end()`. |
| `pass.set_bind_group(i, &group, &offsets)` | the same | |
| `pass.set_vertex_buffer(slot, buffer.slice(..))` | `pass.set_vertex_buffer(slot, &buffer, offset, size)` | `WHOLE_SIZE` for the rest of the buffer. |
| `pass.draw(vertices, instances)` | `pass.draw(vertices, instances, first_vertex, first_instance)` | Counts and starts, as in the C API, where Rust has ranges. |
| `queue.submit([encoder.finish()])` | `queue.submit(encoder.finish())` | `submit_all(Vec<CommandBuffer>)` for several. |
| `queue.write_buffer`, `write_texture` | the same | |
| `device.poll(PollType::Wait)` | `device.poll(true)` | In a browser it lets the page run for a moment instead. `queue.wait_idle(&device)?` waits for everything submitted. |
| `device.push_error_scope`, `pop_error_scope().await` | `push_error_scope(filter)`, `pop_error_scope()` | The latter an `Option<Error>`. `pop_error_scopes(count)` ends several with one wait and gives each one's answer, in the order they were pushed. |
| `device.on_uncaptured_error(handler)` | `device.take_errors()`, `error_count()`, `set_errors_printed(bool)` | See *Errors*. |
| `instance.create_surface(window)` | `instance.create_surface(label, SurfaceSource::..)` | From a system's window handle; `vendor/wgpu_sdl3` does it for an SDL window. |
| `surface.get_current_texture()?` | `surface.current_texture()` | A `CurrentTexture`: `Ready { texture, suboptimal }`, `Timeout`, `Outdated`, `Lost`, `Occluded`, `Failed`. |
| `frame.present()` | `surface.present()` | Does nothing in a browser, which shows the canvas when the program lets the page run. |

Each of these types holds an object of the C library, gives it back when dropped, and makes
another holder of the same object with `clone()`. A descriptor is a plain struct with a `new`
that sets WebGPU's defaults, for struct update syntax:
`TextureDescriptor { mip_level_count: 4, ..TextureDescriptor::new(256, 256, format, usage) }`.
Enumerations (`TextureFormat::RGBA8Unorm`) and flag constants (`BUFFER_USAGE_VERTEX`,
`TEXTURE_USAGE_COPY_SRC`, `SHADER_STAGE_FRAGMENT`) are generated from the header and keep
its spelling.

### Not wrapped

Render bundles, external textures, binding arrays, asynchronous pipeline creation and
wgpu-native's other extensions (push constants, multi-draw, shader languages other than
WGSL) have no safe form. `wgpu::sys` is the whole C API, both headers, and every holder gives
its C object with `raw()`.

### A pipeline cache

`webgpu.h` has no pipeline cache, and without one a Vulkan driver compiles every pipeline
again in each run: seconds of a phone's start-up. The package's copy of wgpu-native adds two
functions for it (`wgpuDeviceSetPipelineCacheEbe`, `wgpuDevicePipelineCacheDataEbe`,
`native/VENDORED.md`), and `Device::set_pipeline_cache(data)` and
`Device::pipeline_cache_data()` are their safe form: give the device what the last run saved
before the first pipeline is made, and save what it holds later. The device needs
`NativeFeature::PipelineCache`, which Vulkan has; elsewhere `set_pipeline_cache` is false.
Not in the browser. ebegine's `AppDesc::pipeline_cache` does all this for an app.

wgpu-native 29 leaves some functions of `webgpu.h` unimplemented, and a call to one ends the
program: `wgpuInstanceWaitAny`, every `wgpu*SetLabel`, the two `Create*PipelineAsync`,
`wgpuShaderModuleGetCompilationInfo`, `wgpuBufferGetMapState`, `wgpuDeviceGetAdapterInfo` and
a few more, listed in `src/sys/sys.ebe`. The safe layer calls none of them (a test reads
wgpu-native's sources to check), so labels are given in descriptors only.

## Errors

A call that WebGPU does not allow (a validation error) does not stop the program and does
not fail where it is made: WebGPU reports it to the device later. The device keeps the
errors: each is printed to the standard error unless `set_errors_printed(false)`,
`take_errors()` gives those that have come (the first 64), and `error_count()` how many
there were in all, which a program can check once a frame or at the end of a test.

Three calls answer at once, because their errors are the ones programs read:
`create_shader_module` and the two pipeline constructors return a `Result` whose `Err` is
the validation message, with the place in the WGSL. Each does so with an error scope of its
own, which costs a wait of one turn in a browser; these are calls for loading, not for the
middle of a frame.

`device.lost()` says whether the device is gone, with the reason.

## Waiting, and the browser

WebGPU answers some requests later: an adapter, a device, a mapped buffer, a popped error
scope. On the desktop the answer has come by the time the call returns, or comes while the
package polls the device. In a browser it comes only when the program gives the page its
turn, so the package sleeps a millisecond at a time (Emscripten's ASYNCIFY) until it does.
Only a program's main thread can wait this way.

The browser differs in a few more ways:

- a surface's formats are not sRGB (`BGRA8Unorm`, `RGBA8Unorm`, `RGBA16Float`): for sRGB
  output configure the surface with the sRGB format in `view_formats` and make the view in
  it, which `wgpu_sdl3::WindowSurface` does;
- Chrome's WGSL compiler (Tint) and wgpu's (naga) word their errors differently and differ
  at the edges of the language, so test shaders on both;
- `Queue::timestamp_period()` is 1, `Instance::with_backends`, `set_log_level` and the
  `NativeFeature`s do not exist.

## Tests

```bash
cargo test -p ebe-engine --test wgpu        # bindings, struct layouts, type checks
# builds wgpu; draws into textures and into a window
EBE_CARGO_TARGET_DIR=$PWD/target/iroh-cargo cargo test -p ebe-engine --test wgpu -- --ignored
EMSDK=~/emsdk just test-web wgpu            # the same programs in headless Chrome
```

`just test-vendor` runs the second with the other vendored libraries' tests.
