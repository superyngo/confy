// Hand-written TypeScript view of the confy-core serde contract (PORTING §8).
// These types mirror the Rust `Serialize`/`Deserialize` representations exactly;
// `serde-wasm-bindgen` is the wire format. The `serde_roundtrip` + `dispatch`
// native tests pin the Rust side; this file is the canonical JS side.
//
// Enum representation is serde's default externally-tagged form:
//   unit variant    -> "CursorDown"          (a bare string)
//   tuple variant   -> { "Nudge": 5 }
//   struct variant  -> { "ApplyReplace": { path, text } }

// ---- Path / segments ----
export type Seg = { Key: string } | { Index: number };
export type Path = Seg[];

// ---- Leaf model types (mirror model::node / model::document) ----
// Mirrors confy-core `model::node::ScalarType` (serde external-tag = variant name).
export type ScalarType =
  | "String"
  | "Integer"
  | "Float"
  | "Bool"
  | "Null"
  | "OffsetDatetime"
  | "LocalDatetime"
  | "LocalDate"
  | "LocalTime";

// ---- Notice (session::notice) ----
// Severity: #[serde(rename_all = "lowercase")] → "info", "success", "warn", "error"
// NoticeSource: #[serde(rename_all = "kebab-case")] → "core", "host-tui", "host-web"
export type Severity = "info" | "success" | "warn" | "error";
export type NoticeSource = "core" | "host-tui" | "host-web";
export interface Notice {
  severity: Severity;
  text: string;
  source: NoticeSource;
}

// ---- Diagnostics log (session::diag) ----
// DiagLevel has no serde rename attribute, so variants serialize in Rust PascalCase.
export type DiagLevel = "Debug" | "Info" | "Warn" | "Error";
export interface DiagEvent {
  seq: number;
  level: DiagLevel;
  kind: string;
  detail: string;
}

// The full Format enum (TOML+JSON+YAML). Unknown strings are tolerated.
export type Format = string;

export type DocFormat = "Toml" | "Json" | "Yaml";

// ---- View row (session::view::ViewRow) ----
export interface ViewRow {
  path: Path;
  // Human dotted/bracketed form of `path`, quoted-YAML key segments wrapped
  // in display `"…"` flanks (core `Session::human_path`). Optional so older
  // synthetic test fixtures without it still type-check.
  path_display?: string;
  depth: number;
  is_branch: boolean;
  key: string;
  // serde `Option`s arrive as `undefined` (serde-wasm-bindgen), never `null`.
  value: string | undefined;
  scalar_type: ScalarType | undefined;
  format: Format;
  // Node-kind label ("table"/"array"/"inline"/"array-of-tables"/"string"/…)
  // for the per-row kind badge.
  type_label: string;
  // Friendly short kind-badge label + notation-suffix note (design's
  // KIND_SHORT/NOTATION_SHORT/CONTAINER_NOTE), computed once in core so
  // every host renders the identical badge without re-deriving
  // type/format heuristics. `badge_note` is `""` when it would just
  // repeat `badge_label`.
  badge_label: string;
  badge_note: string;
  // Immediate child count (drives the branch item-count badge; 0 for scalars).
  child_count: number;
  trailing_comment: string | undefined;
  // Key-sign label ("bare"/"quoted"/"dotted"/"none") for the structured "Sign" field.
  key_sign?: string;
  // The key's authored spelling — quote characters and escapes intact — or
  // undefined for keyless rows (array elements, comments, root). `key` holds
  // the decoded form; this renders the tree-row label.
  key_literal?: string | null;
  read_only: boolean;
  violations: string[] | undefined;
  selected: boolean;
  is_cursor: boolean;
  has_descendant_violation: boolean;
  // Advisory (never blocking) message when this row is a standalone comment
  // or carries a trailing comment inside a `strict_json` document — a
  // document-format note, distinct from a schema `violations` entry.
  comment_advisory: string | undefined;
}

