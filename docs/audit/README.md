# Audits

Point-in-time sweeps for bugs, dead code, and inconsistency.

Every file here is a historical record: frozen once it lands, dated by when it was
written, never rewritten. Current behavior lives in
[`../reference/`](../reference/README.md).

A `Shipped (date)` / `Resolved (date)` marks **when the record was frozen**; the release that
carried the change is in `CHANGELOG.md`.

## In progress

- [Code audit — silent data loss at the edit, convert and save edges](2026-12-23-code-audit.md)
  · `In progress` — findings tracked as `B3`–`B42` in [`../plan/BACKLOG.md`](../plan/BACKLOG.md)

## Landed

| Date | Document | Status |
|---|---|---|
| 2026-08-11 | [Code Audit Report — confy](2026-08-11-optimization-organization-integration-cleanliness-audit.md) | Resolved (2026-08-28) |
| 2026-08-16 | [Clipboard/paste bugs found while grilling ADR 0004](2026-08-16-clipboard-paste-bugs.md) | Resolved (2026-08-28) |
| 2026-08-19 | [Copy/cut/paste row-state integration audit — TUI / desktop / touch](2026-08-19-clipboard-row-state-integration-audit.md) | Resolved (2026-08-28) |
| 2026-08-29 | [confy architecture audit](2026-08-29-code-audit.md) | Resolved (2026-09-09) |
| 2026-09-09 | [Open-findings re-verification](2026-09-09-open-findings-reverification.md) | Resolved (2026-09-09) |
| 2026-09-09 | [Documentation audit — accuracy, cleanliness, organization](2026-09-09-documentation-audit.md) | Resolved (2026-09-09) |
| 2026-09-15 | [Documentation audit — drift since 2026-09-09, and CLAUDE.md's split](2026-09-15-documentation-audit.md) | Resolved (2026-09-15) |
| 2026-09-15 | [Block-edit implementation audit — the landed code against its design record](2026-09-15-block-edit-implementation-audit.md) | Resolved (2026-09-15) |
| 2026-09-15 | [Block-edit save-parse redesign — evaluation](2026-09-15-block-edit-design-evaluation.md) | Resolved (2026-09-15) |
| 2026-09-15 | [Block-edit save-parse redesign — settled decisions](2026-09-15-block-edit-design-decisions.md) | Resolved (2026-09-15) |
| 2026-09-15 | [Evaluation of the four remaining Open follow-ups](2026-09-15-open-follow-ups-evaluation.md) | Resolved (2026-09-15) |
| 2026-09-16 | [Scroll-position preservation across mode switches](2026-09-16-scroll-preservation-audit.md) | Resolved (2026-09-16) |
| 2026-09-18 | [Documentation audit — drift since 2026-09-15, and a raw catalog key on screen](2026-09-18-documentation-audit.md) | Resolved (2026-09-18) |

See also [`../adr/`](../adr/README.md) for the decisions this material produced.
