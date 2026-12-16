# Backlog — Done archive

Older Done rows moved verbatim from [BACKLOG.md](BACKLOG.md) (`docs.backlog-archive`), order kept.

| ID | Closed | Finding | Closed by |
|---|---|---|---|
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
