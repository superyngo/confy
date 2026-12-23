# Code audit — silent data loss at the edit, convert and save edges
Status: In progress

Scope: whole repo at `a463cb5` (v1.3.4), read-only, all six dimensions: architecture, quality, security,
performance, testing, maintainability. Line numbers refer to that commit. Open work is tracked in
[`../plan/BACKLOG.md`](../plan/BACKLOG.md) as `B3`–`B42`, in the order the findings appear here.

Evidence labels: **[V]** reproduced or rerun by the lead auditor · **[R]** reproduced by a reviewer agent only ·
**[C]** traced in code only. Size is the size of the change (S / M / L), not a time.
None of these findings was in the backlog before this audit.

## Summary

- 4 Critical, 13 High, 15 Medium, 8 Low.
- Architecture is sound; the failures are silent data loss at the edit, convert and save edges.
- Baseline: clippy clean, fmt clean, all Rust tests pass, web typecheck and spec suite pass. The tests do not cover these cases.

## Critical

| ID | Finding | Where | Evidence | Fix | Size |
|---|---|---|---|---|---|
| C1 | Desktop web: opening another file while in Raw write mode keeps the old buffer; saving writes file A's text over file B | `web/ui.ts:297` `openText` (touch resets at `touch/app.ts:1810`) | [V] Chrome with mocked file handles | Leave write mode and clear `rawWriteBaseline` on a non-reload swap; confirm if dirty | S |
| C2 | Multi-delete removes the wrong array elements at random (paths come from a `HashSet`, sorted only by depth). A mid-batch failure leaves changes with no undo entry. Multi-copy order is random too | `session/clipboard.rs:28,47-58` | [V] deleting a,b from [a,b,c,d] left b,d in 3 of 12 TUI runs; [R] partial state, copy order | Document order, delete in reverse, commit the batch atomically | M |
| C3 | YAML insert/paste/move/remark rebuilds the container from entries and comments only: drops `<<:` merge keys and blank lines, fuses lines when there is no final newline (`host: xa: 1`) | `model/yaml/edit/block.rs:638,803` | [V] TUI | Splice at a byte offset instead of rebuilding | L |
| C4 | TOML `[fruit.physical]` under `[[fruit]]` is projected as one extra bogus array element; convert to JSON emits duplicate keys with no accurate warning | `model/cst_project.rs:129-153`, `cst_edit/aot_group.rs:17` | [V] `confy convert`; [R] delete leaves the sub-table | Resolve header paths through the latest array entry | L |

## High

| ID | Finding | Where | Evidence | Size |
|---|---|---|---|---|
| H1 | Editing a map that starts on a `- key:` line writes to the document root | `yaml/edit/block.rs:673` | [V] moving `run` after `if` put it at column 0 | M |
| H2 | YAML values are silently truncated or misread: a `[` in a block scalar turns later `alice, bob` into `alice`; `[x: 1, y: 2]` becomes `["x",1,"y",2]`; typing `Error: not found` saves `Error` | `yaml/project.rs:693`, `yaml/parse.rs:465,680,707` | [V] first two; [R] typed value | L |
| H3 | Answering a collision prompt pastes at the cursor, not the chosen target | `session/session.rs:2364` | [V] wasm: drag into `[b]` landed in `[c]` | S |
| H4 | Conversion changes values without an accurate warning: surrogate pairs, `0o17` strings, integers above i64, float precision, folded scalars | `model/convert.rs:437-1080`, `json/project.rs:138` | [V] emoji, `0o17`, big integer, float, fold; [R] the rest | L |
| H5 | Switching a YAML scalar's style or number notation absorbs its trailing comment into the value or fuses it (`"x"# bind`; `255  # keep` becomes the string `0o377# keep`) | `yaml/edit/convert.rs:88` | [V] TUI | S |
| H6 | TUI save replaces a symlink with a regular file; the real file stays stale | `confy-tui/src/lib.rs:55-71` | [V] TUI | S |
| H7 | TUI save silently overwrites changes another program made since load | `tui/app.rs:840-865` | [V] TUI | M |
| H8 | TUI Convert (`C`) overwrites an existing destination without asking; README:46-47 promises otherwise | `tui/app.rs:475` | [V] TUI | S |
| H9 | `$EDITOR` launched from the Action menu runs in confy's raw terminal | `tui/mod.rs:458`, `app.rs:380,727` | [V] stty: `-icanon -echo` vs `icanon echo` through `E` | S |
| H10 | Web header Save ignores a dirty Raw buffer but reports "Saved"; Save As / Convert serializes the same stale document ([C]) | `web/ui.ts:2659` | [V] | S |
| H11 | Save As to an unrecognised extension keeps editing the original while reporting success | `web/host-io.ts:195,244,280` | [V] | S |
| H12 | Web and touch discard unsaved edits on Open with no warning; no `beforeunload` or Tauri close handler | `openText` in both hosts | [V] desktop web; [C] touch, Tauri | M |
| H13 | Rust, Web and VS Code CI are `disabled_manually`; 151 commits touched the crates since Rust CI last ran (2026-08-29, failed at Clippy). No release path runs `cargo test`. Backlog W2's trigger is that job's `cargo audit` | `.github/workflows/` | [V] `gh workflow list --all` | S |

