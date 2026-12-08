# Lua for Ebe

[Lua](https://www.lua.org) 5.4.8, built from source with the package, with a layer that keeps
Lua's errors out of Ebe's frames. Scripts run sandboxed, call the functions a program
registers and hold handles to its values; what they keep comes out as plain data for saves.
Quests, dialogue conditions and mods are the usual uses.

```toml
[dependencies]
lua = { path = "../../vendor/lua" }
```

```rust
use lua::{Call, Doc, State, Value};

let state = State::new();
let place = state.kind("Location", "A place on the world map.");
let get_name = |call: &mut Call| -> Result<i32, String> {
    let id = call.handle(1, place)?;
    call.returns(Value::Str(format("place {}", id)))
};
state.getter(place, "name", Doc::new("What it is called.").returns("string"), get_name);
let location = |call: &mut Call| -> Result<i32, String> {
    let id = call.int(1)?;
    call.returns(call.lua.handle(place, id as u64))
};
state.register("World.location", Doc::new("The place numbered `id`.").param("id", "integer").returns("Location"), location)?;
let name = state.run("return World.location(3).name", "example")?;    // "place 3"
```

- A `State` is an interpreter, closed when it is dropped; it dereferences to a `Lua`, a copy
  of which every callback gets in its `Call`. `run`, `load`, `globals`, `global` and
  `set_global` do what they say.
- A `Value` is nil, a boolean, an integer, a float, a string, a `Table`, a `Function`, a
  `Handle` or an `Opaque` value (a coroutine, say). Tables and functions are held in the
  state's registry until the last Ebe value holding them is dropped. `Table::get` and
  `set` run metamethods as a script's `t[k]` does; `raw_get`, `raw_set`, `at`, `push`,
  `len`, `list` and `pairs` do not. `Function::call` calls protected.
- `register("World.closest_location", doc, f)` makes a closure the function scripts call by
  that name, making the global tables on the way. It reads its arguments from the `Call`
  (`int`, `number`, `str`, `bool`, `table`, `function`, `handle`, `value`), pushes its
  results and says how many. An `Err(message)` is raised in the script where it called,
  with the file and line in front.
- `kind("Location", doc)` makes a kind of handle; `method`, `getter` and `setter` give it
  `location:set_known()` and `location.st = 5`, and `handle(kind, id)` hands a script one.
  The number is the program's (an index, an entity's bits). Handles compare with `==`, show
  as `Location(3)`, and keep their metatable to themselves.
- `to_data` turns a value into `Data`, plain `#[reflect]` data (handles by their kind's
  name) that `core::msgpack` writes into a save; `from_data` makes it again in a new state.
  `to_lua(&value)` and `from_lua::<T>(&value)` carry any `#[reflect]` value, laid out as
  `core::toml` lays it out.
- `Doc` describes what is registered, and `definitions()` writes the LuaLS `---@meta` file
  an editor checks scripts against.
- `set_instruction_limit(n)` stops a script that runs about `n` instructions in one call
  from Ebe; `memory()` and `collect()` look after the garbage.

## The sandbox

A script reaches the base library, `coroutine`, `table`, `string`, `math` and `utf8`. It does
not reach `io`, `os`, `package` and `require`, `debug`, `dofile` or `loadfile`, and `load`
takes text only, since a precompiled chunk can break the interpreter. `math.random` is
seeded (`State::with_seed`; 0 by default) and string hashes are too, so a script that
iterates a table with `pairs` does the same on every run, on every machine.

## Errors and the C boundary

Lua raises an error by jumping (`longjmp`) to the nearest protected call. A jump across an
Ebe frame would skip its drops, so the package never makes one: every registered function is
called through one C function (`native/ebe_lua.c`), with the state and the function's place
as its upvalues, which raises the error the Ebe function returned only once that has
returned. What Ebe asks of Lua that can run a metamethod (`Table::get`, `Table::set`,
`Function::call`, `Lua::run`) runs in a protected call on the C side and comes back as an
`Error` with Lua's message and a traceback. Running out of memory outside a protected call
ends the program with a message.

A state is used from one thread at a time. A `Table`, `Function` or `Opaque` value may
outlive its state: dropping it then does nothing, and using it is an error.

[`examples/quest`](examples/quest/main.ebe) runs a quest written in Lua
against a little world, saves its state halfway and finishes it in a new state; with
`--definitions` it prints the LuaLS definitions of that world.

## What is built

Lua's core, its auxiliary library and the six libraries above, on the desktop and in the
browser; [native/README.md](native/README.md) says where the source comes from and how to
update it.
