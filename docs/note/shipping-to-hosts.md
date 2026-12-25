# Shipping to hosts

Traps of the platforms an app ships to, and of the pipeline that ships it.

### 1. Tauri leaves dot-paths out of the fs scope, and its predefined Quit skips the close event

On macOS and Linux, the fs plugin's `**` scope does not match a path part with a leading dot unless
`plugins.fs.requireLiteralLeadingDot` is `false` in `tauri.conf.json`. Files under `~/.config` opened
from the command line or Open Recent could not be saved. The setting needs the `serde_json`
dependency (`3a64718`; checked in a packaged macOS app, not run on Linux).

The predefined Quit item ends the process without a close event, so unsaved edits are lost. A custom
item that closes the window reaches the handler. The window then needs `core:window:allow-close` and
`core:window:allow-destroy` (`8b518ef`). Quitting from the macOS Dock still ends the process without
asking.

- Sent (2026-12-25) → rust-crossplatform-app: Tauri section of the platform practices

### 2. A service worker stores a redirected page as a plain copy

Browsers refuse a redirected response for a page load. The host redirects `/touch.html` to `/touch`,
so the stored page failed offline. Store `new Response(body, …)` instead, and let the clean URL fall
back to the stored file. The start-up scripts were missing from the stored files too: a test now
fails when a page loads a file that is not stored (`09f5840`). Checked offline with `wrangler dev`,
which redirects like the host, and on the live site after v1.4.0.

- Sent (2026-12-25) → rust-crossplatform-app: web section of the platform practices

### 3. An edit from a VS Code webview carries the text it started from

A custom editor's webview can send an edit based on text that is already out of date, because changes
reach it after a delay. Applied as a whole, that edit undid what was typed beside it. The host now
merges it into the newer document, and a change in the same place keeps the file and offers the other
version (`c38495b`). The merge is textual, so two separate edits can still add the same key.

- Sent (2026-12-25) → rust-crossplatform-app: VS Code section of the platform practices

### 4. The publish job needs a test job

Three CI workflows had been switched off by hand, and 151 commits had touched the crates since the
last Rust CI run. No release path ran the tests, so nothing would have stopped a broken release. The release
workflow now runs the same checks as CI, through a shared action, and publishing needs them
(`fe6fc8e`). An audit of a pipeline also lists disabled workflows: `gh workflow list --all`.

- Sent (2026-12-25) → create-release-workflow: correction, test runs are listed as an optional extra; add disabled CI to the audit

## Cases

- [Code audit, 2026-12-23](../audit/2026-12-23-code-audit.md): H12, H13
- [Backlog, done rows](../plan/BACKLOG-done.md), former IDs: `B18`, `B25` (1); `B31` (2); `B27` (3); `B19` (4)
- [Tauri](../reference/TAURI.md) and [VS Code](../reference/VSCODE.md) contracts: current behavior
