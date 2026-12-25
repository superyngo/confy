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
  source; its items are all in *Done* and the section was removed from the reference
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

3 rows open: `B92`, `B95` and `B96`. All 40 findings (`B3`–`B42`) of the [2026-12-23 code audit](../audit/2026-12-23-code-audit.md) are closed; its evidence labels say
which were reproduced and which only traced in code. Its step 1 closed as Done (now in [BACKLOG-done.md](BACKLOG-done.md)) `D36`–`D45`, step 2 as `D46`–`D47`,
step 3 as `D48`–`D49` (C2 with M5) and `D54`–`D56` (H7, H12, M9), and step 4 as `D57`–`D61` and `D65` (H2, C3, H1, M15, C4, H4).

Order set on 2026-12-24: the P2 rows (`B21`, `B25`, `B31`, `B43`, `B60`; done), then all P3 rows as one batch (done), then a release (v1.4.0, 2026-12-25). What turns up
on the way is only recorded, unless it loses data or keeps a file from being saved.

`B2`, the PRIVACY/STORE move added 2026-11-19, closed 2026-11-20 as Done `D35`. Re-verified against the code on 2026-09-18: of the three rows the 2026-09-17
refile sweep opened, the VS Code one was already four-fifths shipped when it was written
(`3573085`, v1.3.1, the day *before*) and the MSIX one closed the same week — the sweep filed
the debug docs' fix plans verbatim without checking them against `git log`. Only the residue
below is real.

| ID | Opened | Verified | Pri | Finding | Evidence | Effort | Acceptance |
|---|---|---|---|---|---|---|---|
| B92 | 2026-12-25 | 2026-12-25 | P3 | **The website's CSP blocks the visitor statistics that Cloudflare adds to the page** — the site works, but the script `static.cloudflareinsights.com/beacon.min.js` does not run and the browser console shows an error | Seen on the live site after v1.4.0; `web/_headers` | XS | Decided 2026-12-25: the owner turns Web Analytics off in Cloudflare, which also fits the privacy policy. Done when the live page no longer holds the script |
| B95 | 2026-12-25 | 2026-12-25 | P3 | **Inserting `[1]` as an element of a TOML array is refused when `Mutation::Insert` has no `suggested_key`** — not reachable in the app: `a` inserts a fixed start value, and `[1]` typed over it works (tried in the terminal app) | `parse_fragment_adapted` reads the text as a header; the only callers without the field pass start values or joined `key = value` rows | XS | Proposed: close without a change |
| B96 | 2026-12-25 | 2026-12-25 | P2 | **In a file with Windows line ends, most edits write new lines with `\n`** — the file then has both kinds; the values stay. TOML and JSON: add, paste, move, comments, blank lines, `K`, and commenting out in JSON. YAML: only blank lines and end-of-line comments | Tried with every kind of edit on a small file of each format, and in the terminal app (add a row, save). Only the YAML `splice` in `yaml/edit/rows.rs` follows the file; `finish` (TOML) and `validate_semantics` (JSON, YAML) see the whole text of nearly every edit | S | After any edit, a file that had only `\r\n` has only `\r\n`, except inside a TOML multi-line string, whose text is not changed |

---

## Pending verification

Landed and reviewed, but the proof needs something this workstation does not have. A row
leaves here when the named job or machine has actually exercised it — not when someone is
confident it will.

