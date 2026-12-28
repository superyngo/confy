# Distribution channels

Where each build of confy ships, how it gets there, and current status. Mechanics for
each channel live in the referenced doc — this is just the map. The "Current version"
column is patched by CI (`scripts/sync-releases-md.sh`) as each channel goes live.

| Platform / channel | Method | Trigger | Current version | Status |
|---|---|---|---|---|
| TUI binaries (Linux/macOS/Windows, `confy`) | GitHub Releases | `.github/workflows/release.yml`, tag `v[0-9]*.[0-9]*.[0-9]*` (digit-anchored to avoid matching `vscode-v*.*.*`) | v1.4.1 | Live |
| Desktop app (Windows portable `.exe`) | GitHub Releases | same workflow, tag `v[0-9]*.[0-9]*.[0-9]*` | v1.4.1 | Live — unsigned/un-notarized (see README § Desktop app) |
| Windows Microsoft Store (`.msix`) | Partner Center Submission API (`msstore` CLI) | `.github/workflows/publish-msstore.yml`, dispatched by `publish-gate.yml` after `release.yml` succeeds on tag `v[0-9]*.[0-9]*.[0-9]*`, gated behind its own `publish-gate-msstore` environment approval (checkable independently of other stores in the same review) | v1.4.1 | Live |
| Android (Tauri mobile) | Sideload debug APK | manual `cargo tauri android build --debug --apk`, no CI | — | Dev/sideload only, not distributed |
| Android Google Play (`.aab`) | Google Play Console | manual upload during development; CI publish (`publish-play.yml` + `publish-gate-play`) planned once account exists | — | In development — release signing (`keystore.properties`) + tag-derived `versionCode` verified end-to-end (debug + release APK build/sign/install/launch on real hardware, 2026-08-06); Save As + "Open with"/share chooser visibility fixed and verified on real hardware (M2, 2026-08-06); no Play Console account yet, no testers, `publish-play.yml` CI not built — tracked as the *Awaiting external* row in [`../plan/BACKLOG.md`](../plan/BACKLOG.md) |
| Web UI | Cloudflare Workers Builds (Git integration) | push to `main` | rolling (no version tag) | Live at <https://confy.turkeyang.net/> |
| VS Code extension | VS Marketplace + Open VSX | `.github/workflows/publish-vscode.yml`, dispatched by `publish-gate.yml` after `release.yml` succeeds on tag `v[0-9]*.[0-9]*.[0-9]*`, gated behind its own `publish-gate-vscode` environment approval (versioned in lockstep with the app) | v1.4.1 | Live |

Not targeted yet: Linux/iOS desktop-app builds (Tauri), F-Droid for Android. The macOS `.dmg` is
off since 2026-12-28, last shipped in v1.4.1 ([`BACKLOG.md`](../plan/BACKLOG.md) `W10`).
The release workflow tag glob `v[0-9]*.[0-9]*.[0-9]*` is digit-anchored deliberately: a plain
`v*.*.*` also matches `vscode-v*.*.*` and double-fired the workflow on VS Code extension tags.

All store listings' privacy policy field points to <https://confy.turkeyang.net/privacy>
(`web/privacy.html`, mirrors [`PRIVACY.md`](PRIVACY.md)) — set manually per store dashboard, not
CI-automated.

## Details

- TUI + desktop + MSIX: [`../../README.md`](../../README.md) § Desktop app, [TAURI.md](TAURI.md), [MSIX_STORE.md](MSIX_STORE.md)
- Android: [TAURI.md](TAURI.md) § Mobile (Tauri Android)
- Web UI: [WEBUI.md](WEBUI.md) § Deployment
- VS Code extension: [VSCODE.md](VSCODE.md) § Publishing, [`../../editors/vscode/README.md`](../../editors/vscode/README.md) § Publishing a new version
