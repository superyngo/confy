# confy

A cross-platform Terminal User Interface (TUI) for editing structured configuration files.

Modeled on [wenv](https://github.com/superyngo/wenv)'s navigation/selection/editing UX, but
targeting **markup config formats** (TOML, JSON/JSONC, and a lossless YAML subset) and **single-file editing**.

## Installation

```
wenget add confy
```

Installs the latest `confy` release for your platform via
[wenget](https://github.com/superyngo/wenget), a cross-platform (Windows/macOS/Linux)
package manager that pulls straight from GitHub Releases. Or download a binary directly
from [Releases](https://github.com/superyngo/confy/releases) — see also § Desktop app
and § VS Code extension below for the GUI/editor builds.

## Usage

```
confy <file.toml>
confy <file> --format <toml|json|jsonc|yaml>
confy <https://example.com/config.toml>
```

Opens the file in an interactive TUI tree editor. On save (`w` or `Ctrl+s`) the file is
written back with comments, key order, and formatting fully preserved (byte-identical round-trip
for unmodified subtrees).

Given a URL instead of a local path, confy fetches it, prompts for a local save path (pre-filled
from the URL's filename), writes it there, then opens normally — nothing is written until you
confirm.

### Convert between formats

```
confy convert <in> <out> [--from <fmt>] [--to <fmt>] [--yes]
```

Converts a config file to another format (`toml` / `json` / `jsonc` / `yaml`), defaulting the
formats from the file extensions. Comments carry across (a `$schema`/schema-hint comment or
data key is instead re-authored in the target format's own convention); notation/style differences are
**normalized to the target's default style with an up-front lossy-warning list** (on a TTY you
confirm y/n, otherwise pass `--yes`). An **existing destination file is never overwritten
silently** — same y/n confirmation, or `--yes`. A conversion **aborts and writes nothing** when the source
holds something the target can't represent (`null` → TOML, a list root → TOML, an empty list or bare
value root → YAML, or a YAML opaque node → any target). Values stay exact, down to every digit of a
number; the few that cannot (a date or `inf` in JSON, an integer beyond 64 bits in TOML) become strings
and are on the warning list. A comment with no place in the target goes on a line above.
**The source file is never modified.** The same flow is available inside the TUI via `C`, from
any row.

## Language

The TUI, web UI, and desktop app all support English and Traditional Chinese (zh-TW), switchable
at runtime. In the TUI, press `l` to open the language picker; the choice persists to
`~/.config/confy/config.toml` (`lang = "zh-TW"`, `%APPDATA%\confy\config.toml` on Windows) and can
be overridden per-run with `confy --lang zh-TW <file>` (session-only, doesn't touch the config
file). In the web/desktop UI, use the language selector next to the theme toggle (or the ⋯ menu
on touch); the choice persists in the browser's `localStorage`.

## Web UI

confy also ships a pointer-first **web UI** that drives the same headless core
(`confy-core`) through a WebAssembly build — full tree editing, kind/format
switching, conversion, fuzzy search with highlighted matches, and lossless save,
in the browser. There's a dedicated touch layout for coarse-pointer devices.

**Live demo: <https://confy.turkeyang.net/>**

Build/run locally: `cd web && npm install && node build.mjs` then `node serve.mjs`
(see [WEBUI.md](docs/reference/WEBUI.md)). The hosted site is deployed from `web/` via Cloudflare
Workers Builds (`web/cf-build.sh` + `wrangler.toml`).

All documentation is indexed from [`CONTEXT.md`](CONTEXT.md): current behavior in
[`docs/reference/`](docs/reference/README.md) (glossary first), decisions in
[`docs/adr/`](docs/adr/README.md), and the frozen design records, plans, investigations and
audits in `docs/spec/`, `docs/plan/`, `docs/debug/`, `docs/audit/`.

## Desktop app

The same web UI ships as a native desktop app (Tauri shell, `crates/confy-tauri`) with
native open/save dialogs, in-place writes, and CLI-arg file open. Releases include:

- **macOS**: not built for now; the last one is `confy-desktop-macos-aarch64.dmg` of
  [v1.4.1](https://github.com/superyngo/confy/releases/tag/v1.4.1) (Apple Silicon only). The
  `confy` TUI binary is still built for Apple Silicon and Intel. The `.dmg` is
  unsigned/un-notarized — on first launch macOS blocks it; right-click → Open (or
  `xattr -cr /Applications/confy.app`).
- **Windows**: `confy-desktop-windows-x86_64.exe` — portable, no install (the UI is embedded
  in the binary; requires the WebView2 runtime, preinstalled on Win11 and near-universal on
  Win10). Unsigned, so SmartScreen shows an "unknown publisher" warning: More info → Run anyway.
  A `confy-desktop-windows-x86_64.msix` is also published for Microsoft Store submission
  (see `docs/reference/MSIX_STORE.md`); it is unsigned by design — the Store signs it.
  Also listed directly on the [Microsoft Store](https://apps.microsoft.com/detail/9PLCJGQ3C654).

## VS Code extension

The web UI also ships as a VS Code custom editor (`editors/vscode/`) — open a config file
and click **Open with confy** to get the tree view in-place, backed by VS Code's own
save/undo/revert.

The custom editor also resolves `$schema` references — local files (relative to the
open document) and remote `https://` URLs — via message round trips to the extension
host, since the webview has no filesystem access and its CSP blocks external fetches.

On VS Code's **native text editor** for TOML/YAML, the extension also contributes:

- Outline/breadcrumb symbols (DocumentSymbolProvider backed by `ConfySession.outline()`)
- JSON Schema diagnostics in Problems (warning-only, soft-constraint model)
- Schema-aware hover hints (enum/const/range guidance)

Breadcrumb stability note: the extension keeps core outline anchoring semantics,
but expands parent `DocumentSymbol.range` values to include descendant ranges in
the editor host so TOML nested/scattered tables (for example `[workspace.package]`)
retain a complete breadcrumb chain.

- Marketplace: search **confy**, or install
  [wenanlin.confy-vscode](https://marketplace.visualstudio.com/items?itemName=wenanlin.confy-vscode).
- VSCodium / Cursor / Windsurf etc.: [Open VSX listing](https://open-vsx.org/extension/wenanlin/confy-vscode).

See [VSCODE.md](docs/reference/VSCODE.md) and [editors/vscode/README.md](editors/vscode/README.md) for details.
Maintainer quick check: `cd editors/vscode && npm run integration-test`.

## Format support

| Format | Status | Notes |
|--------|--------|-------|
| TOML | Full | Lossless CST via taplo/rowan; all TOML 1.0 features |
| JSON / JSONC | Supported | Lossless hand-rolled rowan CST; `//` line comments become first-class nodes; `/* */` block comments are read-only nodes; trailing commas accepted on parse |
| YAML | Subset | Lossless hand-rolled rowan CST; single document (optional leading `---`); block + single-line flow maps/seqs; 5 scalar styles (plain/single/double/`\|`/`>`); `#` comments; YAML 1.2 core-schema typing (no datetime). Out-of-subset constructs (anchors, aliases, `<<` merge, tags, multi-line flow, `[key: value]` lists) become **read-only opaque nodes** (`[opaq ]`); multi-document files, content on the `---` line itself, and invalid YAML are rejected at load |

## Scope

- **Single-file editing** — one file per session; no multi-file workspace.
- **Multi-format** — TOML and JSON/JSONC fully supported; a lossless YAML subset (out-of-subset constructs degrade to read-only opaque nodes).
- **Round-trip preserving** — comments, key order, and whitespace are kept intact on save.

## Keybindings

| Key | Action |
|-----|--------|
| `j` / `↓` | Move cursor down |
| `k` / `↑` | Move cursor up |
| `PgUp` / `PgDn` | Page up / down |
| `Home` / `End` | First / last row |
| `Space` | Expand/collapse branch, or open leaf detail if it's a leaf |
| `Enter` / `i` | Toggle the detail/info popup for the cursor row (shows kind + child count; scroll with ↑/↓/PgUp/PgDn/Home/End) |
| `0` | Collapse all |
| `9` | Expand all |
| `1` / `2` | Expand / collapse one level at a time from the cursor branch |
| `s` | Toggle selection on the cursor row |
| `Shift+↑` / `Shift+↓` | Extend range selection |
| `←` / `→` | Toggle a bool, or step a number by ±1 (preserves base/precision) |
| `a` | Add node — opens a type picker (string/number/bool/date/table/array/comment, filtered to what's legal there); a scalar or comment opens the inline editor once picked, a container (table/array) is added inert with a placeholder key ready to rename |
| `e` | Edit value — a `true`/`false` picker for a bool, inline for any other plain scalar, `$EDITOR` for nested array/table |
| `E` | Edit any node in `$EDITOR` (force external) |
| `F2` | Rename the cursor row's key |
| `d` | Delete selected node(s) |
| `c` | Copy selected node(s) |
| `x` | Cut selected node(s) |
| `v` | Paste clipboard |
| `m` | Action menu — edit / add child / add sibling / copy / cut / toggle comment / detail / edit whole file / delete for the cursor row or selection |
| `r` | Remark (toggle comment-out) |
| `K` | Kind switch (scalar notation / container style) |
| `C` | Convert document to another format |
| `l` | Language picker (English / 繁體中文) |
| `z` | Undo |
| `y` | Redo |
| `/` | Filter (fuzzy search — matched characters are highlighted) |
| `f` | Type filter (facet checkbox popup) |
| `?` | Help |
| `~` | Diagnostics overlay (developer-facing event ring) |
| `Esc` | Cancel prompt / clear filter / close overlay |
| `w` / `Ctrl+s` | Save |
| `q` | Quit (confirms if there are unsaved changes) |

## License

MIT
