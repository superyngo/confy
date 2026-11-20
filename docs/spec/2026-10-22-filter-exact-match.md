# Match mode — an exact-match toggle for the text filter (`/`)
Status: Shipped (2026-10-22)

Design evaluation, the user's decisions, and the implementation plan for Match mode, written
2026-10-22 and shipped the same day in v1.3.4 (`ab5bfc0`). Promoted verbatim (sections 1–6) on
2026-11-20 from the gitignored scratch file `docs/tmp/claude-scratch/2026-10-22-filter-exact-match-eval.md`,
which was the only copy. `file:line` references are as of 2026-10-22. Current behavior lives in
[`../reference/TUI.md`](../reference/TUI.md) §Filter and [`../reference/WEBUI.md`](../reference/WEBUI.md).

## 1. Current state (verified)
- The single matcher is `crates/confy-core/src/session/search.rs`: `nucleo-matcher 0.3.1`,
  `Pattern::new(needle, CaseMatching::Smart, Normalization::Smart, AtomKind::Fuzzy)`.
  `Pattern::new` splits on spaces into order-free terms.
- Consumers: `fuzzy_match` -> `Session::recompute_filter` (session.rs:1134, filtering);
  `fuzzy_indices` -> TUI `ui::highlight_spans` + wasm export `fuzzy_indices`
  (confy-ffi/src/lib.rs:235) -> `web/highlight.ts` (desktop + touch + VS Code webview).
- TUI.md §Matcher semantics says `^ $ ! '` are literal (`Pattern::parse` is unused).
- nucleo already ships `AtomKind::{Substring, Prefix, Postfix, Exact}`, so no new dependency.
  `Substring` = contiguous, gap-free match; `Exact` = whole-haystack equality (wrong fit,
  because the haystack is `path value comment`).

## 2. Options
- A. Mode toggle (recommended): a `Session` flag selects `Fuzzy` or `Substring`. Filtering and
  highlighting both read the same flag, so the two cannot drift.
- B. Query syntax via `Pattern::parse` (fzf: `'foo`, `^foo`, `foo$`, `!foo`). Needs no UI, but
  it is hard to discover and it breaks the documented "these characters are literal" rule.
- C. Both: A plus B.

## 3. Impact (option A)
- core: `search.rs` gains a mode parameter; add a `Session` field, an `Intent`
  (`SetFilterMatch` / `ToggleFilterMatch`), and a `SessionSnapshot` field (the web highlight
  needs it). Tests.
- ffi: `fuzzy_indices(h, n)` takes a mode argument (wire change). Update `functional_smoke.mjs`
  and run a wasm-pack rebuild.
- TUI: a toggle key in `Mode::Filter` (Tab is free; mod.rs:203-216), a marker on the `/`
  prompt and on `[filter: …]`, a Help row, and en/zh-TW i18n.
- web: a toggle button in the desktop search box and the touch search bar, highlight.ts
  passes the mode, i18n, specs.
- docs: TUI.md §Filter/§Matcher semantics, WEBUI.md (export signature), KEYMAP.md,
  glossary (new term), CHANGELOG.
- Performance: no concern; `Substring` is cheaper than fuzzy.

## 4. Open decisions
1. Trigger: A / B / C.
2. Exact semantics: contiguous substring (recommended) vs whole word vs whole key/value.
3. Case and Unicode folding in exact mode: keep Smart (recommended) or force strict.
4. Persistence: session-only (recommended) vs persisted (TUI config.toml / web localStorage).
5. TUI key: Tab inside the `/` input (recommended) vs a Ctrl/Alt combination.

## 5. Decisions (user, 2026-10-22)
A mode toggle · contiguous substring · keep Smart case/normalization · session-only (no
persistence) · TUI toggle = Tab inside the `/` input. Implementation plan: §6, awaiting approval.

## 6. Implementation plan
1. core `search.rs`: `pub enum MatchMode { Fuzzy, Exact }` (Exact -> `AtomKind::Substring`);
   `fuzzy_match`/`fuzzy_indices` take `mode`. Tests: `srvport` matches fuzzy, not exact;
   `server.po` exact indices are contiguous; multiple terms still order-free; Smart case kept.
2. core Session: field `filter_match: MatchMode` (default Fuzzy, not persisted);
   `Intent::ToggleFilterMatch` -> flip + `recompute_filter`; `SessionSnapshot.filter_exact: bool`.
   Headless test: same query, toggle, filtered row set changes.
3. ffi: `fuzzy_indices(haystack, needle, exact: bool)`; update functional_smoke.mjs; wasm-pack.
4. TUI: Tab in `Mode::Filter` -> `ToggleFilterMatch`; `/` prompt and `[filter: …]` show the exact
   marker; highlight passes the mode; Help row + en/zh-TW i18n.
5. web desktop + touch: toggle button in the search box -> `ToggleFilterMatch`, `aria-pressed`
   from `snap.filter_exact`; highlight.ts matcher takes `exact`; i18n; spec.
6. docs: TUI.md, WEBUI.md, KEYMAP.md, glossary (Match mode), CHANGELOG. One commit.
Verify: cargo test/clippy/fmt, npm typecheck/test/build, functional_smoke, real TUI binary, browser.
