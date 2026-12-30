# CONTEXT

Entry point for all of confy's documentation. Root-level files (`README.md`, `CHANGELOG.md`,
`AGENTS.md`, `CLAUDE.md`, `LICENSE`) stay here; every other document lives under `docs/`.

Guide: repo-guides 5.13.0
Profile: dev
VCS: git

| Folder | Holds | Canonical? | Lifecycle |
|---|---|---|---|
| [`docs/reference/`](docs/reference/README.md) | Current behavior: glossary, per-subsystem contracts, per-host contracts | Yes — the only source of truth | Kept in sync with the code |
| [`docs/adr/`](docs/adr/README.md) | Decisions that were expensive to reach and would be expensive to reverse | No — historical | Never edited; superseded by a new ADR |
| [`docs/spec/`](docs/spec/README.md) | Design records written before implementation | No — historical | Frozen once approved; only `Status:` changes |
| [`docs/plan/`](docs/plan/README.md) | Task-by-task implementation plans derived from a spec | No — historical | Frozen once shipped; only `Status:` changes |
| [`docs/debug/`](docs/debug/README.md) | Handoff notes from investigations, with repro scripts | No — historical | Frozen once resolved; only `Status:` changes |
| [`docs/audit/`](docs/audit/README.md) | Point-in-time sweeps for bugs, dead code, inconsistency | No — historical | Frozen once findings are addressed; only `Status:` changes |
| [`docs/note/`](docs/note/README.md) | Topic knowledge true beyond this repo | Yes, for what it states | Living; corrected in place |
| [`docs/plan/BACKLOG.md`](docs/plan/BACKLOG.md) | The one living record of open, pending-verification, awaiting-external, watched, and done work | Yes — for open work | Living; rows move to Done, never deleted |
| `docs/tmp/` | Scratch, no naming or index rules; agent scratch in `docs/tmp/<agent>-scratch/` (gitignored), archives in `docs/tmp/archive/` (tracked) | No | Swept at each release: promoted, archived to `docs/tmp/archive/YYYY-MM.tar.gz`, or trashed |

Every document in `spec/`, `plan/`, `debug/`, and `audit/` carries a greppable status line as its
second line — `Status: Draft | Approved | In progress | Shipped (YYYY-MM-DD) | Resolved (YYYY-MM-DD) | Superseded by <path> | Abandoned`.
List live work across all four folders:

```sh
rg -n '^Status: (Draft|Approved|In progress)' docs/{spec,plan,debug,audit}/*.md
```

**The filename tells you which kind of file it is:** dated (`YYYY-MM-DD-kebab.md`) means a frozen
snapshot of a judgement formed that day; undated means the content is always current — this file,
`CHANGELOG.md`, everything in `docs/reference/` and `docs/note/`, and the one living backlog below
([ADR 0016](docs/adr/0016-living-records-are-named-by-role.md)). `docs/adr/NNNN-*.md` is frozen
but numbered, because ADRs are cited by number.

**Known-but-unfixed work has one home:**
[`docs/plan/BACKLOG.md`](docs/plan/BACKLOG.md). It is the
only living record in `docs/plan/` — every verified open defect and improvement is a row there,
with its evidence, the date it was last verified against the tree, priority, effort and an
acceptance criterion, and rows move to *Done* with the commit that closes them. A finding
recorded in a frozen audit or a reference footnote **also** gets a row; otherwise it survives
only where nobody looks. The same file holds four more classes that would otherwise have no
home: work that landed but whose **proof needs a platform or CI job this workstation lacks**,
items **blocked on a person or third party**, **watched** conditions each with the trigger
that would reopen them, and every **deliberately deferred dependency decision**
([`development.md`](docs/reference/development.md) §Known Risks and `ARCHITECTURE.md`
§Dependency surface link there rather than restate it).

## Skills

### Development skills

| Skill | Checked against | Date | Covers here |
|---|---|---|---|
| `wens-dev-principles` | unknown | — | `ui` rules: interface behavior (§Conventions) |

## Reading order

1. [`docs/reference/glossary.md`](docs/reference/glossary.md) — the vocabulary every other file
   and every identifier uses. Read first; the terms are not interchangeable with their synonyms.
2. [`docs/reference/README.md`](docs/reference/README.md) — the subsystem and host map.
3. [`docs/reference/ARCHITECTURE.md`](docs/reference/ARCHITECTURE.md) — the workspace shape and
   module map: which crate and file owns what.
4. [`docs/adr/README.md`](docs/adr/README.md) — why the shape is what it is.
5. `AGENTS.md` — the conduct index and the repo rules; build/test commands and the release
   process are in [`docs/reference/development.md`](docs/reference/development.md).
6. `CHANGELOG.md`: the three most recent `### YYYY-MM-DD` days — what changed recently (earlier
   series are archived under [`docs/reference/changelog/`](docs/reference/changelog/README.md)).
7. [`docs/plan/BACKLOG.md`](docs/plan/BACKLOG.md) — open work, pending verification, and
   watched conditions.

## Conventions

The repository's documentation layout, glossary entry format, status-line value set, and
freeze-on-landing lifecycle follow `repo-guides` (`docs.folder-set`, `docs.glossary`,
`docs.status-line`, `docs.freeze`). UI behavior follows the `wens-dev-principles` **ui** domain
(`dev.engineering`). Deviating from a `MUST` rule in either requires an ADR that cites the rule
ID (`docs.deviation-adr`).

Working records used to live under `docs/superpowers/{specs,plans,audits,debug}/`; they moved to
`docs/{spec,plan,audit,debug}/` on 2026-09-09. `CHANGELOG.md` entries written before that date
cite the old paths.
