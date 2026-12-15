# Use Ebe with your coding agent

This page is for people who write Ebe with a coding agent. It lists the tools that help
the agent write correct Ebe: a skill that teaches it the language and the `ebe check` loop,
offline documentation it can search, and the same documentation online as Markdown.

Ebe looks like Rust, so an agent that has not been told otherwise writes Rust: `mod`,
`println!`, `#[derive]`, `std::`.

## The Ebe skill

The repository's [`skills/ebe/`](../skills/ebe/SKILL.md) folder is an Agent Skill: a
`SKILL.md` file with a name, a description of when to use it, and instructions. The skill
tells the agent how Ebe differs from Rust (packages are directories, no macros, `drop` and
`defer`, `Result` with `?`, `unchecked` for raw pointers and C), which commands to run, and
where the documentation is. An agent that supports skills loads it when it finds an
`ebe.toml` or `.ebe` files.

To install it for Claude Code, copy the folder into your skills directory:

```bash
mkdir -p ~/.claude/skills
cp -R skills/ebe ~/.claude/skills/ebe
```

For one project only, copy it to `.claude/skills/ebe/` in that project instead. Other
agents that read `SKILL.md` folders in the same format can use the same folder: copy it
into their skills directory.

The website serves the file too, at <https://ebe.mevlyshkin.com/skills/ebe/SKILL.md>, and
lists it for discovery at <https://ebe.mevlyshkin.com/.well-known/agent-skills/index.json>,
with the file's SHA-256 digest.

## Offline documentation

These commands print documentation for the code that is actually installed, and need no
network:

- `ebe doc show <name>` prints the documentation of one thing as Markdown: a package
  (`ebe doc show core::fs`), a type (`ebe doc show core::Vec`), or a function, method,
  field or variant (`ebe doc show core::Vec::push`), or an example program with its code
  (`ebe doc show raylib::examples::flappy`). It looks in the project, its dependencies and
  the core library. For a name that could mean several things, it lists the candidates.
- `ebe doc --core --deps --format markdown` writes the documentation of the project, its
  dependencies and the core library to `.ebe/doc-md/`, one file per package and per type,
  for an agent to read or search.
- `ebe check --format json` reports each diagnostic as one JSON object per line, with a
  `code` a tool can act on (see [Diagnostics for tools](getting-started.md#diagnostics-for-tools)).
- `ebe inspect layout <Type> --format json` describes the memory layout of a type: its size,
  the offset and size of every field, the padding, and the field order with the least
  padding (`best_order`). `ebe inspect layout --all --sort avoidable` lists the project's
  types by the bytes that reordering would save. An agent that designs data structures can
  read these numbers instead of guessing them (see
  [Memory layout](language/memory-layout.md)). Hover in an editor shows the same, and
  `ebe inspect mcp` serves it as the tool `inspect_layout`.

## AGENTS.md in new projects

`ebe new` and `ebe init` write an `AGENTS.md` next to `ebe.toml`: a short note, read by
agents that look for one. It says that the project is Ebe and not Rust, lists the commands
to run, and points to the documentation. Edit it like any other file of the project.
`ebe` does not write it again.

## The documentation as Markdown

Every page of this site has a Markdown copy. Its address is the page's address without the
trailing slash, plus `.md`. The "Copy page as Markdown" button copies it. For agents that start from a
URL:

- `llms.txt` at the site's root lists the guides and the API reference, with the facts
  that keep a model from writing Rust.
- `llms-full.txt` is every guide in one file.
- `api/llms.txt` lists every package of the core library and of the vendored libraries,
  each with a link to its Markdown.
