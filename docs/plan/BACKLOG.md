# Backlog
Status: In progress

The **single live backlog** for confy. Every recorded-but-unfixed item lives here with its
evidence, its verdict date, and an acceptance criterion — so no defect survives only inside a
frozen audit or a doc footnote.

Scope and lifecycle:

- This is a *working* record, and the one exception to the "frozen once it lands" rule that
  governs the rest of `docs/plan/`. Rows move to **Done** with the commit that closed them;
  the row is never deleted, so the history of what was open stays readable.
- The filename carries no date on purpose: a date marks when a judgement was *frozen*, and
  this file's content is always current. It was `2026-09-09-open-follow-ups.md` until
  2026-09-18, which made it read as a one-day snapshot — see [ADR 0016](../adr/0016-living-records-are-named-by-role.md).
- A finding enters here only after being **verified against current code** — file and symbol
  named, never a line number. The source records
  ([2026-08-29 audit](../audit/2026-08-29-code-audit.md),
  [2026-09-09 re-verification](../audit/2026-09-09-open-findings-reverification.md),
  [2026-09-09 documentation audit](../audit/2026-09-09-documentation-audit.md)) stay frozen;
  this file is where their open items are tracked. `MESSAGES.md` §8 used to be a fourth
  source; its items are all in *Done* below and the section was removed from the reference
  doc on 2026-09-09, since `docs/reference/` carries current behavior only.
- When the last row reaches Done, this record's `Status:` becomes `Resolved (date)` and it
  joins the frozen set.

Effort is XS (< 1 h) / S (a session) / M (multi-session). **Pri** is P1 (breaks or loses user
work) / P2 (visible defect with a workaround) / P3 (correctness of docs, tooling, or a
deliberate-decision record). **Verified** is the date the row was last checked against the
tree — *not* the date it was opened. A row with a stale `Verified` date is not evidence of
anything: on 2026-09-17 a refile sweep filed two rows straight out of frozen debug docs whose
fix plans had already shipped, and nothing in the table said "last looked at when". Re-verify
before acting on a row, and move the date.

Sections: **Open** (actionable here), **Pending verification** (landed, but its proof needs a
machine, platform, or CI job this workstation does not have), **Awaiting external** (blocked
on a human or a third party — excluded from the open count, since no amount of work here
moves them), **Watching** (no action planned, each with the trigger that would change that),
**Done**.

---

## Open

30 rows open: `B1`, `B43`, plus 28 of the 40 (`B3`–`B42`) from the [2026-12-23 code audit](../audit/2026-12-23-code-audit.md), whose
evidence labels say which findings were reproduced and which only traced in code. Its step 1 closed as Done `D36`–`D45`, step 2 as `D46`–`D47`.

`B2`, the PRIVACY/STORE move added 2026-11-19, closed 2026-11-20 as Done `D35`. Re-verified against the code on 2026-09-18: of the three rows the 2026-09-17
refile sweep opened, the VS Code one was already four-fifths shipped when it was written
(`3573085`, v1.3.1, the day *before*) and the MSIX one closed the same week — the sweep filed
the debug docs' fix plans verbatim without checking them against `git log`. Only the residue
below is real.

