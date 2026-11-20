# CLAUDE.md — confy developer guide

## Build & test commands

```bash
cargo build                   # compile
cargo test                    # unit + integration tests
cargo clippy -- -D warnings   # lint (must be clean before commit)
cargo fmt                     # format
cargo fmt --check             # check formatting without modifying
cargo run -- <file.toml>      # run against a TOML file
cargo bench -p confy-core     # perf harness (no criterion; plain main() + medians)
# Bigger synthetic document. `--bench perf` is required: without it the args
# reach the lib test binary first, which rejects `--nodes`.
cargo bench -p confy-core --bench perf -- --nodes 5000

# Web / touch UI (from web/) - NOT covered by `cargo test`
cd web
npm run typecheck             # tsc --noEmit
npm run build                 # esbuild bundles + wasm-pack COPY (never a wasm rebuild:
                              # a confy-core change reaches the browser only after
                              # `cd crates/confy-ffi && wasm-pack build --target web`.
                              # build.mjs warns when pkg/ is older than the .rs sources)
npm test                      # plain-Node spec suite (node run-tests.mjs)
# The wasm command channel end-to-end (Intent -> SessionSnapshot):
cd crates/confy-ffi && wasm-pack build --target web && node functional_smoke.mjs
```

**Two test conventions worth knowing.** (1) The **web suite is a plain-Node harness** —
no framework: each `*.spec.mjs` esbuild-bundles the TS module under test and tallies
`check(name, cond)` calls, so render modules must stay importable without the wasm glue
(hence `highlight.ts`'s `setFuzzyMatcher` injection instead of a `pkg/` import).
(2) A **CLI integration test that asserts message text must pin `--lang en`** — with no
flag the binary resolves the language from the *real* `~/.config/confy/config.toml`, so an
unpinned English assertion passes in CI and fails on a zh-TW machine. MESSAGES.md §5.5.

## Release process

**Three version files + CHANGELOG must all move together for every release** —
`.github/workflows/release.yml`'s `verify-versions` job hard-fails the tagged
build if any of them disagree with the tag:

- `Cargo.toml` (`[workspace.package].version` — covers all Rust crates:
  confy-core, confy-tui, confy-ffi, confy-tauri)
- `web/package.json` (`.version`)
- `editors/vscode/package.json` (`.version` — also regenerate
  `editors/vscode/package-lock.json`'s root version via
  `npm install --package-lock-only` in `editors/vscode/`, so `npm ci` doesn't
  warn on a stale lockfile)
- `CHANGELOG.md` must contain a `## [vX.Y.Z]` section for the tag. It holds `[Unreleased]`
  plus the **current series only** — completed series are archived verbatim under
  `docs/reference/changelog/` (its index says when and how). Never archive the series the
  next tag belongs to.

Bump all four in the same release commit, before tagging. Never tag with only
`Cargo.toml` updated.

**`web/package-lock.json`'s root version is deliberately NOT managed** — leave it alone:
nothing consumes it — `verify-versions` doesn't check it, `web/build.mjs` stamps the version
from `Cargo.toml`, and `npm ci` only warns when the *dependency* tree disagrees, which
`npm install` already keeps in sync. Do not add it to the release checklist; the
`editors/vscode` lock above stays on the list only because `npm ci` runs in that package's
VSIX packaging path and warns there.

**Also update the MSIX Store listing's ReleaseNotes** at
`crates/confy-tauri/msix/listings/listingData-9PLCJGQ3C654.csv` — set the `ReleaseNotes`
column to describe the new version in the same release commit.

## Commit citations

A doc row that names the commit closing it must name a **reachable** hash. The trap: write the
row with a placeholder, `sed` the real hash in, then `git commit --amend` — the amend rewrites
the commit, so the citation points at an unreachable object. Either land the commit and cite
it from the next one, or verify before pushing:

```sh
rg -o '`[0-9a-f]{7,10}`' --no-filename CHANGELOG.md docs/**/*.md | tr -d '`' | sort -u \
  | xargs -I{} sh -c 'git cat-file -t {} >/dev/null 2>&1 && \
      { git merge-base --is-ancestor {} HEAD || echo "unreachable: {}"; }'
```

A hit is fine only when it is a hash on a *deliberately abandoned* branch and the citing doc
says so. The expected hits are the five `root-row-alignment` commits cited on purpose in
`docs/debug/2026-09-11-root-row-alignment-retrospective.md` — keep that branch alive. Any
other hit is a dangling citation.

## Architecture and review gates

This file is the **conduct** file: commands, release mechanics, and repo rules. It does not
restate reference content (repo-docs principle 3). Start at [`CONTEXT.md`](CONTEXT.md), the
documentation index; the workspace shape, module map, and per-topic contracts are in
[`docs/reference/ARCHITECTURE.md`](docs/reference/ARCHITECTURE.md) and indexed by
[`docs/reference/README.md`](docs/reference/README.md).

**Review gate:** a change that breaks either invariant in
[`ARCHITECTURE.md` §Invariants](docs/reference/ARCHITECTURE.md#invariants) (filesystem-free core;
atomic, validated mutations) fails review — it is not a doc lookup.

## Known Risks

**`taplo` is unmaintained upstream**, and `rowan =0.15.18` is exact-pinned to match taplo's
internal version. The **decision and its trigger** are one row (W2) in the *Watching* section of
[`docs/plan/BACKLOG.md`](docs/plan/BACKLOG.md), which is
the single place every deliberately deferred dependency decision lives (so is `ureq`'s pin at
2.x). The **measured surface** and the ~1,240-LOC vendoring estimate are in
[`docs/reference/ARCHITECTURE.md`](docs/reference/ARCHITECTURE.md) §Dependency surface, which
also records what that measurement covers and when it was last taken. Do not restate the
decision here — three copies of it drifted once already.

## Terminology

Read [`docs/reference/glossary.md`](docs/reference/glossary.md) before touching model code and use
its terms, not their synonyms. Introducing a new term means adding its glossary entry in the same
commit.
