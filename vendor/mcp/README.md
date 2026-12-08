# mcp

The [Model Context Protocol](https://modelcontextprotocol.io) for running Ebe programs:
agents call a game's or a tool's own functions while it runs.

- `Mcp<C>`: a registry of tools and resources, served over MCP's streamable HTTP transport
  (protocol versions 2025-06-18, 2025-03-26 and 2024-11-05) from a thread of its own, and
  run on the program's thread with its state `C` by `Mcp::drain`. Tools answer at once or
  later (after frames). An agent log of every call, and an `agent_log` tool for it.
- `schema_of::<T>()` and `Tool::of::<T>()`: JSON Schemas from `#[reflect]` types, with the
  fields' doc comments as descriptions; `Call::decode` reads arguments into the type.
- `Json`: a JSON value of any shape. Whole numbers are kept whole (`Json::Int`,
  `Json::UInt`), so 64-bit ids and hashes go through exactly.
- `Client`: an MCP client over streamable HTTP (JSON or server-sent events).
- `Bridge` and `run_bridge`: a stdio server forwarding to a program's endpoint, starting the
  program when nothing answers and keeping its tool list for when it is not running
  (`[--url URL] [--name NAME] [--ready-timeout SECS] [--idle-exit SECS] [--spawn -- COMMAND
  ARGS..]`).

No native code: it is built on `core::http`, `core::json`, `core::reflect` and threads.
See `examples/counter` for a program with tools and its bridge.
