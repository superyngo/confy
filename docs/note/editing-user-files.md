# Editing and saving user files

What an app that edits a user's own files has to guarantee, whatever the format or interface.
Learned from the data-loss faults found in confy's December 2026 audit.

### 1. An editor of user files is tested with random edits on random documents

Tests that load and save unchanged fixtures passed while single edits destroyed data (audit C2, C3,
H1, M15). Tests that apply a random edit to a generated document, and assert that everything outside
the edited row stays as it was, then exposed further faults in moves and row edits (`4c0061f`,
`d8d64c6`). Values are also compared with parsers the project did not write. A shape the generator
never makes stays hidden: later faults came to light only once it was widened.

- Sent (2026-12-25) → wens-dev-principles: new `debug` principle, random edits with a locality check beside round-trip tests

### 2. An action on several items is one edit

Find every target in the unchanged document, apply all changes at once, record one undo step, keep
document order. confy looped over single deletions. Each one shifted the positions of the rest, so
the wrong array elements went in 3 of 12 runs, and a failure halfway left changes that undo did not
know about. As one edit, a failure changes nothing, and deleting 200 of 8,000 JSON rows takes 0.03 s
instead of 210 s (`bdaceec`; the same for moves in `4c0061f`).

- Sent (2026-12-25) → wens-dev-principles: new principle; `ui.reorder-index` covers only the index shift

### 3. A condition that edits rely on is checked when the file opens

confy checked for repeated keys only after an edit. A file that already had one opened as valid, and
deleting the second key removed the first. TOML and YAML files like that are now refused on open,
with the place named (`cdc4f6d`, `e508691`). Where such a file is allowed, as in JSON, each row needs
an address of its own, and an edit is refused only if it adds a violation. Before, the repeat that
was already there made every edit elsewhere fail (`a0e60a3`).

- Sent (2026-12-25) → wens-dev-principles: new principle, near `debug.no-silent-partial`

### 4. Saving a file has a contract

Each part was a separate data-loss fault:

- Only the text actually written counts as saved. Edits made during the write stay unsaved, and
  saves run one after another (`350f726`).
- Before overwriting, compare the file's content, not its modification time, with what was last read
  or written, and ask if it differs (`848df75`).
- Writing through a temporary file and a rename resolves a symlink first, or the link is replaced by
  a regular file (`7252dc5`).
- Every route that drops the document asks one shared question: open, open recent, new, close, quit
  (`8b518ef`).

Not tested: closing the window on Windows. Quitting from the macOS Dock or logging out still does not
ask.

- Sent (2026-12-25) → wens-dev-principles: new `ui` principle; `typed-text.md` covers fields, not files

### 5. A late answer applies only to the document that asked for it

A schema that arrived after another file was opened turned schemas off for that file, and one that
arrived while a pop-up was open wiped the text typed in it (`687e281`). A save that finished late
marked a document opened meanwhile as saved (`350f726`). Tie each request to the document or session
that made it, drop the answer when that is gone, and never refill a form that is open.

- Sent (2026-12-25) → wens-dev-principles: new principle on answers that outlive their document

## Cases

- [Code audit, 2026-12-23](../audit/2026-12-23-code-audit.md): C2, C3, H1, H6, H7, H12, M5, M9, M15
- [Backlog, done rows](../plan/BACKLOG-done.md), former IDs: `B4`, `B45` (2); `B77`, `B80`, `B81` (3); `B12`, `B13`,
  `B18`, `B28` (4); `B29`, `B30` (5)
