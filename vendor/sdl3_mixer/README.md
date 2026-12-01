# SDL_mixer for Ebe

[SDL_mixer](https://github.com/libsdl-org/SDL_mixer) 3.2.4 plays sounds and music, mixing as
many as play at once. It is built from the unmodified sources in `native/SDL_mixer` with the
package, on top of [`vendor/sdl3`](../sdl3).

```toml
[dependencies]
sdl3 = { path = "../../vendor/sdl3" }
sdl3_mixer = { path = "../../vendor/sdl3_mixer" }
```

```rust
use sdl3_mixer;
use sdl3_mixer::{Mixer, Track};

sdl3::init(sdl3::INIT_AUDIO)?;
sdl3_mixer::init()?;
let mixer = Mixer::open_default()?;
let jump = mixer.load("assets/jump.wav", true)?;    // short: decoded now
let music = mixer.load("assets/theme.ogg", false)?; // long: decoded as it plays
let track = Track::new(mixer)?;
track.set_audio(music);
track.play(-1);                                     // loops for ever
// when the player jumps
mixer.play(jump);
```

* `Mixer::open_default()` plays on the speakers; `Mixer::open_memory(spec)` mixes into memory
  when asked with `generate(bytes)`, for tests and for writing sound to files.
* `load(path, predecode)` and `load_bytes(bytes)` load a sound or music file; `sine_wave(hz,
  amplitude, ms)` makes a tone. `Audio::duration_ms`.
* `mixer.play(audio)` plays a sound once, on a track of its own. A `Track` plays one sound at
  a time with its own volume (`set_gain`) and loops (`play(loops)`), and `stop(fade_ms)`,
  `pause`, `resume`, `is_playing`.
* `mixer.set_gain`, `mixer.stop_all(fade_ms)`.
* All of the C API is in `sdl3_mixer::sys` under the C names (tags, groups, spatial audio,
  metadata, decoders), and its constants in the package without `MIX_`.

## Formats

The decoders that need no other library: WAV, AIFF, VOC and AU, Ogg Vorbis (through
stb_vorbis), MP3 (dr_mp3), FLAC (dr_flac) and MIDI (Timidity, which needs GUS patches to
play). Opus, libvorbis, libFLAC, mpg123, WavPack, tracker modules (libxmp), GME and
FluidSynth are left out. `ebe.toml` lists what SDL_mixer's CMake build compiles with these
choices.

The declarations in `src/sys/ffi.ebe` and `src/enums.ebe` are generated from
`native/api/sdl3_mixer_api.json`, as vendor/sdl3's are (see its `native/README.md`).
SDL_mixer is under the zlib licence (`native/SDL_mixer/LICENSE.txt`). Of the decoders it
bundles, stb_vorbis and dr_mp3/dr_flac are public domain or MIT, and Timidity is under the
Artistic License (`native/SDL_mixer/src/timidity/COPYING`).
