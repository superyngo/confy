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

Two rows open, both about publishing, opened after v1.4.1. All 40 findings (`B3`–`B42`) of the [2026-12-23 code audit](../audit/2026-12-23-code-audit.md) are closed; its evidence labels say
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
| B99 | 2026-12-25 | 2026-12-28 | P2 | Publishing the VS Code extension stops on **2027-01-27**: `VSCE_PAT` is a global Azure DevOps token, a kind Microsoft retires on that day | `.github/workflows/publish-vscode.yml`; [VS Code docs](https://code.visualstudio.com/api/working-with-extensions/publishing-extension); steps in `publishing-platform-stores` 1.3.0, VS Marketplace reference, §Moving from tokens. **State 2026-12-28:** the owner created the Marketplace policy and the workflow uses `--oidc` (`84fac00`; its dry run passes but does not test the sign-in). Open VSX lets only the owner of a verified namespace register a trusted publisher; `wenanlin` is not verified, so the owner first files the [namespace claim](https://github.com/EclipseFdn/open-vsx.org/issues/new?template=claim-namespace-ownership.yml&namespace=wenanlin). Until then `OVSX_PAT` stays in use; the 2027-01-27 date is not about it | S | The owner registers trusted publishers at the Marketplace and Open VSX; one release is published with `vsce publish --oidc` and `ovsx publish --trusted-publishing`; then both tokens are deleted and `docs/reference/VSCODE.md` is updated |
| B102 | 2026-12-28 | 2026-12-28 | P2 | The privacy policy link of the live Microsoft Store listing is dead: it is `https://github.com/superyngo/confy/blob/main/PRIVACY.md`, which gives 404 since the file moved on 2026-11-20 (`4660b05`) | The Store's public catalog, `displaycatalog.mp.microsoft.com/v7.0/products/9PLCJGQ3C654` (markets US and TW), field `PrivacyPolicyUri`; `curl` gives 404 for it and 200 for <https://confy.turkeyang.net/privacy>. `docs/reference/RELEASES.md` says every listing already has the right address. **State 2026-12-28:** the owner changed it in Partner Center; the submission is in certification. Do not start `publish-msstore` before it is through | XS (owner, Partner Center) | The catalog shows <https://confy.turkeyang.net/privacy>, per [`MSIX_STORE.md`](../reference/MSIX_STORE.md) step 6 |

---

## Pending verification

Landed and reviewed, but the proof needs something this workstation does not have. A row
leaves here when the named job or machine has actually exercised it — not when someone is
confident it will.

| Item | Closed by | Verifies when | Fallback |
|---|---|---|---|
| The Store upload with `msstore` v0.4.5 (`B101`). The version check and the sign-in were run on 2026-12-28 with the v1.4.1 package: `v1.4.1` passes with price `Free`, `v1.4.0` stops before the sign-in. Still missing: one real upload | `553e079` | The next release's `publish-msstore` run succeeds | Set `version: v0.3.9` again |
| The publish job of `release.yml` with its new action versions, its own write permission and the Linux note (`B100`). A dry run does not run this job | `2c89a9c` | The next release tag: the release page has all files and the Linux note, no macOS note, and `RELEASES.md` is updated | Fix forward on `main`; the built files stay on the run page |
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
| W10 | **The macOS desktop `.dmg` is not built in releases** | Owner's decision, 2026-12-28. That day GitHub had no free macOS arm64 machine for the job for 15 minutes and cancelled it, and the publish job waits for every build, so a tag would have published nothing. Only the matrix entry in `release.yml` is commented out; the build steps stay. The two macOS TUI builds stay on and have the same risk. | the owner wants the `.dmg` back: uncomment the entry, then restore the macOS lines of `README.md` and `docs/reference/RELEASES.md`. | 2026-12-28 |

---

## Done

The 10 most recent rows; older ones are in [BACKLOG-done.md](BACKLOG-done.md).

| ID | Closed | Finding | Closed by |
|---|---|---|---|
| D128 | 2026-12-25 | **The end-of-line comment of a `{…}` or `[…]` element in a TOML array goes to another row or is lost** (was `B91`) — it stays with its element; 150 seeds of the random-edit test pass, 99 failed before (31 of them because the test was too strict) | `e2a7c1f` |
| D129 | 2026-12-25 | **A TOML array element such as `[1]` moved to the top level becomes a section header** (was `B94`) — it stays a value, cut or copied; tried in the old and the new program | `9af10bc` |
| D130 | 2026-12-25 | **In a file with Windows line ends, most edits write new lines with `\n`** (was `B96`) — they stay `\r\n` in all three formats, except inside a TOML multi-line string; every kind of edit gives the same text as in a Unix copy, tried in the old and the new program as well | `5f0abde` |
| D131 | 2026-12-25 | **Inserting `[1]` as an element of a TOML array is refused** (was `B95`) — closed without a change: only a direct call to the core can do it, and typing `[1]` in the app works | `f017cb3` |
| D132 | 2026-12-25 | **In JSON, adding, moving or commenting out a row lays the whole object or list out again** (was `B97`) — all five edits change the text in place, and deleting the last row keeps the blank lines above it; random files check it, tried in the old and the new program as well | `5e6a719` |
| D133 | 2026-12-25 | **In JSON with the commas at the start of the lines, the first row cannot be deleted or moved** (was `B98`) — both work, and the next row takes its place; the random test no longer skips it, tried in the old and the new program as well | `1d0b5df` |
| D134 | 2026-12-25 | **The website's CSP blocks the visitor statistics that Cloudflare adds to the page** (was `B92`) — turned off by a rule for this host only, because the switch itself covers every site of the zone; the live page no longer holds the script | `e40a90d` |
| D135 | 2026-12-28 | **The MSIX package with one `<Application>` and the alias on its extension had not passed the Store's own validation** (was under Pending verification) — it has: the Store's public catalog lists `WENAN.ConfyTOMLJSONYAMLEditor_1.4.1.0_x64`, so v1.4.1 is certified and live. The other pending Store row, the privacy policy address, turned out wrong and is now `B102` | `5b4bf5f` |
| D136 | 2026-12-28 | **The Linux `gnu` files need glibc 2.39, and the release workflow has wide permissions and loose pins** (was `B100`) — both files need 2.34 at most now and start on Debian 12 and Ubuntu 22.04, on both processors; the old aarch64 file did not. The publish job itself is under Pending verification | `2c89a9c` |
| D137 | 2026-12-28 | **The Microsoft Store upload never compares the package with the tag** (was `B101`) — it stops on a difference, and a dry run submits nothing; the real upload is under Pending verification | `553e079` |