// ---- Breadcrumb children query (session::view::ChildView, ffi `children`) ----
export interface ChildView {
  key: string;
  path: Path;
  type_label: string;
  is_branch: boolean;
}

// ---- Outline query (session::view::OutlineNode, ffi `outline`) — used by
// the Raw breadcrumb jump (T8, R14/R15/R29): `text_range` is UTF-8 byte
// offsets over `serialize()`, spanning the whole member (key included, F5),
// not the value alone.
export interface OutlineNode {
  key: string;
  path: Path;
  type_label: string;
  value: string | undefined;
  text_range: [number, number];
  key_text_range: [number, number] | undefined;
  children: OutlineNode[];
}

// ---- Mode projection (session::view::ModeView) ----
export type PromptView =
  | "ConfirmQuit"
  | "SaveConflict"
  | "Collision"
  | "TypeChange"
  | "ArrayUpgrade";

export type EditField = "Value" | "Name";
export type ConvertStep = "Format" | "Path" | "Confirm";

export interface KindOptionView {
  label: string;
  target: string; // KindTarget enum tag (opaque to the UI; sent back verbatim)
}

// Mirrors confy-core `session::state::AddKind` (serde external-tag).
export type AddKindView =
  | { Scalar: ScalarType }
  | "Table"
  | "ArrayOfTables"
  | "InlineTable"
  | "Array"
  | "Comment";

export interface AddOptionView {
  kind: AddKindView;
  label: string;
}

// ---- Action menu (session::view::ActionId / ActionItemView) ----
export type ActionId =
  | "Edit"
  | "AddChild"
  | "AddSibling"
  | "Copy"
  | "Cut"
  | "Remark"
  | "Detail"
  // The one document-level item, separator-led and always enabled: edit the
  // whole file as text.
  | "EditDocument"
  | "Delete";

export interface ActionItemView {
  id: ActionId;
  label: string;
  enabled: boolean;
  separator_before: boolean;
  danger: boolean;
}

export interface EditView {
  field: EditField;
  buffer: string;
  cursor: number;
  key: string;
  is_element: boolean;
  is_comment: boolean;
  rename_only: boolean;
}

export interface ConvertView {
  step: ConvertStep;
  cursor: number;
  options: DocFormat[];
  target: DocFormat;
  path: string;
  path_cursor: number;
  warnings: string[];
}

// ---- Type-filter facet grid (session::view::TypeFilterView) ----
export type CheckState = "On" | "Partial" | "Off";

export interface TypeFilterCellView {
  label: string;
  state: CheckState;
  is_cursor: boolean;
}

export type TypeFilterRow =
  | { Header: string }
  | { Cells: TypeFilterCellView[] };

export interface TypeFilterView {
  rows: TypeFilterRow[];
  cursor_row: number;
  cursor_col: number;
  active: boolean;
}

export type ModeView =
  | "Normal"
  | { Prompt: { kind: PromptView; question: string } }
  | { Filter: { text: string; cursor: number } }
  | "FilterResults"
  | { TypeFilter: TypeFilterView }
  | { KindSwitch: { cursor: number; options: KindOptionView[] } }
  | { AddPicker: { cursor: number; options: AddOptionView[] } }
  | {
      ActionMenu: {
        cursor: number;
        items: ActionItemView[];
        target_count: number;
        target_label: string;
      };
    }
  | { Convert: ConvertView }
  | "Detail"
  | { Help: { tab: "Help" | "About" } }
  | { Edit: EditView }
  // `from_kind_switch`: the ADR 0012 datetime type pick. These are kind
  // options, so the desktop host renders them in its kind-option surfaces
  // (`#kindMenu` popover / `#overlay` list), not as an inline value `<select>`.
  | { SchemaEnum: { options: string[]; cursor: number; from_schema: boolean; from_kind_switch: boolean } };

