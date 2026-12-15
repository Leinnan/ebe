# The Ebe website

Astro, built to static files in `dist/`. The guides are the repository's `docs/` (listed in
`src/docs.manifest.ts`); the API reference is laid out from what `ebe doc` writes.

```bash
npm ci
npm run api      # optional: write .api/ with the real API data (needs ebe or cargo)
npm run play:wasm  # the playground's compiler into public/play-wasm/ (needs wasm-pack)
npm run build    # astro check, astro build, then the Pagefind index
npm run audit    # privacy, links, twins, llms.txt, API data, size budgets
npm run prose    # the guides, pages and doc comments against ../STYLE.md
npm test         # unit tests (search ranking)
npm run dev      # a local server with the same pages
```

- **API data.** `npm run api` runs `ebe doc --libraries --format json --format markdown` in
  `api-workspace/` (a project that depends on every vendor package) and writes `.api/`.
  The compiler is `EBE_BIN`, else `../target/release/ebe`, else one built with cargo. With
  `EBE_API_RAW` (docs.json files from several systems, separated like `PATH`) it merges them
  with `ebe doc --merge` instead. Without `.api/`, the build uses the small committed fixture
  in `src/api-fixture/`; `EBE_API_DIR` points the build at data written elsewhere.
- **Built, not committed.** `public/play-wasm/` (the playground's compiler, `npm run
  play:wasm`) and the `.js` and `.wasm` of the showcase's demos in `public/demos/<name>/`.
  The workflow unpacks the demos from `site-demos.tar.gz` of the latest nightly; locally,
  `cargo xtask site-demos --ebe <an ebe with LLVM> --out <dir>` (with `EMSDK` set) builds
  that archive, to unpack here with `tar -xzf <dir>/site-demos.tar.gz -C public`. A demo
  without them is left out of the showcase.
- **What `astro build` adds.** Besides the pages, it copies the API markdown into
  `dist/api/`, the JSON into `dist/api/data/`, and `../skills/ebe/` into `dist/skills/ebe/`
  (`src/integrations/api-files.mjs`).
- **Where the site lives.** `EBE_SITE_URL` (an origin, `https://ebe.mevlyshkin.com` by
  default) and `EBE_SITE_BASE` (`/` by default) set the address. At the base `/` the build
  also writes `robots.txt` and `/.well-known/agent-skills/`; `EBE_SITE_BASE=/ebe` builds it
  as a GitHub project page without a domain. The audit reads the address from the build, so
  it needs neither variable.
- **Prose.** `npm run prose` checks the published text against the rules of `../STYLE.md`
  that a script can check, and compares the counts with `prose-baseline.json`: a page or
  package may not get worse, and a new one must be clean. `--list <path>` prints the hits
  under a path; after fixing text, `--update` lowers the baseline.
- **Categories.** Every API package needs a category in `src/api.manifest.ts`; the build
  fails without one.