| ID | Opened | Verified | Pri | Finding | Evidence | Effort | Acceptance |
|---|---|---|---|---|---|---|---|
| B1 | 2026-09-17 | 2026-11-20 | P3 | **VS Code's "…" More Actions menu is hardcoded English** — `editors/vscode/package.json` carries the titles inline and there is no `package.nls.json` / `package.nls.zh-tw.json`, so `confy: Save As / Convert…`, `Help`, `About`, `Theme` and `Language` ignore the shared catalog that web and the Tauri menu both read. P5 of the fix plan, and the last of its five (re-verified 2026-11-20: still no `editors/vscode/package.nls*.json`; narrowed 2026-09-18: **P1-P4 shipped in `3573085`**, and the buffer undo/redo gap found later shipped in `41eb0fb`) | [`docs/debug/2026-09-16-vscode-pane-edit-parity.md`](../debug/2026-09-16-vscode-pane-edit-parity.md) §2 (the divergence) and §7 P5 | S | `package.nls*.json` per VS Code's own localization mechanism, wording taken from the catalog keys §2 tabulates; `editors/vscode` `check`/`build` pass. **Scope is the five host-owned titles only** — settled 2026-09-18: whole-file editing is reached through the Action menu (`core.action.edit-document`) and Apply/Cancel through the crumbs band, neither has ever been a "…"-menu entry on any host, so §2's last table row is not a gap |
| B4 | 2026-12-23 | 2026-12-23 | P1 | **Multi-delete removes the wrong array elements at random, and a mid-batch failure leaves changes with no undo entry; multi-copy order is random too** | `session/clipboard.rs` `delete_selected` (order comes from a `HashSet`) · [audit](../audit/2026-12-23-code-audit.md) C2 | S | Deleting any selection is deterministic and one undo step; a failure changes nothing; copy keeps document order |
| B5 | 2026-12-23 | 2026-12-23 | P1 | **YAML insert, paste, move and remark drop `<<:` merge keys and blank lines, and fuse lines when there is no final newline** | `model/yaml/edit/block.rs` `collect_items`, `rebuild_and_splice` · [audit](../audit/2026-12-23-code-audit.md) C3 | M | Every byte outside the edited node is unchanged after each of the four gestures |
| B6 | 2026-12-23 | 2026-12-23 | P1 | **A TOML sub-table under `[[array]]` is projected as an extra array element, so convert emits duplicate keys** | `model/cst_project.rs` `walk`, `cst_edit/aot_group.rs` `aot_group_span` · [audit](../audit/2026-12-23-code-audit.md) C4 | M | `[fruit.physical]` projects inside the latest `[[fruit]]`; convert and delete agree |
| B7 | 2026-12-23 | 2026-12-23 | P1 | **Adding or moving a key in a YAML map that starts on a `- key:` line writes to the document root** | `model/yaml/edit/block.rs` `container_indent` · [audit](../audit/2026-12-23-code-audit.md) H1 | S | Such edits stay inside the sequence item |
| B8 | 2026-12-23 | 2026-12-23 | P1 | **YAML values are truncated or misread: a `[` in a block scalar changes later lines, `[x: 1, y: 2]` misparses, a typed `Error: not found` saves `Error`** | `model/yaml/parse.rs` `lex`, `parse_flow_seq_body`, `parse_scalar_value`; `yaml/project.rs` `build_value_node` · [audit](../audit/2026-12-23-code-audit.md) H2 | M | Each case keeps its full value or is refused with a message |
| B10 | 2026-12-23 | 2026-12-23 | P1 | **Conversion changes values without an accurate warning: surrogate pairs, `0o17` strings, integers above i64, float precision, folded scalars** | `model/convert.rs` `decode_json`, `decode_int`, `decode_block`, `unescape_basic`, `looks_like_nonstring`; `json/project.rs` `key_name` · [audit](../audit/2026-12-23-code-audit.md) H4 | M | Each case converts exactly, or is listed in the warnings |
| B13 | 2026-12-23 | 2026-12-23 | P1 | **TUI save overwrites changes another program made since load** | `tui/app.rs` `save` · [audit](../audit/2026-12-23-code-audit.md) H7 | S | A file changed on disk since load asks before it is overwritten |
| B18 | 2026-12-23 | 2026-12-23 | P1 | **Web and touch discard unsaved edits on Open or close without warning** | `openText` callers in `web/ui.ts` and `web/touch/app.ts`; no `beforeunload` or Tauri close handler · [audit](../audit/2026-12-23-code-audit.md) H12 | S | Open and close ask when the document is dirty |
| B21 | 2026-12-23 | 2026-12-23 | P2 | **An unresponsive schema URL freezes the TUI, and a local schema path is read without a size limit** | `tui/mod.rs` `run`, `run_event_loop`; `schema_io.rs` `resolve_schema_source` · [audit](../audit/2026-12-23-code-audit.md) M2 | S | The UI stays responsive during a fetch; oversized schemas are refused |
| B24 | 2026-12-23 | 2026-12-23 | P2 | **Deleting many rows is very slow: 200 rows of 8,000 keys took 223 s in JSON** | `session/clipboard.rs` `delete_selected` · [audit](../audit/2026-12-23-code-audit.md) M5 | S | Closed with B4; the same case re-measured |
| B25 | 2026-12-23 | 2026-12-23 | P2 | **macOS and Linux desktop builds probably cannot save under dot-paths such as `~/.config`** | `confy-tauri/capabilities/default.json`; the fs plugin requires a literal leading dot by default · [audit](../audit/2026-12-23-code-audit.md) M6 | XS | A packaged build saves `~/.config/x.toml` |
| B26 | 2026-12-23 | 2026-12-23 | P2 | **VS Code diagnostics never start if the file was invalid when opened** | `editors/vscode/src/schemaSessionManager.ts` `open` · [audit](../audit/2026-12-23-code-audit.md) M7 | XS | Diagnostics appear once the file becomes valid |
| B27 | 2026-12-23 | 2026-12-23 | P2 | **A confy edit in VS Code can revert a concurrent change inside the debounce window** | `editors/vscode/src/editorProvider.ts` `edit` message handling · [audit](../audit/2026-12-23-code-audit.md) M8 | S | A stale edit is refused or rebased |
| B28 | 2026-12-23 | 2026-12-23 | P1 | **Web edits made while a save is writing are lost or marked clean** | `web/host-io.ts` `doQuickSave`, `doSaveAsCopy` · [audit](../audit/2026-12-23-code-audit.md) M9 | S | Edits made during a slow write survive and stay dirty |
| B29 | 2026-12-23 | 2026-12-23 | P2 | **Opening a file during a schema fetch disables schemas until reload** | `schemaFetchInFlight` in `web/ui.ts` and `web/touch/app.ts` · [audit](../audit/2026-12-23-code-audit.md) M10 | XS | The new file fetches its own schema |
| B30 | 2026-12-23 | 2026-12-23 | P2 | **A late schema wipes text typed in the desktop edit pop-up** | `web/ui.ts` `openExternalEdit` · [audit](../audit/2026-12-23-code-audit.md) M11 | XS | Typed text survives a re-render |
| B31 | 2026-12-23 | 2026-12-23 | P2 | **The touch app fails offline on the deployed site** | `web/sw.js` caches a redirect · [audit](../audit/2026-12-23-code-audit.md) M12 | S | The deployed touch app loads offline |
| B32 | 2026-12-23 | 2026-12-23 | P2 | **Android "Open with" ignores a file already opened in this run** | `web/touch/app.ts` `openedUrlsHandled` · [audit](../audit/2026-12-23-code-audit.md) M13 | XS | Opening the same file twice works on a device |
| B33 | 2026-12-23 | 2026-12-23 | P3 | **The TUI event loop is one 584-line function with about 5% line coverage** | `tui/mod.rs` `run_event_loop` · [audit](../audit/2026-12-23-code-audit.md) M14 | M | Key handling is testable without a terminal |
| B34 | 2026-12-23 | 2026-12-23 | P2 | **Property tests only round-trip fixtures and generate no edits** | `tests/roundtrip_proptest.rs` · [audit](../audit/2026-12-23-code-audit.md) M15 | S | Generated edit sequences run in all three formats |
| B35 | 2026-12-23 | 2026-12-23 | P3 | **The desktop app mishandles a UTF-8 BOM** | `confy-tauri/src/lib.rs` `read_opened` · [audit](../audit/2026-12-23-code-audit.md) L1 | S | A BOM file opens and keeps its BOM on save |
| B36 | 2026-12-23 | 2026-12-23 | P3 | **The "Empty document" hint stays after a no-match search** | `web/render.ts` `renderTree` · [audit](../audit/2026-12-23-code-audit.md) L2 | XS | Clearing the search removes the hint |
| B37 | 2026-12-23 | 2026-12-23 | P3 | **A document `pointerdown` listener leaks per numeric-field render** | `web/panel.ts` · [audit](../audit/2026-12-23-code-audit.md) L3 | XS | Listener count stays constant across renders |
| B38 | 2026-12-23 | 2026-12-23 | P3 | **The breadcrumb freezes after its menu is dismissed by an outside click** | `web/breadcrumb.ts` `frozenPath` · [audit](../audit/2026-12-23-code-audit.md) L4 | XS | The breadcrumb follows the cursor again |
| B39 | 2026-12-23 | 2026-12-23 | P3 | **`SETTINGS.JSON` is parsed as TOML on the web** | `web/host-io.ts` `formatFromName` is case-sensitive · [audit](../audit/2026-12-23-code-audit.md) L5 | XS | Extensions match in any case |
| B40 | 2026-12-23 | 2026-12-23 | P3 | **The search box keeps its text after a new file opens** | `web/ui.ts` `openText` · [audit](../audit/2026-12-23-code-audit.md) L6 | XS | The box and the active filter agree |
| B41 | 2026-12-23 | 2026-12-23 | P3 | **The deployed site sends no CSP (hardening; no unescaped sink found)** | `web/` deploy headers · [audit](../audit/2026-12-23-code-audit.md) L7 | S | A CSP ships and the site still works |
| B42 | 2026-12-23 | 2026-12-23 | P3 | **`release.yml` uses `cargo-binstall@main` in a job with `contents: write`** | `.github/workflows/release.yml` · [audit](../audit/2026-12-23-code-audit.md) L8 | XS | The action is pinned to a commit |
| B43 | 2026-12-23 | 2026-12-23 | P2 | **31 open Dependabot alerts (11 high, 14 medium, 6 low) in the VS Code extension's packaging tool** — all ten flagged packages come in through `@vscode/vsce`; none ship in the extension, but `publish-vscode.yml` runs `vsce` with the marketplace token | `editors/vscode/package-lock.json`; `npm ls --package-lock-only`; Dependabot PR #4 covers two packages. A trial `npm audit fix --package-lock-only` left 12 of 28 on 2026-12-23, so some need a newer `vsce` or an override | S | No open alert for `editors/vscode/package-lock.json`, or each remaining one dismissed with a reason; VS Code CI passes and `vsce package` still builds the VSIX |