// Schema-driven editing constraint for one node (session::schema::EditHint,
// mirrors the Rust enum exactly). `Enum`'s pairs are `[label, value]` tuples
// (serde tuple-serialization); `value` is the raw JSON to write verbatim.
export type EditHint =
  | { Enum: Array<[string, unknown]> }
  | { Bounded: { minimum: number | undefined; maximum: number | undefined; multiple_of: number | undefined } }
  | "None";

// ---- External edit handshake (session::view::ExternalEdit, §8.2) ----
// The Rust enum has one variant (`session::view::ExternalEditKind::Value`):
// a Comment row's multi-line edit is a Block like any other.
export type ExternalEditKind = { Value: { path: Path } };

export interface ExternalEdit {
  initial: string;
  kind: ExternalEditKind;
}

// Mirrors confy-core `schema::types::SchemaSource` (serde external-tag).
export type SchemaSource = { Local: string } | { Url: string };

export interface SchemaStatus {
  source_label: string;
  violation_count: number;
  load_error: string | undefined;
}

// ---- Schema violation with resolved source range (ffi `schema_violations`) ----
export type ViolationCategory = "Value" | "Representation";

export interface ViolationView {
  path: Path;
  pointer: string;
  keyword: string;
  message: string;
  category: ViolationCategory;
  text_range: [number, number] | undefined;
}

// ---- Clipboard paste target (session::state::PasteSlot, ADR 0004 §1) ----
// Externally-tagged like every other Rust enum mirrored here.
export type PasteSlot = { Into: Path } | { After: Path };

// ---- Full-state snapshot (session::view::SessionSnapshot) ----
export interface SessionSnapshot {
  doc_format: DocFormat;
  is_dirty: boolean;
  mode: ModeView;
  rows: ViewRow[];
  cursor: Path;
  // serde `Option`s arrive as `undefined` (serde-wasm-bindgen), never `null`.
  notice: Notice | undefined;
  detail_text: string | undefined;
  external_edit: ExternalEdit | undefined;
  schema_status: SchemaStatus | undefined;
  schema_fetch_request: SchemaSource | undefined;
  convert_write: [string, string] | undefined; // [output_path, text]
  clipboard_count: number | undefined; // Some(n) when the clipboard holds n fragments
  clipboard_cut: boolean; // true = cut (move); false = copy
  clipboard_paths: Path[]; // source node paths captured in the clipboard
  paste_slot: PasteSlot | undefined; // effective_paste_slot(), only while a clipboard is armed
  type_filter_active: boolean; // a committed type filter is narrowing the rows
  // Live text-filter query, in every mode (ModeView.Filter only carries it while
  // the input is focused, FilterResults drops it). Cells fuzzy-highlight against
  // it — see highlight.ts. "" = no filter.
  filter: string;
  // Text filter matches each term contiguously (Intent `ToggleFilterMatch`);
  // render.ts hands it to highlight.ts via `setMatchExact`.
  filter_exact: boolean;
  quit: boolean;
  lang: string; // active UI language code ("en" / "zh-TW")
  cursor_blank_after: number | null; // cursor node's trailing blank-line count
  history_len: number; // undo-history DEPTH, not a commit count (deduped/capped); VS Code host diffs it
  doc_revision: number; // monotonic successful-commit counter; diff this to ask "did that commit?"
}

