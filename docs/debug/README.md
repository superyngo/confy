# Debug notes

Handoff notes from investigations, with repro material.

Every file here is a historical record: frozen once it lands, dated by when it was
written, never rewritten. Current behavior lives in
[`../reference/`](../reference/README.md).

A `Shipped (date)` / `Resolved (date)` marks **when the record was frozen**; the release that
carried the change is in `CHANGELOG.md`.

## In progress

_(none)_

## Landed

| Date | Document | Status |
|---|---|---|
| 2026-08-21 | [Debug Handoff: VS Code Native-Editor Features Not Working](2026-08-21-vscode-native-editor-features-not-working.md) | Resolved (2026-08-28) |
| 2026-08-28 | [YAML quoted-key rename/edit — status memo](2026-08-28-yaml-quoted-key-edit-memo.md) | Resolved (2026-08-28) |
| 2026-09-01 | [Pointer-drop `PasteSlot` alignment — probe](2026-09-01-pointer-drop-pasteslot-probe.md) | Resolved (2026-09-01) |
| 2026-09-11 | [Root-row alignment: retrospective and handoff](2026-09-11-root-row-alignment-retrospective.md) | Resolved (2026-09-14) |
| 2026-09-16 | [VS Code pane-edit (Raw write mode) parity — investigation findings](2026-09-16-vscode-pane-edit-parity.md) | Resolved (2026-09-18) — P1–P4 shipped in `3573085`; P5 (VS Code menu NLS) shipped in `c38495b` |
| 2026-09-17 | [Raw write mode: undo/redo routing](2026-09-17-raw-write-undo.md) | Resolved (2026-09-17) |
| 2026-09-17 | [MSIX: making the bundled CLI node headless](2026-09-17-msix-headless-cli-handoff.md) | Resolved (2026-09-18) |

See also [`../adr/`](../adr/README.md) for the decisions this material produced.