| Item | Closed by | Verifies when | Fallback |
|---|---|---|---|
| The MSIX manifest's one-`<Application>` shape with the alias declared on the `uap3:Extension` itself (landed 2026-09-18). Still missing: The **Store's own package-acceptance validation**. `makeappx pack` and the installed alias were verified on Windows; the headless-app rejection that killed the previous shape came from Partner Center, not from `makeappx`, so only a real submission clears it | `5b4bf5f` | The next `publish-msstore` run, i.e. the next release tag. **Re-checked 2026-11-20:** `Publish to Microsoft Store` succeeded on 2026-09-18 (v1.3.3) and 2026-10-22 (v1.3.4), both after `5b4bf5f`; the row closes once Partner Center shows that submission certified (job success alone is the upload, not the certification) | Revert `5b4bf5f` |
| Store listing privacy-policy URL updated in Partner Center at next confy release (from `B2`/`D35`). Expected value is unchanged — <https://confy.turkeyang.net/privacy>, served from `web/privacy.html`, which did not move; no store field ever pointed at a GitHub path to `PRIVACY.md`. Still missing: someone confirming in the Partner Center *Store listings* page (and the Play / VS Marketplace dashboards) that the field holds that URL, per [`MSIX_STORE.md`](../reference/MSIX_STORE.md) step 6 | `D35` (repo-docs Wave C, 2026-11-20) | The next confy release's Microsoft Store submission | Set the field to <https://confy.turkeyang.net/privacy> by hand in each dashboard |
| Android "Open with" opens a file already opened in this run (`B32`). Checked in a browser with a stand-in for the Tauri bridge. Still missing: the same on an Android device, warm and cold start | `687e281` | Opening the same file twice from a file manager works, and a cold start opens it once | Open the file from the app's own Open menu |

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
| W6 | **The two web palettes are not the same set.** | `web/style.css` defines `--drop` (the drop-indicator green, also the desktop status line's Success hue); `web/touch/style.css` does **not** define it at all, so `var(--drop)` silently falls back to `currentColor` on touch — caught 2026-09-09 only because a computed-style check contradicted the screenshot. The touch severity toasts use `--t-string` for Success instead, with the reason in the CSS comment. A shared token file would remove the class of bug; not worth it for one token. | a second token needing to be shared across the two palettes — one is a comment, two is a file. | 2026-09-18 |
| W7 | **`Into([])` resolution — settled 2026-09-14 on main at `21cbea9`: it appends.** | Measured as S0 evidence E3 of the root-hidden record: `Into([])` is paste-slot **index 0** yet `slot_target` resolves it to `Target { parent: [], index: children.len() }` — the document's *end* — while `After([])` resolves to index 0, the top. The branch's "prepend" observation does not reproduce and is treated as a branch-mode artifact. This contradiction between screen order and resolution is P4, and D5 of `docs/spec/2026-09-11-root-hidden-alignment-design.md` re-orders it away. | D5 landing (it removes the contradiction), or a user report of a paste landing at the wrong end. | 2026-09-18 |
| W8 | **Structured row-diff transport (the old G2 idea).** | The full-snapshot transport is the shipped baseline; if re-render latency ever becomes measurable on large files, the additive upgrade is a `delta` field on `SessionSnapshot` (or a sibling `dispatchDelta`) plus `Path`-keyed row patching, with `snapshot()` kept as the resync fallback. Nothing is built, and the `Path`-keyed `ViewRow` already is the identity such a diff would key on. Moved here from `WEBUI.md` on 2026-09-15 — `docs/reference/` carries current behavior, not roadmap. | re-render latency becoming *measurable* on a real document, per the perf domain's rule that the axis is chosen from a measurement. | 2026-09-18 |
| W9 | **Root `CHANGELOG.md` is growing at the pre-split rate again** | The 2026-09-09 split (F12) cut it to 119 KB by archiving v0.x verbatim under `docs/reference/changelog/`; nine days later it is **201 KB**, all of it `[Unreleased]` + v1.x. Nothing can be archived yet and nothing should be: `release.yml`'s `verify-versions` greps the **root** file for `## [vX.Y.Z]`, so archiving the series the next tag belongs to hard-fails a tagged build after the tag is pushed. | the first release of a **v2.x** series — then v1.x moves verbatim to `docs/reference/changelog/v1.x.md` with an index row, per `changelog/README.md`'s own rule. | 2026-09-18 |

---

## Done

The 10 most recent rows; older ones are in [BACKLOG-done.md](BACKLOG-done.md).

| ID | Closed | Finding | Closed by |
|---|---|---|---|
| D120 | 2026-12-24 | **The desktop app mishandles a UTF-8 BOM** (was `B35`) — the website did as well; checked on the built macOS app, opened from the command line, changed and saved · [audit](../audit/2026-12-23-code-audit.md) | `d297a90` |
| D121 | 2026-12-24 | **In YAML, a deeply indented comment can become text** (was `B89`) — it goes back to the column of the rows; also for a new or replaced row above it | `f6704fe` |
| D122 | 2026-12-24 | **A row commented out right below a comment cannot be uncommented by itself** (was `B84`) — the last lines that read as rows come back. A note that itself reads as a row comes along; undo works | `81e9640` |
| D123 | 2026-12-24 | **Moving or pasting a very large TOML table is slow** (was `B82`) — 0.1 s instead of 1.1 s for 3,200 sections; about 54,000 random edits give the same result as before | `40c3228` |
| D124 | 2026-12-24 | **The TUI event loop is one 584-line function** (was `B33`) — keys are handled in `tui/input.rs`, tested per mode; 2,400 random keys gave the same screens in the old and the new program · [audit](../audit/2026-12-23-code-audit.md) | `e28be25` |
| D125 | 2026-12-24 | **Pasting TOML text with keys and then a `[table]` into another table hangs or crashes** — found while checking `B82`; refused with a reason | `e917cf3` |
| D126 | 2026-12-25 | **`scripts/sync-releases-md.sh` leaves the bot's name in a local clone** (was `B93`) — the name is set for the script's own commit and rebase only; reproduced and re-checked by running the script in a throwaway clone whose remote had moved on. Not yet run in a real release | `9ecc844` |
| D127 | 2026-12-25 | **Rewriting a TOML table or array in another form removes the blank lines around it** (was `B90`) — they stay, also after a block edit of a dotted table; every switch tried in the old and the new program | `0931ee0` |
| D128 | 2026-12-25 | **The end-of-line comment of a `{…}` or `[…]` element in a TOML array goes to another row or is lost** (was `B91`) — it stays with its element; 150 seeds of the random-edit test pass, 99 failed before (31 of them because the test was too strict) | `e2a7c1f` |
| D129 | 2026-12-25 | **A TOML array element such as `[1]` moved to the top level becomes a section header** (was `B94`) — it stays a value, cut or copied; tried in the old and the new program | `9af10bc` |
