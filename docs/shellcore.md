# Shared app cores with `shellcore`

This guide covers `vendor/shellcore`, Ebe's package for sharing one application core between
Swift, Kotlin and C# apps. It is for programmers who want the state and rules of an app in Ebe
and a native user interface on each platform.

## Terms

- The **core** is the Ebe code. It holds the state and decides what happens. It does not draw.
- A **shell** is the native app around the core, for example a SwiftUI app. It draws the screen.
- An **event** is an input to the core, such as a tap or the response to a request.
- An **effect** is a request for work outside the core, such as an HTTP request. The core returns
  effects as data.
- The **view** is the data that the shell draws. The core computes it from its state.
- A **view delta** holds only the parts of the view that changed since the last one.

## How a call flows

1. The shell sends an event. The core's `update` function changes its model and returns a
   `Command`, which is a list of effects.
2. The core runs some effects itself, on its own threads. The shell receives the other effects.
3. The shell performs each effect and sends the result back to the core. The result becomes a new
   event.
4. After a `Render` effect, the shell reads the view delta and updates its view model.

The generated bindings do steps 2 to 4. The code of the app sends events, draws the view model
and implements the effects that are specific to the app.

## Defining a core

Put the types and the `App` implementation in a package under `src/`, such as `src/news/`.

```ebe
use shellcore::app::{App, Command, CoreConfig, Handlers, Operation, Registry, Render};
use shellcore::http;

/// What happens in the app.
#[reflect]
pub enum Event {
    /// The user asked for the list again.
    Refresh,
    /// The response of the server.
    Loaded(Result<http::Response, http::Error>),
    /// The user opened a story.
    Open(u64),
    /// Shares the story that is open.
    Share,
    /// Whether the user shared it.
    Shared(bool),
    /// Counts the words of the story that is open.
    Count,
    /// The number of words.
    Counted(u32),
}

/// The work that `update` asks for.
#[reflect]
pub enum Effect {
    Render(Render),
    Http(http::Request),
    Share(Share),
    CountWords(CountWords),
}

/// Shows the share sheet. The shell implements it.
#[reflect]
pub struct Share {
    pub text: String,
}

impl Operation for Share {
    /// Whether the user shared the text.
    type Output = bool;
}

/// Counts words. A handler in the core implements it.
#[reflect]
pub struct CountWords {
    pub text: String,
}

impl Operation for CountWords {
    type Output = u32;
}

/// What the shell draws.
#[reflect]
pub struct View {
    pub status: String,
    #[bridge(key = "id")]
    pub stories: Vec<Story>,
}

/// One row of the list.
#[reflect]
pub struct Story {
    pub id: u64,
    pub title: String,
}

pub struct Model {
    status: String,
    stories: Vec<Story>,
    open: Option<u64>,
}

impl Model {
    fn open_title(&self) -> String {
        let open = match self.open {
            Some(id) => id,
            None => return String::new(),
        };
        for story in self.stories.iter() {
            if story.id == open {
                return story.title.clone();
            }
        }
        String::new()
    }
}

#[copy]
pub struct NewsApp {}

impl Default for NewsApp {
    fn default() -> NewsApp {
        NewsApp {}
    }
}

impl App for NewsApp {
    type Event = Event;
    type Model = Model;
    type View = View;
    type Effect = Effect;

    fn init(&self) -> Model {
        Model { status: String::from("Ready"), stories: Vec::new(), open: None }
    }

    fn update(&self, event: Event, model: &mut Model) -> Command<Effect, Event> {
        match event {
            Event::Refresh => http::get("https://example.invalid/stories")
                .send(Effect::Http, Event::Loaded)
                .tagged("stories"),
            Event::Loaded(result) => {
                model.status = match result {
                    Ok(response) => format("HTTP {}", response.status),
                    Err(_) => String::from("no connection"),
                };
                Command::render(Effect::Render)
            }
            Event::Open(id) => {
                model.open = Some(id);
                Command::render(Effect::Render)
            }
            Event::Share => Command::ask(Effect::Share(Share { text: model.open_title() }), Event::Shared),
            Event::Shared(done) => {
                if done {
                    model.status = String::from("Shared");
                }
                Command::render(Effect::Render)
            }
            Event::Count => Command::ask(
                Effect::CountWords(CountWords { text: model.open_title() }),
                Event::Counted,
            ),
            Event::Counted(words) => {
                model.status = format("{} words", words);
                Command::render(Effect::Render)
            }
        }
    }

    fn view(&self, model: &Model) -> View {
        View { status: model.status.clone(), stories: model.stories.clone() }
    }

    fn operations(r: &mut Registry) {
        r.op::<Render>();
        r.op::<http::Request>();
        r.op::<Share>();
        r.op::<CountWords>();
    }

    fn handlers(&self, handlers: &mut Handlers, _config: &CoreConfig) {
        handlers.parallel::<CountWords>(count_words);
    }
}

fn count_words(operation: CountWords) -> u32 {
    let mut words: u32 = 0;
    for _ in operation.text.as_str().split_whitespace() {
        words += 1;
    }
    words
}
```

