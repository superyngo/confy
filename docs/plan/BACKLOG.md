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

One row open, ID `B1` (`B2`, the PRIVACY/STORE move added 2026-11-19, closed 2026-11-20 as Done `D35`). Re-verified against the code on 2026-09-18: of the three rows the 2026-09-17
refile sweep opened, the VS Code one was already four-fifths shipped when it was written
(`3573085`, v1.3.1, the day *before*) and the MSIX one closed the same week — the sweep filed
the debug docs' fix plans verbatim without checking them against `git log`. Only the residue
below is real.

| ID | Opened | Verified | Pri | Finding | Evidence | Effort | Acceptance |
|---|---|---|---|---|---|---|---|
| B1 | 2026-09-17 | 2026-11-20 | P3 | **VS Code's "…" More Actions menu is hardcoded English** — `editors/vscode/package.json` carries the titles inline and there is no `package.nls.json` / `package.nls.zh-tw.json`, so `confy: Save As / Convert…`, `Help`, `About`, `Theme` and `Language` ignore the shared catalog that web and the Tauri menu both read. P5 of the fix plan, and the last of its five (re-verified 2026-11-20: still no `editors/vscode/package.nls*.json`; narrowed 2026-09-18: **P1-P4 shipped in `3573085`**, and the buffer undo/redo gap found later shipped in `41eb0fb`) | [`docs/debug/2026-09-16-vscode-pane-edit-parity.md`](../debug/2026-09-16-vscode-pane-edit-parity.md) §2 (the divergence) and §7 P5 | S | `package.nls*.json` per VS Code's own localization mechanism, wording taken from the catalog keys §2 tabulates; `editors/vscode` `check`/`build` pass. **Scope is the five host-owned titles only** — settled 2026-09-18: whole-file editing is reached through the Action menu (`core.action.edit-document`) and Apply/Cancel through the crumbs band, neither has ever been a "…"-menu entry on any host, so §2's last table row is not a gap |

---

## Pending verification

Landed and reviewed, but the proof needs something this workstation does not have. A row
leaves here when the named job or machine has actually exercised it — not when someone is
confident it will.