---

## Pending verification

Landed and reviewed, but the proof needs something this workstation does not have. A row
leaves here when the named job or machine has actually exercised it — not when someone is
confident it will.

| Item | Closed by | Verifies when | Fallback |
|---|---|---|---|
| The MSIX manifest's one-`<Application>` shape with the alias declared on the `uap3:Extension` itself (landed 2026-09-18). Still missing: The **Store's own package-acceptance validation**. `makeappx pack` and the installed alias were verified on Windows; the headless-app rejection that killed the previous shape came from Partner Center, not from `makeappx`, so only a real submission clears it | `5b4bf5f` | The next `publish-msstore` run, i.e. the next release tag. **Re-checked 2026-11-20:** `Publish to Microsoft Store` succeeded on 2026-09-18 (v1.3.3) and 2026-10-22 (v1.3.4), both after `5b4bf5f`; the row closes once Partner Center shows that submission certified (job success alone is the upload, not the certification) | Revert `5b4bf5f` |
| Store listing privacy-policy URL updated in Partner Center at next confy release (from `B2`/`D35`). Expected value is unchanged — <https://confy.turkeyang.net/privacy>, served from `web/privacy.html`, which did not move; no store field ever pointed at a GitHub path to `PRIVACY.md`. Still missing: someone confirming in the Partner Center *Store listings* page (and the Play / VS Marketplace dashboards) that the field holds that URL, per [`MSIX_STORE.md`](../reference/MSIX_STORE.md) step 6 | `D35` (repo-docs Wave C, 2026-11-20) | The next confy release's Microsoft Store submission | Set the field to <https://confy.turkeyang.net/privacy> by hand in each dashboard |
| GitHub Release page showed the commit message instead of the tag's notes: `actions/checkout` before v6.0.2, without a `ref:` input, replaces the annotated tag with its commit. The publish job in `.github/workflows/release.yml` now fetches the tag again before reading it | `fix: show the tag's notes on the GitHub Release page` (2026-12-23) | The next release's page shows the tag's notes without a manual edit | `gh release edit <tag> --notes-file <file>` |

---

## Awaiting external

Blocked on a person or a third party, so not counted as open. Kept here because the
alternative is what happened to the `HeadlessAppBypass` waiver: it lived only inside a debug
record, which then froze, and the action would have disappeared with it.

| Item | Blocked on | Ready when |
|---|---|---|
| **Google Play distribution.** Release signing (`keystore.properties`) and the tag-derived `versionCode` are verified end-to-end on real hardware (2026-08-06), and Save As / share-chooser visibility with them; what is absent is the account, testers, and `publish-play.yml` (opened 2026-09-18) | A Google Play Console account (owner action, paid registration) | `publish-play.yml` + a `publish-gate-play` job, per [`../reference/RELEASES.md`](../reference/RELEASES.md)'s Play row, which stays the description of the channel |

---

## Watching

Each entry ends with an explicit **Trigger** — the observation that would move it to Open —
and the date it was last re-read. Without a trigger a "watching" item is indistinguishable
from a forgotten one. This section is also the **single source of truth for deliberately
deferred dependency decisions**: `docs/reference/development.md` §Known Risks and
`docs/reference/ARCHITECTURE.md` §Dependency surface describe the *risk and its measured
scope* and link here for the decision; they do not restate it.

| ID | Item | Why not now | Trigger | Re-read |
|---|---|---|---|---|
| W1 | **A rejected Block reports a document-space offset, not a buffer one** | Moved here from Open on 2026-09-15: the row assumed a document offset was already in hand and only needed `offset - start` arithmetic. It is not. Per backend — TOML has one upstream (`taplo::parser::Error { range: TextRange, .. }`) but `reparse_document` discards it via `e.to_string()`; **JSON and the YAML subset track no offsets at all** (`parse(&str) -> Result<GreenNode, String>`, lexers emit `(SyntaxKind, String)`). The real prerequisite is span tracking in two hand-rolled lossless parsers, plus a new `SessionSnapshot` field (cross-host) and a `None` rule for an error that legally lands *outside* the spliced region (unclosed delimiter, or a duplicate key far away). A TOML-only fix would book format-parity debt. Against that: a Block is typically 1-10 lines and every host already keeps the user's text on rejection (TUI re-spawn loop; web/touch modal stays open). | the JSON or YAML parser gaining spans for some other reason — the arithmetic is then cheap; today it is two parser rewrites. | 2026-09-18 |
| W2 | **`taplo` is unmaintained upstream** | The maintainer stepped down in Dec 2024 ([tamasfe/taplo#715](https://github.com/tamasfe/taplo/issues/715)) and `rowan =0.15.18` is exact-pinned to match taplo's internal version. **Decision: do not migrate** — `tombi`, the community's suggested target, is still not a usable dependency. The measured used surface and the ~1,240-LOC vendoring scope are in `docs/reference/ARCHITECTURE.md` §Dependency surface. | `rust-ci.yml`'s `cargo audit` step flagging a `rowan` / `taplo` / `ahash` advisory — then vendor that surface, do not migrate pre-emptively. | 2026-09-18 |
| W3 | **`ureq` stays on 2.x** | `Cargo.toml` pins `ureq = "2"`, used only by `confy-tui`'s schema fetch; the 3.x rewrite changes the request/response API for no gain confy can use. Deliberately deferred when `jsonschema` and `fuzzy-matcher` were upgraded (`1959801`, F11) — recorded here because until 2026-09-18 that decision existed only inside a *Done* row's prose, i.e. it was on its way to being redone by accident. | a `cargo audit` advisory on `ureq` 2.x, or a schema-fetch feature that needs a 3.x-only capability. | 2026-09-18 |
| W4 | **`JsonDocument` does not override `rename_key_segs`.** | TOML and YAML both do, to decode a rename's literal with their own key lexer. Not a live defect — JSON keys are always quoted, so the trait default coincides — but it is the last asymmetry in that area, and it would become a defect if JSON ever grew unquoted keys. | JSON accepting an unquoted key, or any second backend-specific behavior appearing on that trait default. | 2026-09-18 |
| W5 | **The YAML subset lexer accepts unterminated scalars.** | `x: "unclosed`, `x: [1, ` and `x: {a: ` all lex as plain scalars. This was filed as half of F14 and is **not** a defect: `AnyDocument::from_str_as` accepts the same text from disk, so `Replace` and load agree. Tightening one without the other would mean a value you can open but cannot retype. Only fix these together, and only if the subset parser is made strict on purpose. Asserted as the documented exception in `tests/format_parity.rs` (F8), so the day it changes, a test says so. | a decision to make the YAML subset parser strict — which must move load and `Replace` together, never one alone. | 2026-09-18 |
| W6 | **The two web palettes are not the same set.** | `web/style.css` defines `--drop` (the drop-indicator green, also the desktop status line's Success hue); `web/touch/style.css` does **not** define it at all, so `var(--drop)` silently falls back to `currentColor` on touch — caught 2026-09-09 only because a computed-style check contradicted the screenshot. The touch severity toasts use `--t-string` for Success instead, with the reason in the CSS comment. A shared token file would remove the class of bug; not worth it for one token. | a second token needing to be shared across the two palettes — one is a comment, two is a file. | 2026-09-18 |
| W7 | **`Into([])` resolution — settled 2026-09-14 on main at `21cbea9`: it appends.** | Measured as S0 evidence E3 of the root-hidden record: `Into([])` is paste-slot **index 0** yet `slot_target` resolves it to `Target { parent: [], index: children.len() }` — the document's *end* — while `After([])` resolves to index 0, the top. The branch's "prepend" observation does not reproduce and is treated as a branch-mode artifact. This contradiction between screen order and resolution is P4, and D5 of `docs/spec/2026-09-11-root-hidden-alignment-design.md` re-orders it away. | D5 landing (it removes the contradiction), or a user report of a paste landing at the wrong end. | 2026-09-18 |
| W8 | **Structured row-diff transport (the old G2 idea).** | The full-snapshot transport is the shipped baseline; if re-render latency ever becomes measurable on large files, the additive upgrade is a `delta` field on `SessionSnapshot` (or a sibling `dispatchDelta`) plus `Path`-keyed row patching, with `snapshot()` kept as the resync fallback. Nothing is built, and the `Path`-keyed `ViewRow` already is the identity such a diff would key on. Moved here from `WEBUI.md` on 2026-09-15 — `docs/reference/` carries current behavior, not roadmap. | re-render latency becoming *measurable* on a real document, per the perf domain's rule that the axis is chosen from a measurement. | 2026-09-18 |
| W9 | **Root `CHANGELOG.md` is growing at the pre-split rate again** | The 2026-09-09 split (F12) cut it to 119 KB by archiving v0.x verbatim under `docs/reference/changelog/`; nine days later it is **201 KB**, all of it `[Unreleased]` + v1.x. Nothing can be archived yet and nothing should be: `release.yml`'s `verify-versions` greps the **root** file for `## [vX.Y.Z]`, so archiving the series the next tag belongs to hard-fails a tagged build after the tag is pushed. | the first release of a **v2.x** series — then v1.x moves verbatim to `docs/reference/changelog/v1.x.md` with an index row, per `changelog/README.md`'s own rule. | 2026-09-18 |

---

## Done

| ID | Closed | Finding | Closed by |
|---|---|---|---|
| D36 | 2026-12-23 | **Desktop web keeps the old Raw write buffer when another file opens; saving writes file A over file B** (was `B3`) — reproduced and re-checked on the real web app · [audit](../audit/2026-12-23-code-audit.md) C1 | `04fff17` |
| D37 | 2026-12-23 | **Answering a collision prompt pastes at the cursor, not the chosen target** (was `B9`) — reproduced and re-checked on the real binary · [audit](../audit/2026-12-23-code-audit.md) H3 | `c781c24` |
| D38 | 2026-12-23 | **Switching a YAML scalar's style or number notation pulls its trailing comment into the value** (was `B11`) — reproduced and re-checked on the real binary · [audit](../audit/2026-12-23-code-audit.md) H5 | `74f42ac` |
| D39 | 2026-12-23 | **TUI save replaces a symlink with a regular file** (was `B12`) — reproduced and re-checked on the real binary · [audit](../audit/2026-12-23-code-audit.md) H6 | `7252dc5` |
| D40 | 2026-12-23 | **TUI Convert overwrites an existing destination without asking, against README** (was `B14`) — reproduced and re-checked on the real binary · [audit](../audit/2026-12-23-code-audit.md) H8 | `b2b27fe` |
| D41 | 2026-12-23 | **`$EDITOR` opened from the Action menu runs in the raw terminal** (was `B15`) — reproduced and re-checked on the real binary · [audit](../audit/2026-12-23-code-audit.md) H9 | `d2e124a` |
| D42 | 2026-12-23 | **Web Save ignores a dirty Raw buffer but reports "Saved"** (was `B16`) — reproduced and re-checked on the real web app · [audit](../audit/2026-12-23-code-audit.md) H10 | `04fff17` |
| D43 | 2026-12-23 | **Save As to an unrecognised extension keeps editing the original while reporting success** (was `B17`) — reproduced and re-checked on the real web app · [audit](../audit/2026-12-23-code-audit.md) H11 | `9b84f0e` |
| D44 | 2026-12-23 | **`confy <url>` overwrites an existing local file** (was `B22`) — reproduced and re-checked on the real binary · [audit](../audit/2026-12-23-code-audit.md) M3 | `83e6a6d` |
| D45 | 2026-12-23 | **Nudging a number under a quoted key drops the quotes: YAML is corrupted, TOML refuses** (was `B23`) — reproduced and re-checked on the real binary · [audit](../audit/2026-12-23-code-audit.md) M4 | `487429a` |
| D46 | 2026-12-23 | **Rust, Web and VS Code CI were disabled and no release path ran `cargo test`** (was `B19`) — all three re-enabled and green on GitHub; the publish job needs a `test` job; the release dry run, which the version gate had made skip every build, builds all artifacts again · [audit](../audit/2026-12-23-code-audit.md) H13 | `2b6af15`, `fe6fc8e` |
| D47 | 2026-12-23 | **11 RustSec advisories** (was `B20`) — lockfile-only update; `cargo audit` passes locally and in Rust CI · [audit](../audit/2026-12-23-code-audit.md) M1 | `7353afc` |
| D35 | 2026-11-20 | **Root `PRIVACY.md` and `crates/confy-tauri/msix/STORE.md` lived outside `docs/`** (was `B2`) — moved with `git mv` to [`docs/reference/PRIVACY.md`](../reference/PRIVACY.md) and [`docs/reference/MSIX_STORE.md`](../reference/MSIX_STORE.md); live citations updated (`README.md`, `CONTEXT.md`, `RELEASES.md`, `ARCHITECTURE.md`, `TAURI.md`, `AppxManifest.xml` ×2, `pack-msix.ps1` ×2, `release.yml`), frozen records path-repaired (`docs/debug/2026-09-17-msix-headless-cli-handoff.md`, `docs/audit/2026-09-18-documentation-audit.md`), released CHANGELOG sections left as written. Done ahead of the release the row named: the public privacy URL is served from `web/privacy.html`, which did not move, so no live link breaks. Partner Center check tracked under Pending verification | this commit (`docs: repo-docs wave C`) |
| D1 | 2026-09-18 | **The `?` help overlay printed a raw catalog key** — `help_legend_text`'s hardcoded row counts overshot the catalog by one in two formats (`[2, 6, 6]`/`[3, 7, 14]` against 5 `json.containers.*` and 6 `yaml.containers.*`), so `tr`'s documented "bug signal" branch leaked `tui.help.legend.json.containers.6` / `…yaml.containers.7` as a visible legend row on every JSON and YAML file in both languages. Counts corrected; the guard is exhaustive rather than a second copy of them — `legend_requests_no_missing_catalog_key` renders 3 formats × 2 languages and asserts no output contains `tui.help.legend.`. Reproduced and confirmed on the real binary both ways. Found by [`../audit/2026-09-18-documentation-audit.md`](../audit/2026-09-18-documentation-audit.md) §1 | closed by the commit that added this row (no hash: citing one from inside its own commit is the dangling-citation trap CLAUDE.md §Commit citations describes) |
| D2 | 2026-09-18 | **`help.row.convert` still said "(Root node)"** in both catalogs — and it is a *shared* key, so the phrasing ADR 0013 retired was on screen in the TUI `?` overlay and the web/touch help panel, two weeks after no host drew a Root row. The 2026-09-15 sweep struck the same wording from `README.md` and missed the catalog. Three more orphaned keys `adfc3b1` missed went with it (`tui.status.filter-results-status`, `web.common.confirm`, `web.help.title`); 433 → 430 keys each, parity intact | `2828c38` (closed by the commit that added this row; hash looked up 2026-11-20) |
| D3 | 2026-09-18 | **`web/package-lock.json`'s root `.version` had drifted to `0.18.1`** — resynced once to `1.3.2` (`npm install --package-lock-only`) and then **declared unmanaged**: CLAUDE.md §Release process now says so and says why (nothing consumes it — `verify-versions` doesn't check it, `build.mjs` reads `package.json`, `npm ci` warns only on dependency-tree drift), so it deliberately does *not* join the release checklist | `e1a4d91` (closed by the commit that added this row (no hash: citing one from inside its own commit is the dangling-citation trap CLAUDE.md §Commit citations describes); hash looked up 2026-11-20) |
| D4 | 2026-09-18 | **The MSIX Store package's second, unusable Start-menu tile and its GUI-launching `confy` alias** — closed by the *no-waiver* route, so the `HeadlessAppBypass` waiver email (P1 of the handoff) was never needed and is dropped: one `<Application>` node, the alias declared on the `uap3:Extension` itself (`Executable="confy.exe" EntryPoint="Windows.FullTrustApplication"`). Verified on Windows 2026-09-18 — `makeappx pack` succeeds, `%LOCALAPPDATA%\Microsoft\WindowsApps\confy.exe --help` prints the TUI usage (the winget `confy.exe` that shadowed the alias stub is why the regression hid for two weeks). The Store's own package validation is a *Pending verification* row above | `5b4bf5f` |
| D5 | 2026-09-18 | **VS Code Raw-write parity P1-P4** — `window.confirm` → the shared in-page `#confirm-modal` (+ `web/no-native-modal.spec.mjs`), `edit`/`request-save`/`convert-save` serialized through `editors/vscode/src/writeQueue.ts`, write-mode entry refused while `staleTree`, and `rearmRawWriteAfterReload` on a `text-changed` reload; buffer-scoped undo/redo followed in `41eb0fb`. Only P5 (the host-owned "…" menu wording) is still open, as its narrowed row above | `3573085`, `41eb0fb` |
| D6 | 2026-09-16 | Desktop web tree lost its scroll on the Raw round trip (`#treeWrap` clamped to 0) and re-derived the viewport from the cursor on every render — saved/restored + anchor-gated `scrollIntoView`; evidence in [`../audit/2026-09-16-scroll-preservation-audit.md`](../audit/2026-09-16-scroll-preservation-audit.md). The Firefox caret-scroll sibling landed with it | `b31d353`, `c29afec` |
| D32 | 2026-09-15 | **Convert warnings bypass i18n** — the thirteen lossy-normalization notes are now a structured `ConvertWarning` enum in `model/` with `catalog_key()`, translated at the edge (`Session`'s convert projection, the CLI); `ConvertView.warnings` stays `Vec<String>`, so the wasm wire contract and every host renderer are untouched. The row's own examples were invented: convert never drops comments and never merges duplicate keys | `d9b7771` |
| D33 | 2026-09-15 | **The trailing-comment double pass** — closed as **stale**, not fixed. `edit_commit` splits the comment off before building the fragment, so `replace_value` returns `None` and `cst_edit::apply`'s `Mutation::Replace` arm takes its `None => tree` branch: a plain inline value edit on a commented Node never calls `set_trailing_comment`. No host commits per keystroke either (TUI on `Enter`, web on `Enter`/`blur`). The spec §1 **14× does not reproduce**: measured 2026-09-15 on 5000 sections (release, median of 9) — TOML `Replace` 227 ms with or without a trailing comment on the Node, `SetTrailingComment` 615 ms, `Replace` with a comment-bearing fragment 664 ms (2.7–2.9×, and only when the user changes a comment); YAML 59–61 ms on every route. Reopen only on a fresh measurement | `d9b7771` |
| D34 | 2026-09-15 | **Q4 — caret → cursor** shipped: `Session::node_at_offset` (innermost containing Node, also on the wasm surface), `codeUnitToByte` as `byteToCodeUnit`'s inverse, and a guarded Raw-pane caret listener (one-shot latch + 50 ms debounce + identity short-circuit). Verified in a real browser in both Raw states, including the dirty-write-buffer gate | `3f2b4d1` |