`#[reflect]` lets the binding generator read a type. `#[bridge(key = "id")]` names the field that
identifies a row, so that a view delta carries only the rows that changed.

The root file of the package exports one C function:

```ebe
use news::NewsApp;
use shellcore::bridge;

#[export("shellcore_app")]
pub fn app() -> *u8 {
    bridge::bridge::<NewsApp>()
}
```

`ebe.toml` builds a dynamic and a static library, and names the header of the C interface:

```toml
[dependencies]
shellcore = { vendor = true }

[lib]
kind = ["dynamic", "static"]
name = "news_core"
header = "../../vendor/shellcore/native/shellcore.h"

[bin.bindgen]
package = "bindgen"
```

## Commands

| Function | Effect of the returned command |
|---|---|
| `Command::done()` | nothing |
| `Command::render(Effect::Render)` | asks the shell to read the view |
| `Command::notify(effect)` | one effect that has no result |
| `Command::ask(effect, map)` | one effect with one result, which `map` turns into an event |
| `Command::stream(effect, map)` | one effect with any number of results |
| `Command::cancel(tag)` | stops the open effects that have this tag |
| `command.tagged(tag)` | tags the effects and cancels older ones with the same tag |
| `first.and(second)`, `Command::all(list)` | the effects of several commands |
| `command.map_event(wrap)` | wraps each result event, to compose feature modules |

The `map` function of `ask` is a closure, so it can capture what the result belongs to:

```ebe
Event::Open(id) => http::get(url.as_str())
    .send(Effect::Http, |result| Event::Loaded { id, result }),
```

`App::start` returns the effects to run when the core starts, such as reading stored data.

## Effects

Each variant of the `Effect` enum holds one operation type. An operation implements
`shellcore::app::Operation`, whose `Output` type is the type of the result. Register each
operation in `App::operations`, with `stream` for one that has many results.

These operations are built in:

| Operation | Purpose | Performed by |
|---|---|---|
| `shellcore::app::Render` | read the view again | the generated bindings |
| `shellcore::http::Request` | HTTP request | the generated bindings |
| `shellcore::sse::Request` | stream of server-sent events (SSE) | the generated bindings |
| `shellcore::kv::Op` | stored keys and values | the core, on `core::fs` |
| `shellcore::time::Op` | current time and timers | the core |
| `shellcore::random::Request` | random bytes | the core |
| `shellcore::log::Entry` | log line | the core |

`kv` needs a directory in `CoreConfig::storage_dir`. Without one, each request returns an error.
A timer that is canceled never fires.

An app adds an operation in one of two ways:

- **The shell performs it.** Register the operation and do nothing else. The generator adds a
  method for it to an interface that the app must implement. A missing method is a compile error
  in the native project.
- **The core performs it.** Register a handler in `App::handlers`. `serial` runs requests one at
  a time in order. `parallel` runs them on a thread pool. `delayed` returns a result after a
  delay.

A handler registered for a built-in operation replaces the built-in one.

## Generating the bindings

Add a `[bin.bindgen]` program, here `src/bindgen/main.ebe`:

```ebe
use core::process;
use news::NewsApp;
use shellcore::bindgen;

fn main(args: Vec<String>) {
    if let Err(message) = bindgen::run::<NewsApp>(args.as_slice(), "News", "news_core") {
        eprintln("bindgen: {}", message);
        process::exit(1);
    }
}
```

```sh
ebe run --bin bindgen -- \
  --swift shells/apple/generated \
  --kotlin shells/android/generated \
  --csharp shells/windows/generated
```

`--compose` makes the Kotlin view model hold Jetpack Compose state. `--fixtures` also writes a
check that each language encodes sample values as Ebe does. Run the generator again after a type
changes. A core rejects bindings that were generated for other types.

The generator fails with the path of the field for a type that a host language cannot hold, such
as a nested `Option` or a map whose keys are not scalars. Doc comments on the types, fields and
variants appear in the generated code.

### Using the bindings

The generated class is named after the app, here `NewsCore`. It owns the core, performs the
effects and keeps `view` current. Create it and call it on the user interface thread.

| | Swift | Kotlin | C# |
|---|---|---|---|
| Create | `try NewsCore(effects:)` | `NewsCore(main, effects)` | `new NewsCore(effects)` |
| Send an event | `core.send(.open(7))` | `core.send(NewsEvent.Open(7))` | `core.Send(new NewsEvent.Open(7))` |
| View model | `@Observable` | Compose state, or `onChange` | `INotifyPropertyChanged`, `ObservableCollection` |
| Effect with a result | `async` method | method with a `reply` function | method that returns a `Task` |
| Release | automatic | `close()` | `Dispose()` |

