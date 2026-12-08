# Use Ebe with your coding agent

Ebe looks like Rust, so a coding agent that has not been told otherwise writes Rust: `mod`,
`println!`, `#[derive]`, `std::`. This page lists what keeps it writing Ebe: a skill that
teaches it the language and the loop of `ebe check`, offline documentation it can look
things up in, and the same documentation online as Markdown.

## The Ebe skill

The repository's [`skills/ebe/`](../skills/ebe/SKILL.md) folder is an Agent Skill: a
`SKILL.md` file with a name, a description that says when to use it, and instructions. It
tells the agent how Ebe differs from Rust (packages are directories, no macros, `drop` and
`defer`, `Result` with `?`, `unchecked` for raw pointers and C), which commands to run, and
where the documentation is. An agent that knows skills loads it when it meets an
`ebe.toml` or `.ebe` files.

To install it for Claude Code, copy the folder into your skills directory:

```bash
mkdir -p ~/.claude/skills
cp -R skills/ebe ~/.claude/skills/ebe
```

For one project only, copy it to `.claude/skills/ebe/` in that project instead. Other
agents that read `SKILL.md` folders the same way take the same folder in their own skills
directory.

The website serves the file too, at <https://ebe.mevlyshkin.com/skills/ebe/SKILL.md>, and
lists it for discovery at <https://ebe.mevlyshkin.com/.well-known/agent-skills/index.json>,
with the file's SHA-256 digest.

## Documentation, offline and exact

The compiler answers questions about the code that is actually installed, without a
network:

- `ebe doc show <name>` prints the documentation of one thing as Markdown: a package
  (`ebe doc show core::fs`), a type (`ebe doc show core::Vec`), or a function, method,
  field or variant (`ebe doc show core::Vec::push`), or an example program with its code
  (`ebe doc show raylib::examples::flappy`). It looks in the project, its dependencies and
  the core library; a name that could mean several things lists them.
- `ebe doc --core --deps --format markdown` writes the documentation of the project, its
  dependencies and the core library to `.ebe/doc-md/`, one file per package and per type,
  for an agent to read or search.
- `ebe check --format json` reports each diagnostic as one JSON object a line, with a
  `code` a tool can act on (see [Diagnostics for tools](getting-started.md#diagnostics-for-tools)).

## AGENTS.md in new projects

`ebe new` and `ebe init` write an `AGENTS.md` next to `ebe.toml`: a short note, read by
agents that look for one, saying that the project is Ebe and not Rust, which commands to
run, and where the documentation is. Edit it like any other file of the project; `ebe`
does not write it again.

## The documentation as Markdown

Every page of this site has a Markdown copy at its address without the trailing slash
plus `.md`, and the "Copy page as Markdown" button copies it. For agents that start from a
URL:

- `llms.txt` at the site's root lists the guides and the API reference, with the facts
  that keep a model from writing Rust.
- `llms-full.txt` is every guide in one file.
- `api/llms.txt` lists every package of the core library and of the vendored libraries,
  each with its Markdown.
