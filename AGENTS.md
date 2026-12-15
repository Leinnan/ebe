# Repository instructions

## Protect private project information

- Base Ebe documentation, examples, tests, and benchmarks on Ebe's public APIs, in-repo examples, or synthetic data. Use repository-relative paths and placeholder app names and IDs. Publish performance measurements from workloads that readers can reproduce from the repository.
- Keep other projects' private names, code, assets, internal identifiers, paths, branch and worktree names, logs, screenshots, and measurements out of this repository and its generated outputs unless the maintainer explicitly authorizes publication of that material. Replace recognizable project details with a self-contained example. Preserve required dependency and asset attribution.
- Before committing or sharing a change, review the diff and filenames for private references, including in fixtures and asset metadata. When the change feeds documentation or releases, check the generated output too. Review proposed commit messages, pull request text, and release notes before publication. Keep private search terms in the local review rather than adding them to repository files or public output.

## Write published text to the style guide

- Follow `STYLE.md` for every text the website publishes: `site/src`, `docs/`, `README.md`, `CHANGELOG.md`, `skills/ebe/SKILL.md`, and doc comments in `core/` and `vendor/`.
- Use the standard technical term and define it on first use. Do not paraphrase a term of art in everyday words.
- Run `npm run prose` in `site/` before committing changes to these texts.