For the `Share` operation of the example, a Swift app implements:

```swift
final class Sharer: NewsEffects {
    func share(_ request: NewsShare) async -> Bool {
        // show the share sheet, and return whether the user shared
    }
}
```

The bindings use `URLSession`, `HttpURLConnection` and `HttpClient` for HTTP and server-sent
events. A Kotlin app loads the library with `System.loadLibrary` before it creates the core.

## Testing and replay

`shellcore::testing::AppTester` runs an app inside `ebe test`. It performs no effects. The test
checks each effect and supplies its result.

```ebe
use shellcore::http;
use shellcore::testing::{AppTester, replay};

#[test]
fn a_refresh_shows_the_status() {
    let mut tester = AppTester::new(NewsApp {});
    tester.record();
    let ids = tester.send(Event::Refresh);
    match tester.effect(ids[0]) {
        Some(Effect::Http(request)) => assert_eq(request.url.as_str(), "https://example.invalid/stories"),
        _ => assert(false),
    }
    let response: Result<http::Response, http::Error> =
        Ok(http::Response { status: 200, headers: Vec::new(), body: Vec::new() });
    let _ = tester.resolve(ids[0], &response).unwrap();
    assert_eq(tester.view().status.as_str(), "HTTP 200");

    let recording = tester.recording().unwrap();
    let replayed = replay::<NewsApp>(NewsApp {}, recording.as_slice()).unwrap();
    assert_eq(replayed.view().status.as_str(), "HTTP 200");
}
```

A **recording** lists every event and result of a session. A shell turns recording on with
`ShellcoreConfig(record: true)` and reads it with `recording()`. `replay` runs a recording
against the same types in a test.

## Panic recovery

Every call into the core runs inside `core::panic::catch`. After a panic, the core does the
following:

1. It keeps the recording that ended in the panic. `crashRecording()` returns it.
2. It discards the model and the open effects, builds a new model and runs `App::start`.
3. It returns the status `SHELLCORE_RESET` with the panic message.

The generated bindings stop their open effects, call `onReset` and draw the new view. An app
that sends an event at launch sends it again in `onReset`. A response that arrives for an effect
of the old model is ignored.

Destructors and `defer` blocks do not run for the unwound frames, so the old model leaks. See
[Catching panics](language/errors.md#catching-panics).

A response that does not decode and a panic in a handler are reported through `onError`.

## Wire format and C interface

Events, effects, results and views are MessagePack, as `core::msgpack` writes it. A struct is an
array of its fields. An enum variant is its name, with its value if it has one.
`#[msgpack(bytes)]` writes a `Vec<u8>` as MessagePack binary data.

`native/shellcore.h` declares the C functions. The generated bindings call them, so an app in
Swift, Kotlin or C# does not. On Android, `native/jni.c` connects them to Kotlin. Log output of
the core goes to `os_log` on Apple platforms, logcat on Android and `OutputDebugString` on
Windows.

## Bundling for native apps

`ebe bundle` packages the library for each platform. See
[Bundling libraries](packages-and-native/layout.md#bundling-libraries).

- `ebe bundle --backend llvm --release`, then the same command with `--target ios-sim` and with
  `--target ios`, writes one `apple/release/news_core.xcframework` for macOS, the iOS simulator
  and iOS. Swift imports it as `news_core`.
- `ebe bundle --target android --backend llvm --release` writes
  `jniLibs/arm64-v8a/libnews_core.so` and `include/shellcore.h`.
- On Windows, `ebe bundle --backend llvm --release` writes a folder with `news_core.dll`.

## Examples

`examples/feed_reader/` is a feed reader with a local server and apps for macOS, iOS, Android
and Windows. It uses every feature in this guide. `examples/notes_core/` is a smaller app whose
console programs check the C, Swift, Kotlin and C# bindings in the tests of the compiler.

## Performance

`examples/notes_core/` measures a view with 10,000 rows. On macOS arm64 with the LLVM backend in
release mode (`ebe run --bin bench --release --backend llvm`):

| Step | Time | Size sent to the shell |
|---|---|---|
| First view | 0.4 ms | |
| First view delta (the whole view) | 3.0 ms | 636,779 bytes |
| Edit of one row in `update` | 0.005 ms | |
| Second view | 0.3 ms | |
| Second view delta (one changed row) | 3.6 ms | 59,702 bytes |

The second delta is mostly the list of the 10,000 row keys. A keyed list sends all of its keys
whenever it changes.

## Current limits

- Android and the iOS simulator are built for arm64 only.
- There are no bindings for a web shell.
- There is no WebSocket operation. Use server-sent events for a stream from a server.
- A panic that the core recovers from leaks the old model.
- Two `shellcore` libraries in one Android app have the same JNI function names, so they cannot
  be used together.
- `ebe bundle` builds the macOS library for the macOS version of the machine that runs it.