| Item | Closed by | Verifies when | Fallback |
|---|---|---|---|
| The MSIX manifest's one-`<Application>` shape with the alias declared on the `uap3:Extension` itself (landed 2026-09-18). Still missing: The **Store's own package-acceptance validation**. `makeappx pack` and the installed alias were verified on Windows; the headless-app rejection that killed the previous shape came from Partner Center, not from `makeappx`, so only a real submission clears it | `5b4bf5f` | The next `publish-msstore` run, i.e. the next release tag. **Re-checked 2026-11-20:** `Publish to Microsoft Store` succeeded on 2026-09-18 (v1.3.3) and 2026-10-22 (v1.3.4), both after `5b4bf5f`; the row closes once Partner Center shows that submission certified (job success alone is the upload, not the certification) | Revert `5b4bf5f` |
| Store listing privacy-policy URL updated in Partner Center at next confy release (from `B2`/`D35`). Expected value is unchanged — <https://confy.turkeyang.net/privacy>, served from `web/privacy.html`, which did not move; no store field ever pointed at a GitHub path to `PRIVACY.md`. Still missing: someone confirming in the Partner Center *Store listings* page (and the Play / VS Marketplace dashboards) that the field holds that URL, per [`MSIX_STORE.md`](../reference/MSIX_STORE.md) step 6 | `D35` (repo-docs Wave C, 2026-11-20) | The next confy release's Microsoft Store submission | Set the field to <https://confy.turkeyang.net/privacy> by hand in each dashboard |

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
| D35 | 2026-11-20 | **Root `PRIVACY.md` and `crates/confy-tauri/msix/STORE.md` lived outside `docs/`** (was `B2`) — moved with `git mv` to [`docs/reference/PRIVACY.md`](../reference/PRIVACY.md) and [`docs/reference/MSIX_STORE.md`](../reference/MSIX_STORE.md); live citations updated (`README.md`, `CONTEXT.md`, `RELEASES.md`, `ARCHITECTURE.md`, `TAURI.md`, `AppxManifest.xml` ×2, `pack-msix.ps1` ×2, `release.yml`), frozen records path-repaired (`docs/debug/2026-09-17-msix-headless-cli-handoff.md`, `docs/audit/2026-09-18-documentation-audit.md`), released CHANGELOG sections left as written. Done ahead of the release the row named: the public privacy URL is served from `web/privacy.html`, which did not move, so no live link breaks. Partner Center check tracked under Pending verification | this commit (`docs: repo-docs wave C`) |
| D1 | 2026-09-18 | **The `?` help overlay printed a raw catalog key** — `help_legend_text`'s hardcoded row counts overshot the catalog by one in two formats (`[2, 6, 6]`/`[3, 7, 14]` against 5 `json.containers.*` and 6 `yaml.containers.*`), so `tr`'s documented "bug signal" branch leaked `tui.help.legend.json.containers.6` / `…yaml.containers.7` as a visible legend row on every JSON and YAML file in both languages. Counts corrected; the guard is exhaustive rather than a second copy of them — `legend_requests_no_missing_catalog_key` renders 3 formats × 2 languages and asserts no output contains `tui.help.legend.`. Reproduced and confirmed on the real binary both ways. Found by [`../audit/2026-09-18-documentation-audit.md`](../audit/2026-09-18-documentation-audit.md) §1 | closed by the commit that added this row (no hash: citing one from inside its own commit is the dangling-citation trap CLAUDE.md §Commit citations describes) |
| D2 | 2026-09-18 | **`help.row.convert` still said "(Root node)"** in both catalogs — and it is a *shared* key, so the phrasing ADR 0013 retired was on screen in the TUI `?` overlay and the web/touch help panel, two weeks after no host drew a Root row. The 2026-09-15 sweep struck the same wording from `README.md` and missed the catalog. Three more orphaned keys `adfc3b1` missed went with it (`tui.status.filter-results-status`, `web.common.confirm`, `web.help.title`); 433 → 430 keys each, parity intact | `2828c38` (closed by the commit that added this row; hash looked up 2026-11-20) |
| D3 | 2026-09-18 | **`web/package-lock.json`'s root `.version` had drifted to `0.18.1`** — resynced once to `1.3.2` (`npm install --package-lock-only`) and then **declared unmanaged**: CLAUDE.md §Release process now says so and says why (nothing consumes it — `verify-versions` doesn't check it, `build.mjs` reads `package.json`, `npm ci` warns only on dependency-tree drift), so it deliberately does *not* join the release checklist | `e1a4d91` (closed by the commit that added this row (no hash: citing one from inside its own commit is the dangling-citation trap CLAUDE.md §Commit citations describes); hash looked up 2026-11-20) |
| D4 | 2026-09-18 | **The MSIX Store package's second, unusable Start-menu tile and its GUI-launching `confy` alias** — closed by the *no-waiver* route, so the `HeadlessAppBypass` waiver email (P1 of the handoff) was never needed and is dropped: one `<Application>` node, the alias declared on the `uap3:Extension` itself (`Executable="confy.exe" EntryPoint="Windows.FullTrustApplication"`). Verified on Windows 2026-09-18 — `makeappx pack` succeeds, `%LOCALAPPDATA%\Microsoft\WindowsApps\confy.exe --help` prints the TUI usage (the winget `confy.exe` that shadowed the alias stub is why the regression hid for two weeks). The Store's own package validation is a *Pending verification* row above | `5b4bf5f` |
| D5 | 2026-09-18 | **VS Code Raw-write parity P1-P4** — `window.confirm` → the shared in-page `#confirm-modal` (+ `web/no-native-modal.spec.mjs`), `edit`/`request-save`/`convert-save` serialized through `editors/vscode/src/writeQueue.ts`, write-mode entry refused while `staleTree`, and `rearmRawWriteAfterReload` on a `text-changed` reload; buffer-scoped undo/redo followed in `41eb0fb`. Only P5 (the host-owned "…" menu wording) is still open, as its narrowed row above | `3573085`, `41eb0fb` |
| D6 | 2026-09-16 | Desktop web tree lost its scroll on the Raw round trip (`#treeWrap` clamped to 0) and re-derived the viewport from the cursor on every render — saved/restored + anchor-gated `scrollIntoView`; evidence in [`../audit/2026-09-16-scroll-preservation-audit.md`](../audit/2026-09-16-scroll-preservation-audit.md). The Firefox caret-scroll sibling landed with it | `b31d353`, `c29afec` |
| D7 | 2026-09-09 | Double serialize per mutation — `sync_schema_hint` now takes the text | `57630e4` |
| D8 | 2026-09-09 | TOML `Move` quadratic — live-index release in `move_nodes`/`delete`, −48% | `57630e4` |
| D9 | 2026-09-09 | JSON/JSONC parser-simplification plan — premise refuted, both halves already done | (record closed) |
| D10 | 2026-09-09 | **F1** Remark semantics unified — own-line rule, uniform `Unsupported`, array elements now remarkable in TOML+JSON | `72805c0` |
| D11 | 2026-09-09 | **F2** 3-format parity suite — `tests/format_parity.rs`, 9 behaviors, exhaustive-`match` fixtures | `72805c0` |
| D12 | 2026-09-09 | **F14** YAML `Replace` silently dropped everything past the first node — now `Fragment("fragment must be a single value")`; two of the four filed rows were misdiagnosed and moved to *Watching* | `08fc59c` |
| D13 | 2026-09-09 | **F3** TUI `~` overlay windowed the ring's head — now the tail, with a `last N of M` title and an empty-ring line | `0db6b79` |
| D14 | 2026-09-09 | **F4** Web `?diag=1` cursor now resets on session swap — the record's "8 replacement sites" was one (`openText`) | `ccb0999` |
| D15 | 2026-09-09 | **F5** Touch `sev-*` toasts styled — border/left-bar tint per severity, matching the desktop status hues | `4379723` |
| D16 | 2026-09-09 | **F6** `json/edit.rs` split — 8 production files (max 377 lines, was 1,774 in one) + sibling `tests.rs`; all 67 tests preserved | `739132e` |
| D17 | 2026-09-09 | **F7** Diag taps moved `dispatch()` → `apply()` — the TUI's `~` ring went 0 → 32 events on the same 16 keystrokes; the filed "~15-20 bypass sites" was 5, of which 4 now go through Intents (`ConvertWriteDone`, `SetStrictJson`, `SetPasteSlot`) | `8cc0ccb` |
| D18 | 2026-09-09 | **F8** `MutateError` taxonomy documented + enforced — Root delete `NotFound`→`Unsupported` (3 backends), JSON unterminated string `Illegal`→`Fragment` (lexer emits ERROR), 2 new parity tests | `8cc0ccb` |
| D19 | 2026-09-09 | **F15** `?diag=1` drain extracted to shared `web/diag.ts`; touch went 0 → 12 logged lines on 3 keystrokes, desktop unaffected | `5612849` |
| D20 | 2026-09-09 | **F13** `.cargo/config.toml` with `incremental = false` — `target/debug/incremental` was 23 GB / 120k files (47% of `target/`) for ~1.6 s per edit rebuild | `1959801` |
| D21 | 2026-09-09 | **F11** `jsonschema 0.30 → 0.55` (fields became methods) and `fuzzy-matcher 0.3 → nucleo-matcher 0.3` (unmaintained → maintained); `ureq 2` still deliberately deferred | `1959801` |
| D22 | 2026-09-09 | **F9** — premise refuted by measurement (undo is 15 ms at 1 MB; a green tree costs ~70× its text). Fixed the real axis instead: a 16 MiB byte cap beside the 200-entry cap, ADR 0003 amended | `88215e1` |
| D23 | 2026-09-09 | **F10** — three live-index rules, not one: spans from the index, section text off the green tree, `insert_with` owns and drops its index before the splice. `Move ×8` 2.27 s → 158 ms (−93%) | `5691819` |
| D24 | 2026-09-09 | **F12** — `CHANGELOG.md` split by series: root keeps `[Unreleased]` + v1.x (534 KB → 119 KB), v0.x archived verbatim under `docs/reference/changelog/` | `9f7c58e` |
| D25 | 2026-09-14 | **The clipboard could be armed with the Root, dead-ending the modal lock** (retrospective P1) — closed by ADR 0013 D7's `guard_root_operand` + D1 (the Root has no row to put a cursor on) | `74eace5`, `e780379` |
| D26 | 2026-09-14 | **Two web-only blank trees** (retrospective P2) — closed structurally: D2 expands the Root by contract (`0`/`Space` can no longer hide the first layer) and D11 retired the `[G] root` facet | `74eace5`, `e780379`, `4328778` |
| D27 | 2026-09-14 | **The TUI still drew the Root row / ADR 0013 was accepted but unimplemented** — closed by `docs/plan/2026-09-11-root-hidden-alignment.md` T0–T12: no host draws the Root, all seven web stand-ins deleted | `dc69a47`…`4328778` |
| D28 | 2026-09-14 | **P3** The web has no entry point for whole-document operations — root-hidden retrospective P3, closed by `docs/plan/2026-09-14-raw-write-mode.md` T1–T10 (`Intent::BeginEditDocument`, `ActionId::EditDocument`, desktop Raw pane write mode, touch's existing sheet, VS Code suppressed per R10; ADR 0014) | `5190d7a`…`d54539a` |
| D29 | 2026-09-15 | A YAML multi-line comment block's extent stopped after its first line — `flush_comment_block` now records the run's **last** token, `extent_end_offset` walks the remaining `#` lines, and `yaml/edit/spans.rs`'s two local workarounds are gone (one algorithm for the block's end) | `c724ea8` |
| D30 | 2026-09-15 | Eleven orphaned i18n keys deleted from both catalogs — four `tui.prompt.*` prompt strings (the TUI renders core's question and uses the `.legend` siblings), `web.prompt.q.{arrayUpgrade,confirmQuit}`, `core.action.title`, and the four unreachable `web.host.{add.*,kind.no-options}` arms of `severity_of` (host-key count 23 → 19) | `adfc3b1` |
| D31 | 2026-09-15 | `Block` ↔ `Remark` relationship stated — both glossary entries and `MUTATIONS.md`'s Remark row now say Remark comments the Block's lines minus its trailing blank run, which is where the own-line rule comes from | `adfc3b1` |
| D32 | 2026-09-15 | **Convert warnings bypass i18n** — the thirteen lossy-normalization notes are now a structured `ConvertWarning` enum in `model/` with `catalog_key()`, translated at the edge (`Session`'s convert projection, the CLI); `ConvertView.warnings` stays `Vec<String>`, so the wasm wire contract and every host renderer are untouched. The row's own examples were invented: convert never drops comments and never merges duplicate keys | `d9b7771` |
| D33 | 2026-09-15 | **The trailing-comment double pass** — closed as **stale**, not fixed. `edit_commit` splits the comment off before building the fragment, so `replace_value` returns `None` and `cst_edit::apply`'s `Mutation::Replace` arm takes its `None => tree` branch: a plain inline value edit on a commented Node never calls `set_trailing_comment`. No host commits per keystroke either (TUI on `Enter`, web on `Enter`/`blur`). The spec §1 **14× does not reproduce**: measured 2026-09-15 on 5000 sections (release, median of 9) — TOML `Replace` 227 ms with or without a trailing comment on the Node, `SetTrailingComment` 615 ms, `Replace` with a comment-bearing fragment 664 ms (2.7–2.9×, and only when the user changes a comment); YAML 59–61 ms on every route. Reopen only on a fresh measurement | `d9b7771` |
| D34 | 2026-09-15 | **Q4 — caret → cursor** shipped: `Session::node_at_offset` (innermost containing Node, also on the wasm surface), `codeUnitToByte` as `byteToCodeUnit`'s inverse, and a guarded Raw-pane caret listener (one-shot latch + 50 ms debounce + identity short-circuit). Verified in a real browser in both Raw states, including the dirty-write-buffer gate | `3f2b4d1` |