Also for H13: `web-ci.yml` does not watch `crates/confy-core/**`, although the web app runs that core.

## Medium

| ID | Finding | Where | Evidence |
|---|---|---|---|
| M1 | 11 RustSec advisories (rustls ×4, serde_json ×3, rustls-webpki, webpki-roots, url, cookie). A lockfile-only update cleared all 11 in a temp copy; build and tests not run on it | `Cargo.lock` | [V] |
| M2 | An unresponsive schema URL freezes the TUI 10 s on open and 10 s per edit; `#:schema /dev/zero` grows memory without limit | `tui/mod.rs:70,149`, `schema_io.rs:16` | [V] freeze; [R] memory |
| M3 | `confy <url>` overwrites an existing local file, even with content that does not parse | `cli.rs:211-216` | [V] |
| M4 | Nudging a number under a quoted key drops the quotes: YAML is rewritten as `8080: tcp: 2`, TOML refuses the nudge with a parse error. JSON is unaffected | `session/inline_edit.rs:1160` | [V] |
| M5 | Deleting 200 rows from an 8,000-key file: 223 s JSON, 93 s TOML, 40 s YAML | `session/clipboard.rs:46-58` | [R] |
| M6 | macOS/Linux desktop app probably cannot save under dot-paths such as `~/.config` (fs plugin default) | `capabilities/default.json:12`, `tauri.conf.json` | [C]; plugin default confirmed in source |
| M7 | VS Code diagnostics never start if the file was invalid when opened | `schemaSessionManager.ts:48` | [R] |
| M8 | A confy edit in VS Code can revert a concurrent change made in the 150 ms debounce window | `editorProvider.ts:73,131,178` | [R] stubbed vscode module |
| M9 | Web edits made while a save is writing are lost or marked clean | `web/host-io.ts:179,193,242` | [V] slow mocked write |
| M10 | Opening a file during a schema fetch disables schemas until reload | `web/ui.ts:1040`, `touch/app.ts:675` | [V] desktop |
| M11 | A late schema wipes text typed in the desktop edit pop-up | `web/ui.ts:1606` | [V] |
| M12 | The touch app fails offline on the deployed site (cached 307 redirect) | `web/sw.js:9-21,56` | [R] |
| M13 | Android "Open with" ignores a file already opened in this run | `web/touch/app.ts:1820` | [C] |
| M14 | TUI event loop is one 584-line function with about 5% line coverage; H9 sits there | `tui/mod.rs:138` | [V] |
| M15 | The property tests only round-trip fixtures; no generated edits, so C2, C3 and H1 had no net | `tests/roundtrip_proptest.rs` | [V] |

## Low

- L1 Desktop app mishandles a UTF-8 BOM (`confy-tauri/src/lib.rs:47`) [R/C].
- L2 "Empty document" hint stays after a no-match search (`web/render.ts:276`) [V].
- L3 A document `pointerdown` listener leaks per numeric-field render (`web/panel.ts:402`) [V].
- L4 Breadcrumb freezes after its menu is dismissed by an outside click (`web/breadcrumb.ts:74`) [V].
- L5 `SETTINGS.JSON` is parsed as TOML on the web [V].
- L6 Search box keeps its text after opening a new file [V].
- L7 The deployed site sends no CSP; no unescaped sink was found, so this is hardening [R].
- L8 `release.yml:138` uses `cargo-binstall@main` in a job with `contents: write` [V].

## Checked and sound

- Untouched files round-trip byte-identically; no panics in the reviewer's edit sweep.
- HTML escaping, the VS Code webview CSP, Tauri command exposure, and terminal-escape handling.
- Single edits scale about linearly from 500 to 2,000 sections.
- `web/` has 0 npm advisories. `editors/vscode` has 20, all in dev dependencies (`--omit=dev`: 0).
- Automatic schema fetching is disclosed in the privacy policy, so it is not listed as a defect.

## Order of work

1. Stop silent loss with small changes: C1, H3, H5, H6, H8, H9, H10, H11, M3, M4.
2. Turn checks back on: H13 with M1, plus `cargo test` in the release path.
3. C2 with M5 (one batch delete fixes both), then H7, H12, M9.
4. YAML and TOML structure: C3 with H1, C4, H2, H4. Write generated-edit property tests (M15) first.
5. Remaining Medium and Low items.

## Metrics

- 262 source files, 81,201 lines (tests included).
- Rust line coverage 85.0%, excluding the Tauri crates. The wasm wrapper shows 0% there; `functional_smoke.mjs` covers it separately. Web coverage not measured.
- 50 of 1,546 functions exceed 100 lines.

## Not covered

Packaged desktop app, Windows, Android device, live VS Code window, Safari, Firefox. `schema/`, `type_filter.rs`,
`add_picker.rs` and `datetime.rs` were not read closely; parts of the TOML edit code were only exercised by a sweep.