// ---- Intent (session::intent::Intent) ----
// Helpers below build the externally-tagged objects so UI code never hand-spells
// a variant name and stays in sync with Rust.
export type Intent =
  // Navigation
  | "CursorDown" | "CursorUp" | "CursorHome" | "CursorEnd"
  | { PageUp: number } | { PageDown: number }
  | "ToggleExpand" | "CollapseAll" | "ExpandAll" | "ExpandLevel" | "CollapseLevel"
  // Pointer (Web UI)
  | { SetCursor: Path }
  | { SetPasteSlot: PasteSlot }
  | { RevealPath: Path }
  | { CommitEdit: { value: string | null; name: string | null } }
  | { CommitKind: { path: Path; target: string } }
  | { SetSelection: { paths: Path[] } }
  | { SetTrailing: { path: Path; comment: string | null } }
  // Drag-drop / drag-reorder: the destination is the same `PasteSlot` an armed
  // paste uses, resolved by core's `slot_target` (ADR 0010) — hosts no longer
  // send a hand-derived parent/index.
  | { MoveSelectionTo: { sources: Path[]; slot: PasteSlot; cut?: boolean } }
  // Selection
  | "ToggleSelect" | "ExtendSelectUp" | "ExtendSelectDown"
  // Filter
  | "EnterFilter" | "CommitFilter" | "ExitFilter" | "ExitFilterResults"
  | { SetFilter: string }
  | { FilterChar: string }
  | "FilterBackspace" | "FilterDelete"
  | "FilterCursorLeft" | "FilterCursorRight" | "FilterCursorHome" | "FilterCursorEnd"
  | "ToggleFilterMatch"
  // Type filter
  | "EnterTypeFilter" | "CommitTypeFilter" | "ExitTypeFilter"
  | { TypeFilterMove: [number, number] }
  | "TypeFilterToggle"
  // Kind switch
  | "OpenKindSwitch" | { KindSwitchMove: number } | "KindSwitchCommit" | "ExitKindSwitch"
  // Action menu
  | "OpenActionMenu"
  | { ActionMenuMove: number }
  | "ActionMenuCommit"
  | { ActionMenuPick: ActionId }
  | "ExitActionMenu"
  // Convert
  | "OpenConvert" | { ConvertMove: number } | "ConvertPickFormat"
  | { SetConvertFormat: DocFormat }
  | { SetConvertPath: string }
  | { ConvertPathChar: string }
  | "ConvertPathBackspace" | "ConvertPathDelete"
  | "ConvertPathLeft" | "ConvertPathRight" | "ConvertPathHome" | "ConvertPathEnd"
  | "ConvertRun" | "ConvertConfirm" | "ExitConvert"
  // Detail
  | "ToggleDetail" | "ExitDetail"
  // Help
  | "EnterHelp" | "ExitHelp" | "ToggleHelpTab"
  // Inline edit
  | "BeginEdit" | "BeginEditExternal" | "BeginEditDocument" | "BeginRename" | "EditToggleField"
  | { EditChar: string }
  | "EditBackspace" | "EditDelete"
  | "EditCursorLeft" | "EditCursorRight" | "EditCursorHome" | "EditCursorEnd"
  | "EditCommit" | "EditCancel"
  // External edit resolution (host → core)
  | { ApplyReplace: { path: Path; text: string } }
  | { ApplyBlockText: { path: Path; text: string } }
  | { ApplyEditComment: { path: Path; text: string } }
  // Mutations
  | { Nudge: number }
  | "AddNode" | "AddChild" | "AddSibling" | "DeleteSelected" | "CopySelected" | "CutSelected" | "Paste" | "Remark"
  // Add-type picker
  | { AddPickerMove: number }
  | { AddPickerJump: number }
  | "AddPickerCommit"
  | { AddPickerPick: number }
  | "ExitAddPicker"
  // Undo / Redo
  | "Undo" | "Redo"
  // Lifecycle
  | "Escape" | { PromptKey: string } | "QuitRequested" | "Save"
  | { SaveWritten: string }
  // i18n
  | { SetLang: string }
  | { SetHostNotice: { key: string; args: string[]; source: NoticeSource } }
  // Schema — host ↔ core async handshake (spec §1): host resolves
  // `schema_fetch_request`'s text and dispatches `SchemaLoaded` back; the enum
  // arms drive the constrained-value picker. Mirrors Rust
  // `session::intent::Intent` (Tasks 13/15/16 consume these).
  | { SchemaLoaded: { source: SchemaSource; text: { Ok: string } | { Err: string } } }
  | { SchemaEnumMove: number }
  | { SchemaEnumJump: number }
  | "DetectSchema"
  | "SchemaEnumCommit";
