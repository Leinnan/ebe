# input_sim for Ebe

Input simulation: the package presses keys, keyboard shortcuts and media keys, and types
Unicode text, in the program that has the keyboard focus, as if the user typed. Macro pads,
launchers, accessibility tools and test tools use it. It works on macOS, Windows and Linux
(X11), through each system's own interface, and needs nothing installed.

```toml
[dependencies]
input_sim = { vendor = true }
```

```rust
use input_sim;
use input_sim::{Key, Shortcut};

fn main() -> Result<(), String> {
    Shortcut::parse("mod+shift+s")?.press()?;   // Save As: Command on macOS, Control elsewhere
    input_sim::type_text("Grüße 👋")?;
    input_sim::tap(Key::VolumeUp)?;
    Ok(())
}
```

## What is in it

| Item | What |
|---|---|
| `Key` | A key, named by what it types on a US layout: `Letter('a')`, `Digit(4)`, `F(5)`, `Enter`, the arrows, the modifiers, punctuation, and six media keys. `Key::from_name("pgup")` reads a name. |
| `Shortcut` | Modifiers and a key. `Shortcut::parse("ctrl+alt+t")` reads one, and `press` presses the modifiers, taps the key and releases the modifiers. `mod` means Command on macOS and Control elsewhere. |
| `key_down`, `key_up`, `tap` | Press, release, or press and release one key. |
| `type_text` | Types any text, whatever the keyboard layout. |
| `is_trusted` | Returns whether the system lets the program send input. |

Letter, digit and punctuation keys are found by the character they type on the current
keyboard layout, so `Shortcut::parse("mod+z")` presses Command-Z on a French layout too,
where Z is not where it is on a US keyboard. On macOS the layout is read on the main thread
only. A program that sends input from another thread uses the layout that the main thread
last read, or a US layout before that.

## How each system sends input

| System | Interface | Notes |
|---|---|---|
| macOS | CoreGraphics events (`CGEventPost`), AppKit's system-defined events for media keys | The user allows the app in System Settings > Privacy & Security > Accessibility. `is_trusted(true)` opens the request. |
| Windows | `SendInput` | Input does not reach a program that runs as administrator unless the sending program does too. |
| Linux | The XTest extension of the X server | `libX11.so.6` and `libXtst.so.6` are loaded while the program runs. In a Wayland session the input reaches only programs that run through XWayland. |

Until the user allows it on macOS, every function returns an error that names the setting.
macOS attributes the permission to the app that started the program: the program's own
bundle, or the terminal it runs in.

On Linux, `type_text` puts each character on one of 16 key codes that the layout leaves
empty, presses it and keeps the character there for later calls. A text with more than 16
different characters changes key codes it already used, after a 20 ms pause each time. The
receiving program must handle its events during that pause. The spare key codes are cleared
when the program exits.

On iOS, Android and in the browser every function returns an error.

## Example

`examples/keys` presses a shortcut or types text after three seconds, which leaves time to
click into the receiving program:

```sh
ebe run --example keys -- press mod+shift+4
ebe run --example keys -- type "Hello"
```
