// confy Web UI — a pure render of the `SessionSnapshot` + a stream of `Intent`s
// back. No editor logic lives here (PORTING §8.4; WEBUI.md). Drives the wasm
// `Session` via the typed `web/confy.ts` wrapper. This module is the
// orchestrator: boot/load, the new web-native chrome (toolbar / filter row /
// footer), `send(Intent)`, and the external-edit handshake. Tree rendering lives
// in `web/render.ts`; mode overlays not yet ported to dedicated chrome keep the
// keyboard-driven `#overlay` fallback.
import { load, Session } from "./confy.js";
import {
  canSaveAs,
  fsAccessAvailable,
  isTauri,
  isTauriMobile,
  openTauriPath,
  pickOpenFile,
  tauriStartupFile,
  type FsHandle,
} from "./fs.js";
import { isVsCode, onHostMessage, post, trackVsCodeTheme } from "./vscode.js";
import { kindWord } from "./kind-labels.js";
import type { ConfigFormat, HostToWebview } from "./vscode-protocol.js";
import { recentAdd, recentRemove, rebuildMenu, setupAppMenu, setWindowTitle } from "./menu.js";
import {
  doConvertWrite,
  doQuickSave,
  doSaveAsCopy,
  fileStem,
  formatFromName,
  initTheme,
  openFromUrl,
  openSaveConvert,
  replaceSession,
  resolveSchemaFetchRequest,
  toggleTheme,
  type HostIo,
} from "./host-io.js";
import {
  cycleSampleFormat,
  inSampleMode,
  loadSample,
  setSampleMode,
  type SampleFormat,
} from "./samples.js";
import { currentKindLabel, editWidthCh, escapeHtml, IC_CARET, renderTree } from "./render.js";
import { syncFab, FAB_CLOSE_IC } from "./fab.js";
import { actionItemHTML } from "./action-menu-items.js";
import { addPickerItemHTML } from "./add-picker-items.js";
import { helpBodyHTML } from "./help-content.js";
import { applyStaticI18n, availableLangs, getLang, LANG_DISPLAY_NAMES, setLang, t, tArgs } from "./i18n.js";
import type { Lang } from "./i18n.js";
import { askConfirm, guardClose } from "./unsaved.js";
import { resolveClick, resetAnchor, rowsInRect, setAnchor } from "./select.js";
import { foldedEntries, type ToolbarEntry } from "./toolbar-fold.js";
import { installDnd } from "./dnd.js";
import { documentEdgeLine, slotLineIndentPx } from "./slot-line.js";
import { panelHTML, wirePanel, schemaHintText } from "./panel.js";
import { renderCrumbs, wireCrumbDismiss } from "./breadcrumb.js";
import { byteToCodeUnit, codeUnitToByte } from "./text-offset.js";
import { bindPromptClicks, promptButtonsHTML } from "./prompt.js";
import { typeFilterHTML, wireTypeFilter } from "./typefilter.js";
import {
  type ConvertRefs,
  type ConvertSurface,
  extForTag,
  renderConvertDialog as renderConvertDialogShared,
  runSaveConvert as runSaveConvertShared,
  wireConvertDialog,
} from "./convert-dialog.js";
import type {
  ConvertView,
  EditField,
  ExternalEdit,
  ExternalEditKind,
  Intent,
  ModeView,
  Notice,
  PasteSlot,
  Path,
  PromptView,
  SchemaSource,
  SessionSnapshot,
  TypeFilterView,
  ViewRow,
} from "./types.js";
import { createBatcher, modeTag } from "./mode.js";
import { drainDiagIfEnabled, resetDiagCursor } from "./diag.js";
import { navRowCount, resolveKeyIntent, treePageStep } from "./key-intent.js";

let session: Session | null = null;
let snap: SessionSnapshot | null = null;
// Set by a completed marquee drag so the trailing `click` doesn't also fire a
// single-row selection (mouseup → click ordering).
let suppressClick = false;

// Host-owned file state. `fileHandle` is non-null only when the doc is backed
// by a real on-disk file opened/saved through the File System Access API.
let fileHandle: FsHandle | null = null;
let fileName: string | null = null;
// Guards `schema_fetch_request` (§comment-advisory follow-up issue #2): the
// request now persists across dispatches until `apply_schema_text` resolves
// it (no longer drained on every unrelated dispatch), so `render()` can be
// called again for an unrelated reason while a fetch is still in flight —
// without this it would fire a duplicate concurrent fetch for the same
// source. It names the session that asked: a document opened meanwhile is a
// new session and may fetch its own schema at once.
let schemaFetchFor: Session | null = null;

// ---- DOM ----
function $<T extends HTMLElement = HTMLElement>(id: string): T {
  const el = document.getElementById(id);
  if (!el) throw new Error(`missing element #${id}`);
  return el as T;
}
const tree = $<HTMLDivElement>("tree");
const overlay = $("overlay");
const overlayScrim = $("overlayScrim");
// Tree vs read-only Raw text view (#12) vs Raw write mode (T7): a pending
// document-level external edit (empty path) routes here instead of the
// per-node `#ext-modal`. The Session stays the single source of truth; the
// document buffer (R22) is host-local text that only reaches the Session on
// an explicit Apply.
type RawState = "off" | "view" | "write";
let rawState: RawState = "off";
// The last-applied text while write mode is open — the R6/R7 dirty check
// compares the live `#rawEdit` value against this, never against
// `session.serialize()` directly (R22: an un-applied buffer is not the
// document). Seeded on entry, re-seeded after each successful Apply (R5),
// `null` whenever write mode is not open.
let rawWriteBaseline: string | null = null;
const statusEl = $("status");
const errorEl = $("error");
const toastEl = $("toast");
const fmtPill = $("fmtPill");
const crumbsEl = $("crumbs");
wireCrumbDismiss();
const titleEl = $("title");
const selBadge = $("selBadge");
const clipBadge = $("clipBadge");
const themeBtn = $<HTMLButtonElement>("btnTheme");
const langBtn = $<HTMLButtonElement>("btnLang");
const langLabel = $("langLabel");
const openBtn = $<HTMLButtonElement>("btnOpen");
const saveBtn = $<HTMLButtonElement>("btnSave");
const saveAsBtn = $<HTMLButtonElement>("btnSaveAs");
const FS_AVAILABLE = fsAccessAvailable();

// VS Code webview host (third shell): the extension host owns file I/O and
// the undo entry point — see web/vscode.ts + editors/vscode/. All VS Code
// behavior differences below are gated on this flag so the browser and Tauri
// hosts are untouched when acquireVsCodeApi is absent.
const VSHOST = isVsCode();
// Desktop (Tauri) minus mobile: the host with a native menu bar AND a native
// window title bar, so the toolbar header can be replaced by both.
const TAURI_DESKTOP = isTauri() && !isTauriMobile();

// VS Code host-bridge state. Declared up here (not inside the bridge block
// further down) because `render()` — which reads hostDirty — sits above that
// block; module-scope order makes the closure resolve at boot regardless, but
// keeping them here reads cleanly. See the "VS Code host bridge" block below.
let hostDirty = false; // tab dirty mirror; authoritative over snap.is_dirty here
// Set when a text-changed failed to parse: the visible tree is stale, so
// posting edits from it would clobber newer raw text. Cleared by the next
// text-changed that parses.
let staleTree = false;

// Dispatch every `send` inside `fn` with a single render at the end, so a
// multi-intent gesture (nav+select, per-branch toggles, save/convert seeding)
// rebuilds the tree DOM once instead of once per intent.
const { batch, isBatching } = createBatcher(render, notifyHost);

// The host surface the shared I/O flows (host-io.ts) are parameterized on.
const io: HostIo = {
  fsAvailable: FS_AVAILABLE && !VSHOST,
  canSaveAs: canSaveAs() && !VSHOST,
  getSnap: () => snap,
  getSession: () => session,
  ask: askConfirm,
  send,
  batch,
  serialize: () => session?.serialize() ?? null,
  getFileName: () => fileName,
  getHandle: () => fileHandle,
  setHandle: (h) => {
    fileHandle = h;
  },
  ok: (msg) => setStatus(msg, ""),
  err: (msg) => setStatus("", msg),
  afterSaveAs: (handle, name) => {
    if (handle.path) {
      recentAdd(handle.path, name);
      void rebuildMenu();
    }
  },
  adoptFile: (text, format, handle, name) => {
    // Converting from Raw write mode keeps the user typing where they were.
    const el = $<HTMLTextAreaElement>("rawEdit");
    const caret = rawState === "write" ? ([el.selectionStart, el.selectionEnd] as const) : null;
    openText(text, format, handle, name);
    if (caret && rawState !== "write") {
      send("BeginEditDocument");
      el.setSelectionRange(...caret);
    }
  },
  attachFile: (handle, name) => {
    fileHandle = handle;
    fileName = name;
    setSampleMode(false);
    session!.setStrictJson(snap!.doc_format === "Json" && /\.json$/i.test(name));
    send("DetectSchema"); // a relative schema path may resolve now
  },
  hasUnappliedText: rawEditDirty,
};

// ---- bootstrap ----
// ---- language ----
function updateLangUI() {
  langLabel.textContent = getLang() === "zh-TW" ? "繁" : "EN";
  applyStaticI18n();
}

function chooseLang(lang: Lang) {
  setLang(lang);
  if (session) send({ SetLang: getLang() });
  updateLangUI();
  render();
  void rebuildMenu();
}

// Menu > File > New > <format>: same as reloading the page with no startup
// file/URL — discard the current doc and load the built-in sample in the
// chosen format.
async function doNew(format: SampleFormat): Promise<void> {
  if (!(await confirmDiscard())) return;
  loadSample(format, openSample);
}

// Menu > File > Open Recent handler: reopen a previously-known Tauri path.
// Missing file (deleted/moved on disk) drops it from the list with an error.
async function openRecentPath(path: string): Promise<void> {
  const opened = await openTauriPath(path);
  if (!opened) {
    recentRemove(path);
    void rebuildMenu();
    setStatus("", t("web.menu.recentGone"));
    return;
  }
  if (!(await replaceDocument(opened.text, formatFromName(opened.name), opened.handle, opened.name))) return;
  recentAdd(path, opened.name);
  void rebuildMenu();
}

async function main() {
  initTheme();
  if (VSHOST) {
    document.body.classList.add("host-vscode");
    trackVsCodeTheme("auto");
  } else if (TAURI_DESKTOP) {
    document.body.classList.add("host-tauri-desktop");
  }
  // The Tree/Raw toggle lives in the header's #editGroup by default (left of
  // Info), but VS Code / Tauri desktop hide the whole header (native chrome
  // replaces Open/Save/Undo/Redo/theme/lang/info there) — without this move
  // the toggle would vanish for those two hosts too, losing the only UI path
  // to the webview's Raw view (unlike Undo/Redo, VS Code/Tauri have no native
  // equivalent for it). Reattach it as the last filter-row control, its
  // pre-relocation spot, keeping those hosts' behavior unchanged.
  if (VSHOST || TAURI_DESKTOP) {
    document.querySelector(".filterbar")!.appendChild($("btnViewToggle"));
  }
  applyStaticI18n();
  updateLangUI();
  // Not awaited: menu build is several async IPC round-trips; don't delay wasm load on it.
  void setupAppMenu({
    doNew,
    doOpen,
    openUrlModal,
    doSave,
    openSaveConvert: openSaveAs,
    send,
    undo: () => uiUndo(),
    redo: () => uiRedo(),
    toggleTheme,
    chooseLang,
    openRecentPath,
    err: (msg) => setStatus("", msg),
  });
  const wasmUrl = new URL("./pkg/confy_ffi_bg.wasm", import.meta.url);
  await load(wasmUrl);
  updateSaveLabel();
  if (VSHOST) {
    onHostMessage(handleHostMsg);
    post({ type: "ready" });
    bindGlobal();
    return;
  }
  guardClose(hasUnsavedEdits, confirmDiscard);
  // Desktop (Tauri): open a file passed on the command line; else ?url= deep-link; else sample.
  const startup = await tauriStartupFile();
  const urlParam = new URLSearchParams(location.search).get("url");
  if (startup) {
    openText(startup.text, formatFromName(startup.name), startup.handle, startup.name);
    if (startup.path) {
      recentAdd(startup.path, startup.name);
      void rebuildMenu();
    }
  } else if (urlParam) {
    await openFromUrl(io, openText, urlParam);
  } else {
    loadSample("toml", openSample);
  }
  bindGlobal();
}

// Opener the shared sample helpers (samples.ts) call back into.
function openSample(text: string, format: SampleFormat) {
  openText(text, format, null, "sample", true);
}

function openText(
  text: string,
  format: "toml" | "json" | "yaml" | "yml",
  handle: FsHandle | null = null,
  name: string | null = null,
  asSample = false,
) {
  const next = replaceSession(session, text, format, (msg) => setStatus("", msg));
  if (!next) return;
  session = next;
  // A VS Code reload keeps the user's typing: `rearmRawWriteAfterReload`.
  if (!hostInitiated) dropRawWrite();
  setSearchText(""); // the new Session starts unfiltered
  // The new Session carries a new diag ring whose `seq` restarts at 0 — see
  // `resetDiagCursor`. This is the one site that swaps the session.
  resetDiagCursor();
  fileHandle = handle;
  fileName = name;
  setSampleMode(asSample);
  resetAnchor(); // a stale shift-range anchor must not survive the document swap
  // `strict_json` drives the per-row comment-advisory decoration — only the
  // host knows the real extension; the wasm core treats .json/.jsonc
  // identically. Set before the first dispatch so the initial snapshot's
  // rows already reflect it. Sample docs have no real filename (`name` is
  // the literal "sample"), so a `.json` sample is detected via `format`
  // instead of the name regex — otherwise it never sets strict_json/never
  // gets the comment advisory (issue: sample JSON exempt from the check).
  const isPlainJson =
    format === "json" && (asSample || (!!name && /\.json$/i.test(name)));
  if (isPlainJson) session.setStrictJson(true);
  // A fresh Session always boots at core's default lang (`en`) — sync it to the
  // selector's persisted choice so status/error/About text match immediately.
  snap = session.dispatch({ SetLang: getLang() });
  // One-shot advisory when the file already had comments at open (a JSONC
  // upgrade the user didn't ask for) — dispatched after SetLang, which
  // clears any pending notice. Comments added later in-session are covered
  // by the persistent `comment_advisory` row projection and don't need this.
  if (isPlainJson && session.hadCommentsAtOpen()) {
    snap = session.dispatch({
      SetHostNotice: { key: "web.host.json-comments-detected", args: [], source: "host-web" },
    });
  }
  render();
}

// Switch between the interactive tree and the read-only serialized text.
// `off`/`view` are a *view* of the same document — no editing — so they just
// re-render. The single toggle button's label is the view tapping/clicking
// switches TO (mirrors touch/app.ts's `setRawState`); `active` while in Raw.
// `body.raw-view`/`body.raw-write` derive from `rawState` here in one place
// (R27) — the manual entry point (this button). `enterRawWrite` below is the
// automatic one (R1/R2), applying the same chrome without recursing into
// `render()` (it runs from inside `render()` itself).
function setRawState(next: RawState) {
  if (rawState === "off" && next !== "off") saveTreeScroll();
  rawState = next;
  applyRawChrome();
  render();
}

// Read the live position only while the tree is the visible view — once Raw
// is up the browser has already clamped it to 0.
function saveTreeScroll() {
  treeScrollTop = $("treeWrap").scrollTop;
}

// The tree's reading position while the Raw pane covers it (2026-09-16).
// Unlike `#rawEdit` — which is itself `display:none`d and therefore has its
// scroll preserved by the browser — the *scroller* `#treeWrap` stays
// displayed in Raw and only its child `#tree` is hidden, so the content
// height collapses to 0 and the browser commits `scrollTop = 0`. Saving it
// here and restoring it in `renderRawOrTree` gives the tree the same
// each-view-keeps-its-own-position guarantee the Raw pane already had
// (touch gets this for free: it hides the whole pane).
let treeScrollTop = 0;

function applyRawChrome() {
  const shown = rawState !== "off";
  const vt = $("btnViewToggle");
  vt.textContent = shown ? t("web.toolbar.viewToggle.tree") : t("web.toolbar.viewToggle.raw");
  vt.classList.toggle("active", shown);
  document.body.classList.toggle("raw-view", shown);
  document.body.classList.toggle("raw-write", rawState === "write");
  // Single-element Raw pane (2026-09-14): view ↔ write is one attribute on
  // one `<textarea>`, derived here alongside the body classes (R27's "one
  // place"), so no code path can leave the box editable outside write mode.
  $<HTMLTextAreaElement>("rawEdit").readOnly = rawState !== "write";
}

// R1/R2: a pending *document-level* external edit (empty path) routes to the
// Raw pane's write mode instead of the per-node `#ext-modal` — checked from
// `render()`, before `renderRawOrTree()`, so this pass already ends in the
// right end state. Guarded on `rawState !== "write"` so it seeds the
// textarea exactly once per pending edit (R8): `pending_external_edit`
// (and therefore `snap.external_edit`) stays truthy across every render
// until an actual Apply/Escape, so without the guard an unrelated re-render
// (theme toggle, a notice clearing) would clobber the user's typing.
function maybeEnterRawWrite() {
  if (!snap?.external_edit || rawState === "write") return;
  const kind = snap.external_edit.kind;
  const path = kind.Value.path;
  if (path.length === 0) enterRawWrite(snap.external_edit.initial);
}

// Seeds the pane from the pending edit's initial text (the whole document,
// R20/`multiline_edit_initial(&[])`). Nothing is swapped and nothing is
// copied: view and write are the same element, so the reading position
// simply stays where it was (Switching table: "no scroll jump" / "caret
// continuity" are now structural).
//
// The caret is seated on the **first visible line**, not offset 0
// (2026-09-16). A caret at 0 in a scrolled pane is a standing order to the
// browser to scroll back to the head the moment the element takes focus —
// Firefox does exactly that (Chrome does not, which is why this survived a
// full Chromium pass). It is also the wrong place to start typing: the user
// asked to edit what they are looking at.
function enterRawWrite(initial: string) {
  // "Edit whole file" can open write mode straight from the tree — the same
  // hand-off `setRawState` makes, so the tree's position is saved here too.
  if (rawState === "off") saveTreeScroll();
  const editEl = $<HTMLTextAreaElement>("rawEdit");
  const top = editEl.scrollTop;
  const left = editEl.scrollLeft;
  editEl.value = initial;
  rawWriteBaseline = initial;
  rawState = "write";
  applyRawChrome();
  editEl.focus();
  const at = offsetAtScrollTop(editEl, initial, top);
  editEl.setSelectionRange(at, at);
  restorePaneScroll(editEl, top, left);
}

// First character of the topmost visible line, given a scroll offset.
// Inverse of `scrollRawToOffset`'s line arithmetic, same metrics source.
function offsetAtScrollTop(el: HTMLTextAreaElement, text: string, top: number): number {
  const cs = getComputedStyle(el);
  const lineHeight = parseFloat(cs.lineHeight) || 20;
  const padTop = parseFloat(cs.paddingTop) || 0;
  const line = Math.max(0, Math.round((top - padTop) / lineHeight));
  let idx = 0;
  for (let n = 0; n < line; n++) {
    const nl = text.indexOf("\n", idx);
    if (nl < 0) return idx;
    idx = nl + 1;
  }
  return idx;
}

// Write the pane's scroll back, then once more after layout: a caret move on
// a focused textarea can scroll it into view *asynchronously* (Firefox), i.e.
// after a synchronous restore has already run.
function restorePaneScroll(el: HTMLTextAreaElement, top: number, left: number) {
  el.scrollTop = top;
  el.scrollLeft = left;
  requestAnimationFrame(() => {
    el.scrollTop = top;
    el.scrollLeft = left;
  });
}

// R4/R5: Apply (⌘/Ctrl+Enter) commits the whole buffer and stays in write
// mode regardless of outcome — success is read off `doc_revision` (R5),
// never `history_len` (provably not a commit counter: a no-change Apply, or
// one at the undo cap, leaves it flat while `doc_revision` still moves) and
// never the notice (a rejected buffer can surface at any severity, F4). A
// commit re-seeds the textarea from the canonical `serialize()` and moves
// the dirty baseline forward; a failure leaves the buffer — and the
// baseline — exactly as the user left them, so the notice is the only
// visible change (R4: "a failed Apply is a notice, not lost work").
function applyRawEdit(): boolean {
  const editEl = $<HTMLTextAreaElement>("rawEdit");
  const before = snap?.doc_revision;
  send({ ApplyReplace: { path: [], text: editEl.value } });
  const committed = !!snap && snap.doc_revision !== before;
  if (committed) {
    // Re-seeding a `<textarea>` resets its scroll and caret, and the pane is
    // now the scroll container itself — so both are restored around the
    // assignment (with the `<pre>` gone, nothing else holds the position).
    const top = editEl.scrollTop;
    const left = editEl.scrollLeft;
    const selStart = editEl.selectionStart;
    const selEnd = editEl.selectionEnd;
    rawWriteBaseline = session!.serialize();
    editEl.value = rawWriteBaseline;
    // Selection first, scroll last (+ re-asserted after layout): the caret
    // is what a browser scrolls into view, so it must not have the final say.
    editEl.setSelectionRange(selStart, selEnd);
    restorePaneScroll(editEl, top, left);
  }
  // `renderRawControls` is not needed here: both band controls are enabled by
  // the mode alone now (2026-09-15), and the mode did not change.
  return committed;
}

// Raw write mode holds text the document has not seen yet.
function rawEditDirty(): boolean {
  return rawState === "write" && $<HTMLTextAreaElement>("rawEdit").value !== rawWriteBaseline;
}

// R6: saving in write mode always means "save what I see" — apply the buffer
// first only if it is dirty, and report false (don't save) if that Apply did
// not commit. A clean buffer costs no Apply/`doc_revision` bump. Every save
// route goes through here: `doSave` and `openSaveAs`.
function flushRawEdit(): boolean {
  return !rawEditDirty() || applyRawEdit();
}

// Edits that are not in the file yet: the document's, or unapplied Raw text.
function hasUnsavedEdits(): boolean {
  return rawEditDirty() || !!session?.isDirty();
}

// Ask before unsaved edits are dropped. Resolves false when the user stays.
async function confirmDiscard(): Promise<boolean> {
  return !hasUnsavedEdits() || askConfirm(t("web.unsaved.confirm"), t("web.common.discard"));
}

// Open another document in place of this one, asking first. The question comes
// last, after the file picker or the download, so it covers edits made meanwhile.
async function replaceDocument(...args: Parameters<typeof openText>): Promise<boolean> {
  if (!(await confirmDiscard())) return false;
  openText(...args);
  return true;
}

// The document under Raw write mode was replaced, so its buffer and baseline
// describe the wrong file. Stay in Raw, showing the new one.
function dropRawWrite() {
  if (rawState !== "write") return;
  rawWriteBaseline = null;
  rawState = "view";
  applyRawChrome();
}

// R7: Escape exits write mode back to Raw view, peeling core's pending edit
// via `Escape` (lifting the empty-path lock, R21/R24) — gated on a confirm
// only when the buffer differs from the last-applied baseline, matching the
// per-node modal's cancel path plus the confirm this feature's whole-file
// payload warrants. No scroll hand-off: the pane the user was reading is the
// same element in view mode, `readonly` instead of writable.
//
// `to` is where the exit lands (2026-09-14): `"view"` for Escape and the
// band's toggle, `"off"` for the header's Tree/Raw button — pressing "Tree"
// means Tree, so it takes ONE press from write mode, not a detour through
// Raw view. Both share this one gate; only the landing state differs.
async function exitRawWrite(to: RawState = "view"): Promise<void> {
  const editEl = $<HTMLTextAreaElement>("rawEdit");
  if (
    editEl.value !== rawWriteBaseline &&
    !(await askConfirm(t("web.raw.discard-confirm"), t("web.common.discard")))
  ) {
    return;
  }
  rawWriteBaseline = null;
  send("Escape");
  setRawState(to);
}

// The band's left control toggles Edit ↔ Cancel in place (2026-09-17,
// swapped from the single Edit→Apply control): `Edit` in Raw view enters
// write mode through core's pending-edit flow; `Cancel` in Raw write
// discards the buffer and leaves, in the same spot the user pressed Edit.
// Shared by the button and the overflow-menu entry.
// Whole-file editing is refused while the VS Code side-by-side text doesn't
// parse (`staleTree`): an Apply made then bumps `doc_revision` and re-seeds
// the buffer, but `notifyHost` drops the `edit` post, so the whole typed file
// would be silently discarded by the next successful reload. Same rule the
// host-side `exec` path already applies to Save As. Never true off VS Code.
function editDocumentBlocked(): boolean {
  if (!staleTree) return false;
  setStatus("", t("web.vscode.staleTree"));
  return true;
}

function rawToggle(): void {
  if (rawState === "write") {
    cancelRawEdit();
    return;
  }
  if (editDocumentBlocked()) return;
  send("BeginEditDocument");
}

// The band's right control, static Apply (moved here 2026-09-17 from the
// morphing left control): commit *and* leave write mode, the mirror of
// Cancel's discard-and-leave — both controls now end the mode, so neither is
// a trap. Same shape as `flushRawEdit`'s gate: a clean buffer just exits
// (no pointless `doc_revision` bump), and a *failed* Apply returns early, so
// R4 still holds — the buffer and the notice stay, nothing is lost. The
// keyboard's `⌘↩` deliberately keeps its apply-and-stay meaning (KEYMAP.md):
// it is the checkpoint you press while still typing.
function applyRawAndExit(): void {
  const editEl = $<HTMLTextAreaElement>("rawEdit");
  if (editEl.value !== rawWriteBaseline && !applyRawEdit()) return;
  void exitRawWrite();
}

// The band's left-control write-mode half (2026-09-17: previously a
// dedicated Cancel button; now the same slot Edit occupies in view mode):
// discard back to the last applied text and leave write mode. No confirm —
// pressing a control labelled Cancel *is* the confirmation (`exitRawWrite`'s
// own gate is then inert, the buffer being clean by then); `Esc` keeps the
// confirm because it is a keystroke, not a deliberate press on "discard".
function cancelRawEdit(): void {
  if (rawState !== "write") return;
  revertRawEdit();
  void exitRawWrite();
}

// Undo/redo *inside the document buffer* (Raw write mode). The gesture there
// means "undo my typing", not core's document history — which is locked
// while the empty-path edit is open anyway (R24 /
// `core.document.edit-locked`). `execCommand` is deprecated but is the only
// API that reaches a `<textarea>`'s own undo stack, and every programmatic
// `.value` write (entry, Apply, revert) clears that stack — so buffer undo
// can never cross an Apply, which is exactly the stale-buffer overwrite
// R24's lock exists to prevent. Returns false when not in write mode, so
// callers can fall through to the core route.
function rawBufferHistory(dir: "undo" | "redo"): boolean {
  if (rawState !== "write") return false;
  const editEl = $<HTMLTextAreaElement>("rawEdit");
  editEl.focus();
  document.execCommand(dir);
  return true;
}

// ⌘/Ctrl+Enter Apply, ⌘/Ctrl+S apply-if-dirty-then-save, ⌘/Ctrl+Z / ⇧⌘Z / ⌘Y
// buffer undo-redo, Esc exit — the only keys write mode itself handles; every
// other key is native `<textarea>` typing. In Raw *view* the same element is
// `readonly` and handles nothing: the press falls through to
// `document.body`'s global delegation (which skips only a *writable*
// textarea), so Raw view keeps every shortcut it had when it was a `<pre>`.
function onRawEditKey(ev: KeyboardEvent) {
  if ((ev.target as HTMLTextAreaElement).readOnly) return;
  const mod = ev.ctrlKey || ev.metaKey;
  if (mod && ev.key === "Enter") {
    ev.preventDefault();
    applyRawEdit();
  } else if (mod && (ev.key === "s" || ev.key === "S")) {
    ev.preventDefault();
    void doSave();
  } else if (mod && (ev.key === "z" || ev.key === "Z" || ev.key === "y" || ev.key === "Y")) {
    // Handled here rather than left to the browser because VS Code's webview
    // preload `preventDefault()`s ⌘/Ctrl+Z and ⌘/Ctrl+Y and forwards them to
    // the workbench's `undo`/`redo` command, which never reaches this
    // textarea (measured 2026-09-17: ⌘X/C/V work in that host, ⌘Z/Y do
    // nothing). Acting first and stopping propagation gives all three hosts
    // ONE route for the buffer: the element's own undo stack. ⇧⌘Z is redo,
    // macOS's own redo gesture and VS Code's default `redo` binding.
    ev.preventDefault();
    ev.stopPropagation();
    rawBufferHistory(ev.key === "y" || ev.key === "Y" || ev.shiftKey ? "redo" : "undo");
  } else if (ev.key === "Escape") {
    ev.preventDefault();
    void exitRawWrite();
  }
}

// Render whichever view is active. Raw *view* mirrors `session.serialize()`
// (the live document, including unsaved edits) into the same `<textarea>`
// the write mode types in; R8 holds because the assignment is reachable only
// from the `"view"` branch — in write mode the user owns the buffer and the
// render loop never touches its value, scroll or selection. The view-mode
// re-seed is skipped when the text is unchanged (assigning `.value` would
// otherwise reset the reading position on every unrelated re-render).
function renderRawOrTree() {
  const editEl = $<HTMLTextAreaElement>("rawEdit");
  const raw = rawState !== "off";
  const returning = !raw && tree.classList.contains("hidden");
  editEl.classList.toggle("hidden", !raw);
  tree.classList.toggle("hidden", raw);
  if (rawState === "view") {
    const text = session!.serialize();
    if (editEl.value !== text) {
      const top = editEl.scrollTop;
      editEl.value = text;
      editEl.scrollTop = top;
    }
  }
  // Restored *before* `renderTree` so a cursor that moved while Raw was up
  // (the caret → cursor sync) still gets the last word via its scroll-follow.
  if (returning) $("treeWrap").scrollTop = treeScrollTop;
  if (!raw) renderTree(tree, snap!, getEdit());
}

// R14/R16: a breadcrumb pick additionally selects the node's source span in
// the Raw pane. The inverse direction (caret → cursor) is
// `syncCursorFromRawCaret` below, which is why this one sets
// `rawJumpLatch` — the two would otherwise chase each other. Gated on a clean
// write buffer: `text_range`s come from the last commit, so a dirty
// buffer's text_range may point into text that is no longer there, and the
// host cannot know whether the buffer even parses until an Apply is
// attempted (R17). Raw view has no separate buffer — it always mirrors
// `session.serialize()` live — so the gate only applies in write mode.
// One code path for both states since the pane is one element: select, then
// scroll the span into view explicitly (`setSelectionRange` alone does not
// scroll — measured 2026-09-14: the selection landed 4.9k px below the
// viewport in both states).
function jumpSelectRawSpan(path: Path) {
  if (rawState === "off" || !session) return;
  const editEl = $<HTMLTextAreaElement>("rawEdit");
  if (rawState === "write" && editEl.value !== rawWriteBaseline) {
    statusEl.textContent = t("web.raw.jump-needs-apply");
    return;
  }
  // `span_of` rather than the `outline()` walk: outline omits Comment nodes
  // by design (VS Code symbols), which made a jump to a comment row a
  // silent no-op even though the projection carries its real text_range.
  const span = session.spanOf(path);
  if (!span) return;
  const text = session.serialize();
  const start = byteToCodeUnit(text, span[0]);
  const end = byteToCodeUnit(text, span[1]);
  rawJumpLatch = true;
  editEl.focus();
  editEl.setSelectionRange(start, end);
  scrollRawToOffset(editEl, text, start);
}

// Q4, the inverse of the breadcrumb jump: moving the caret in the Raw pane
// moves the tree cursor (and so the breadcrumb) onto the Node the caret is
// sitting in. Core answers `offset -> path` with `node_at_offset`, the
// innermost containing Node — `spanOf`'s exact inverse.
//
// Three guards, because a two-way binding loops by default:
//   1. `rawJumpLatch` — a jump *we* performed must not bounce back as a
//      caret move. The latch is consumed by the next sync attempt.
//   2. debounce — a drag-select or held arrow key fires per code unit; one
//      dispatch per settled caret is enough (50 ms, the same order as the
//      render loop).
//   3. identity short-circuit — resolving to the Node already under the
//      cursor dispatches nothing, so an unrelated re-render cannot be
//      triggered by simply clicking inside the current row.
// The dirty-write-buffer gate is R17's, for R17's reason: `text_range`s come
// from the last commit, so they do not describe an uncommitted buffer.
let rawJumpLatch = false;
let rawCaretTimer = 0;

function onRawCaretMove() {
  clearTimeout(rawCaretTimer);
  rawCaretTimer = window.setTimeout(syncCursorFromRawCaret, 50);
}

function syncCursorFromRawCaret() {
  rawCaretTimer = 0;
  if (rawJumpLatch) {
    rawJumpLatch = false;
    return;
  }
  if (rawState === "off" || !session || !snap) return;
  const editEl = $<HTMLTextAreaElement>("rawEdit");
  if (rawState === "write" && editEl.value !== rawWriteBaseline) return;
  const text = session.serialize();
  const path = session.nodeAtOffset(codeUnitToByte(text, editEl.selectionStart));
  if (!path) return;
  if (JSON.stringify(path) === JSON.stringify(snap.cursor)) return;
  send({ RevealPath: path });
}

// Put the line holding `offset` a third of the pane down, the way the tree's
// own Reveal centers a row. Line height comes from the computed style rather
// than a constant so the rule survives a font-size change.
function scrollRawToOffset(el: HTMLTextAreaElement, text: string, offset: number) {
  let line = 0;
  for (let i = 0; i < offset && i < text.length; i++) {
    if (text.charCodeAt(i) === 10) line++;
  }
  const cs = getComputedStyle(el);
  const lineHeight = parseFloat(cs.lineHeight) || 20;
  const padTop = parseFloat(cs.paddingTop) || 0;
  el.scrollTop = Math.max(0, padTop + line * lineHeight - el.clientHeight / 3);
}

// R13 (amended 2026-09-17: left/right roles swapped for a safer, more
// intuitive exit — Cancel now lands in the same spot as Edit; Apply is a
// static control that never moves): the crumbs-row Raw control band — a
// left toggle (編輯 ↔ 取消) plus a right static 套用: two same-size controls
// that are both present whenever Raw is active. Nothing appears or
// disappears under the pointer; a control that does not apply to the live
// state is `disabled`, so the band's geometry is static. The left control's
// label is the **effect of pressing it** — 編輯 in Raw view (accent-filled:
// the one thing to do there), 取消 in Raw write, where it drops the fill to
// sit level with 套用 because both are now exits (Apply = commit and leave,
// Cancel = discard and leave). They are therefore enabled by the mode
// alone, not by a dirty buffer: a clean buffer still needs a way out of
// write mode. There is no Save control here: ⌘S applies-then-saves and the
// header owns the only Save.
function renderRawControls() {
  const band = $("rawControls");
  band.classList.toggle("hidden", rawState === "off");
  if (rawState === "off") return;
  const toggleBtn = $<HTMLButtonElement>("btnRawToggle");
  const writing = rawState === "write";
  const toggleLabel = t(writing ? "web.raw.controls.cancel" : "web.raw.controls.edit");
  $("btnRawToggleLabel").textContent = toggleLabel;
  toggleBtn.title = toggleLabel;
  toggleBtn.classList.toggle("primary", !writing);
  // Enabled by the mode alone, except while the tree is paused (`staleTree`,
  // VS Code only): entering write mode from a stale document would produce an
  // Apply that never reaches the host — see `editDocumentBlocked`.
  toggleBtn.disabled = !writing && staleTree;
  $<HTMLButtonElement>("btnRawApply").disabled = !writing;
}

// Cancel's first half: discard the edits back to the last applied text. The
// mode change is `cancelRawEdit`'s second half — this function only touches
// the buffer (`applyRawEdit` is its mirror image). The scroll position is
// preserved around the re-seed for the same reason: assigning `.value`
// resets the pane, which is the scroll container — and the caret is moved
// *before* that restore, onto the first visible line rather than offset 0,
// for `enterRawWrite`'s reason (a focused caret at 0 scrolls Firefox back to
// the head; this is why a dirty Cancel jumped while a clean one — which
// returns early above, touching neither value nor caret — did not).
function revertRawEdit() {
  const editEl = $<HTMLTextAreaElement>("rawEdit");
  if (rawState !== "write" || rawWriteBaseline === null || editEl.value === rawWriteBaseline) return;
  const top = editEl.scrollTop;
  const left = editEl.scrollLeft;
  editEl.value = rawWriteBaseline;
  const at = offsetAtScrollTop(editEl, rawWriteBaseline, top);
  editEl.setSelectionRange(at, at);
  restorePaneScroll(editEl, top, left);
  renderRawControls();
}

// Confirmed paste target (ROW_STATE_MODEL.md §6, state #6): always reflects
// where `v`/Paste would actually land — `snap.paste_slot` is core's own
// `effective_paste_slot()` (`session.rs`), surfaced whenever the clipboard
// is armed, so this already includes the implicit `After(cursor)` fallback;
// the `?? { After: snap.cursor }` below is a defensive mirror of that same
// fallback in case that invariant ever changes. Independent of hover; never
// cleared by mouseleave — this is the fix for the "must move the mouse off
// the tree to see the committed target" complaint.
function renderConfirmedPasteCue(snap: SessionSnapshot) {
  tree.querySelectorAll(".paste-target").forEach((el) => el.classList.remove("paste-target"));
  const pasteTargetLine = $("pasteTargetLine");
  if ((snap.clipboard_count ?? 0) === 0 || rawState !== "off") {
    pasteTargetLine.style.display = "none";
    return;
  }
  const slot: PasteSlot = snap.paste_slot ?? { After: snap.cursor };
  // The root row is never drawn, so both of its slots would otherwise show
  // nothing at all — the two invisible steps at the top of paste-mode
  // stepping. `documentEdgeLine` says which row edge stands in for it.
  const rootLine = documentEdgeLine(tree, slot);
  if (rootLine) {
    const wrap = $("treeWrap");
    const rr = rootLine.vRow.getBoundingClientRect();
    const wrr = wrap.getBoundingClientRect();
    const rootIndent = (rootLine.hRow.querySelector(".indent") as HTMLElement | null)?.offsetWidth ?? 0;
    pasteTargetLine.style.top = `${(rootLine.edge === "top" ? rr.top : rr.bottom) - wrr.top + wrap.scrollTop}px`;
    pasteTargetLine.style.left = `${rootIndent + 8}px`;
    pasteTargetLine.style.display = "block";
    return;
  }
  if ("Into" in slot) {
    pasteTargetLine.style.display = "none";
    tree
      .querySelector<HTMLElement>(`.row[data-path='${CSS.escape(JSON.stringify(slot.Into))}']`)
      ?.classList.add("paste-target");
    return;
  }
  const rowEl = tree.querySelector<HTMLElement>(
    `.row[data-path='${CSS.escape(JSON.stringify(slot.After))}']`,
  );
  if (!rowEl) {
    pasteTargetLine.style.display = "none";
    return;
  }
  const wrap = $("treeWrap");
  const r = rowEl.getBoundingClientRect();
  const wr = wrap.getBoundingClientRect();
  const indentW = (rowEl.querySelector(".indent") as HTMLElement | null)?.offsetWidth ?? 0;
  pasteTargetLine.style.top = `${r.bottom - wr.top + wrap.scrollTop}px`;
  // `After(<expanded branch>)` inserts as that branch's first child, so the
  // line belongs one level deeper — as the TUI has always drawn it (ADR 0010).
  pasteTargetLine.style.left = `${slotLineIndentPx(rowEl, indentW) + 8}px`;
  pasteTargetLine.style.display = "block";
}

// Continuous per-pixel preview of the armed-paste target under the pointer,
// client-only (no `dispatch`/no re-render) — reuses `armedPasteTarget`'s relY
// math (`getBoundingClientRect()`, `(ev.clientY - r.top) / (r.height || 1)`).
// Dashed/muted styling (`body.paste-mode .row.drag-over-into`/`.drop-line`,
// style.css) keeps it visually subordinate to `renderConfirmedPasteCue`'s
// solid indicator. Suppressed entirely when the hovered slot matches the
// already-confirmed one, so the dashed outline never paints on top of the
// solid one. `slot` is `undefined` when nothing classifiable is hovered (or
// armed-paste is inactive) — this clears down to nothing rather than
// falling back to the committed slot, unlike the old combined function,
// because `renderConfirmedPasteCue` now always owns that.
function renderHoverCue(snap: SessionSnapshot, slot: PasteSlot | undefined) {
  tree.querySelectorAll(".drag-over-into").forEach((el) => el.classList.remove("drag-over-into"));
  const dropLine = $("dropLine");
  const effectiveConfirmed: PasteSlot = snap.paste_slot ?? { After: snap.cursor };
  const sameAsConfirmed = slot && JSON.stringify(slot) === JSON.stringify(effectiveConfirmed);
  if (!slot || rawState !== "off" || sameAsConfirmed) {
    dropLine.style.display = "none";
    return;
  }
  // Same undrawn-root stand-in as the confirmed layer above: the first drawn
  // row's top band classifies as `After(root)`, and drawing it under the
  // hovered row (the old `?? row` fallback in `dnd.ts`) made "drop at the very
  // top" pixel-identical to "drop after the first node".
  const rootLine = documentEdgeLine(tree, slot);
  if (rootLine) {
    const wrap = $("treeWrap");
    const rr = rootLine.vRow.getBoundingClientRect();
    const wrr = wrap.getBoundingClientRect();
    const rootIndent = (rootLine.hRow.querySelector(".indent") as HTMLElement | null)?.offsetWidth ?? 0;
    dropLine.style.top = `${(rootLine.edge === "top" ? rr.top : rr.bottom) - wrr.top + wrap.scrollTop}px`;
    dropLine.style.left = `${rootIndent + 8}px`;
    dropLine.style.display = "block";
    return;
  }
  if ("Into" in slot) {
    dropLine.style.display = "none";
    tree
      .querySelector<HTMLElement>(`.row[data-path='${CSS.escape(JSON.stringify(slot.Into))}']`)
      ?.classList.add("drag-over-into");
    return;
  }
  const rowEl = tree.querySelector<HTMLElement>(
    `.row[data-path='${CSS.escape(JSON.stringify(slot.After))}']`,
  );
  if (!rowEl) {
    dropLine.style.display = "none";
    return;
  }
  const wrap = $("treeWrap");
  const r = rowEl.getBoundingClientRect();
  const wr = wrap.getBoundingClientRect();
  const indentW = (rowEl.querySelector(".indent") as HTMLElement | null)?.offsetWidth ?? 0;
  dropLine.style.top = `${r.bottom - wr.top + wrap.scrollTop}px`;
  dropLine.style.left = `${slotLineIndentPx(rowEl, indentW) + 8}px`;
  dropLine.style.display = "block";
}

// Wires mousemove -> the live hover preview above.
function onArmedPasteHover(ev: MouseEvent) {
  if (!snap || !session || (snap.clipboard_count ?? 0) === 0) return;
  const rowEl = (ev.target as HTMLElement).closest?.(".row") as HTMLElement | null;
  let slot: PasteSlot | undefined;
  if (rowEl?.dataset.path) {
    const path = JSON.parse(rowEl.dataset.path) as Path;
    const r = rowEl.getBoundingClientRect();
    const relY = (ev.clientY - r.top) / (r.height || 1);
    slot = session.pointerSlot(path, relY);
  }
  renderHoverCue(snap, slot);
}


// ---- render ----
function render() {
  if (!snap || !session) return;
  drainDiagIfEnabled(session);
  $("searchExact").setAttribute("aria-pressed", String(!!snap.filter_exact));
  fmtPill.textContent = snap.doc_format.toUpperCase();
  fmtPill.classList.toggle("toggleable", inSampleMode());
  fmtPill.title = inSampleMode() ? "Sample — click to switch format" : "document format";
  document.body.classList.toggle("dirty", VSHOST ? hostDirty : snap.is_dirty);
  document.body.classList.toggle("paste-mode", (snap.clipboard_count ?? 0) > 0);
  syncFab($("fab"), (snap.clipboard_count ?? 0) > 0, !!snap.clipboard_cut);
  titleEl.textContent = fileName ?? "confy";
  titleEl.title = fileName ?? ""; // full name on hover when the chip truncates
  if (TAURI_DESKTOP) {
    setWindowTitle(fileName ?? "confy", snap.doc_format, snap.is_dirty);
  }
  // Render notice (severity-driven)
  renderNotice(snap.notice);
  if (!snap.notice) {
    if (rawState === "write") {
      // Cue #3 (State legibility): appears only in write mode, so its
      // presence is itself part of the cue.
      statusEl.textContent = t("web.raw.write-hint");
    } else {
      // Idle schema hint — mirrors the TUI status line's dynamic behavior
      // (tooltip-like: appears while the cursor sits on a schema-constrained
      // node, clears the instant it moves off). Only surfaces when no notice
      // is showing.
      let statusText = schemaHintText(session.schemaHint(snap.cursor));
      if (snap.schema_status && snap.schema_status.violation_count > 0) {
        statusText = `${statusText} · ${tArgs("core.schema.count", [String(snap.schema_status.violation_count)])}`.trim();
      }
      statusEl.textContent = statusText;
    }
  }

  // Active type-filter indicator on the funnel button (same `.on` + dot
  // mechanism as the touch UI, driven by the shared snapshot flag).
  $("btnTypeFilter").classList.toggle("on", snap.type_filter_active);
  maybeEnterRawWrite();
  renderRawOrTree();
  renderConfirmedPasteCue(snap);
  renderHoverCue(snap, undefined);
  // R12: the crumbs row stays visible and live in both Raw states — it is
  // driven by the same `snap.cursor`/`children(path)` it already uses in
  // Tree, so no Raw-specific rendering is needed.
  renderCrumbs(crumbsEl, snap, {
    children: (p) => session!.children(p),
    jump: (p) => {
      send({ RevealPath: p });
      // Center the revealed row (dispatch is sync, so the tree is already
      // re-rendered); skipped when the filter kept the cursor put.
      if (snap && JSON.stringify(snap.cursor) === JSON.stringify(p)) {
        tree.querySelector(".row.cursor")?.scrollIntoView({ block: "center", behavior: "smooth" });
      }
      jumpSelectRawSpan(p);
    },
  });
  renderRawControls();
  focusInlineEdit();
  if (typeof snap.mode === "object" && "SchemaEnum" in snap.mode) focusSchemaEnumSelect();
  renderKindPickerPop();
  renderDetailPanel();
  renderTypeFilterPop();
  renderConvertDialog();
  renderActionMenu();
  renderAddPicker();
  renderOverlay();
  renderFooter();
  updateSaveLabel();
  if (snap.external_edit) {
    const kind = snap.external_edit.kind;
    const path = kind.Value.path;
    if (path.length > 0) openExternalEdit(snap.external_edit);
  }
  if (snap.convert_write) {
    if (VSHOST) {
      const [outPath, outText] = snap.convert_write;
      post({
        type: "convert-save",
        suggestedName: outPath.split("/").pop() || outPath,
        text: outText,
      });
    } else {
      void doConvertWrite(io, snap.convert_write[0], snap.convert_write[1]);
    }
  }
  if (snap.schema_fetch_request && schemaFetchFor !== session) {
    const asked = session!;
    schemaFetchFor = asked;
    void resolveSchemaFetchRequest(io, asked, snap.schema_fetch_request, fileHandle?.path ?? null, () => session === asked).then(
      (next) => {
        if (!next) return;
        schemaFetchFor = null;
        snap = next;
        if (snap.schema_status?.load_error) {
          snap = session!.dispatch({
            SetHostNotice: {
              key: "web.host.schema.load-error",
              args: [snap.schema_status.load_error],
              source: "host-web",
            },
          });
        }
        render();
      },
    );
  }
  if (snap.quit) {
    setStatus("", "quit (reload to reopen)");
  }
}

function updateSaveLabel() {
  // ⌘S is the instant in-place path; the tooltip advertises what that fast
  // key actually does (the button itself opens the Save / Save As menu).
  const inPlace = fileHandle
    ? "⌘S saves in place"
    : FS_AVAILABLE
      ? "⌘S = Save as…"
      : "⌘S = download";
  saveBtn.title = `Save  (${inPlace})`;
}

function getEdit() {
  return typeof snap!.mode === "object" && "Edit" in snap!.mode
    ? snap!.mode.Edit
    : null;
}


// The detail aside (design slide-in panel) mirrors the `Detail` mode. While open
// it shows the shared editable node panel (`web/panel.ts`, identical to the touch
// UI's edit sheet) for the current cursor row, re-rendered from each snapshot so
// it always tracks the selection. Falls back to the static `detail_text` only
// when there is no cursor row (e.g. an empty document).
function renderDetailPanel() {
  const panel = $("detail");
  const tag = modeTag(snap!.mode);
  // A confirmation prompt (e.g. a panel value edit changing the type) floats
  // above whatever is open — leave the panel exactly as it is; the session
  // returns to Detail when the prompt resolves.
  if (tag === "Prompt") return;
  if (tag !== "Detail") {
    panel.classList.remove("open");
    return;
  }
  const body = $("detailBody");
  const cursorRow = snap!.rows.find((r) => r.is_cursor);
  if (!cursorRow) {
    body.innerHTML = `<pre class="mono">${escapeHtml(snap!.detail_text ?? "")}</pre>`;
  } else {
    const hint = session!.schemaHint(cursorRow.path);
    const info = session!.schemaInfo(cursorRow.path);
    const schemaEnum =
      typeof snap!.mode === "object" && "SchemaEnum" in snap!.mode ? snap!.mode.SchemaEnum : undefined;
    body.innerHTML = panelHTML(cursorRow, parentIsInline(cursorRow.path), hint, schemaEnum, info, snap!.cursor_blank_after);
    wirePanel(
      body,
      cursorRow,
      panelSend,
      (path, text, delta) => session!.nudgeRepr(path, text, delta),
      openKindForRow,
      (msg) => setStatus("", msg),
      undefined,
      schemaEnum,
    );
  }
  panel.classList.add("open");
}

// `send` variant for the shared panel: dispatch, re-render, and return the new
// snapshot so `wirePanel` can read `snapshot.notice`. The global `send` returns
// void (other call sites depend on that), so this is a thin local adapter.
function panelSend(i: Intent): SessionSnapshot {
  snap = session!.dispatch(i);
  render();
  return snap;
}

// Open the desktop kind-switch popover for the panel's row, anchored at its Kind
// button (captured before `SetCursor` re-renders the panel and detaches it).
function openKindForRow(row: ViewRow) {
  const btn = $("detailBody").querySelector<HTMLElement>("[data-act=kindswitch]");
  const r = btn?.getBoundingClientRect();
  panelSend({ SetCursor: row.path });
  openKindMenuAt(
    row.path,
    r ? r.left : window.innerWidth - 240,
    r ? r.bottom + 4 : 120,
  );
}

// The `#overlay` keyboard fallback now serves only Help, Prompt, and the `K`
// kind-switch modes — `Mode::KindSwitch` and, for a TOML datetime, the
// `from_kind_switch` SchemaEnum standing in for it (ADR 0012). The latter only
// when the *keyboard* opened it: a badge click anchors it in the `#kindMenu`
// popover instead (`kindPickerAnchor`), exactly as a notation list does.
// Filter → native search box; TypeFilter → `#tfPop` popover;
// Convert → `#convDlg` dialog (all rendered by their own functions below).
function renderOverlay() {
  const m = snap!.mode;
  const tag = modeTag(m);
  const kindPicker = kindPickerAnchor === null ? kindPickerState() : null;
  if (tag === "Help" || tag === "Prompt" || tag === "KindSwitch" || kindPicker) {
    overlay.classList.remove("hidden");
    overlayScrim.classList.remove("hidden");
  } else {
    overlay.classList.add("hidden");
    overlayScrim.classList.add("hidden");
    return;
  }
  if (tag === "Help") {
    const activeTab = (m as { Help: { tab: "Help" | "About" } }).Help.tab;
    // helpBodyHTML output is pre-escaped HTML (key spans) — insert raw.
    const body = helpBodyHTML(activeTab, snap!.doc_format, session!.aboutText(), VSHOST ? "vscode" : "web");
    overlay.innerHTML =
      `<div class="overlay-head"><div class="help-tabs">` +
      `<button class="opt tab-btn${activeTab === "Help" ? " sel" : ""}" data-tab="Help">${t("web.help.tab.help")}</button>` +
      `<button class="opt tab-btn${activeTab === "About" ? " sel" : ""}" data-tab="About">${t("web.help.tab.about")}</button>` +
      `</div><button class="overlay-close" title="${t("web.common.close")}"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M6 6l12 12M18 6 6 18"/></svg></button></div>` +
      `<div class="help-body">${body}</div>`;
    overlay.querySelectorAll<HTMLElement>("[data-tab]").forEach((btn) => {
      btn.addEventListener("click", () => {
        if (btn.dataset.tab !== activeTab) send("ToggleHelpTab");
      });
    });
    overlay.querySelector<HTMLElement>(".overlay-close")!.addEventListener("click", () => send("Escape"));
    // Move focus onto the panel so native scroll/text-select/copy (arrows,
    // shift-select, Ctrl/Cmd-C) act on the Help/About body instead of the
    // tree behind it; onKey's Help branch also stops list shortcuts firing.
    overlay.focus();
  } else if (tag === "Prompt") {
    const { kind, question } = (m as { Prompt: { kind: PromptView; question: string } }).Prompt;
    overlay.innerHTML =
      `<h3>${escapeHtml(question)}</h3>` +
      promptButtonsHTML(kind);
  } else if (tag === "KindSwitch" || kindPicker) {
    // One list body for both: a notation switch (`Mode::KindSwitch`) and a
    // datetime type switch (the `from_kind_switch` picker). `.kind-label` is
    // what makes core's padded `"<name>  <sample>"` labels actually line up in
    // HTML, which collapses runs of spaces everywhere else.
    const list =
      typeof m === "object" && "KindSwitch" in m
        ? { cursor: m.KindSwitch.cursor, options: m.KindSwitch.options.map((o) => o.label) }
        : { cursor: kindPicker!.cursor, options: kindPicker!.options };
    overlay.innerHTML =
      `<h3>Kind</h3>` +
      list.options
        .map(
          (label, i) =>
            `<div class="opt${i === list.cursor ? " sel" : ""}"><span class="kind-label">${escapeHtml(label)}</span></div>`,
        )
        .join("");
  }
}

// The `f` type-filter facet grid as a native popover (`#tfPop`/`#tfInner`). The
// grid HTML + per-cell wiring is shared with the touch UI (`typefilter.ts`);
// this keeps the popover open/placement logic. The popover stays open across
// re-renders while `Mode::TypeFilter` is active; the keyboard path (onKey) still
// drives the same mode for accessibility.
function renderTypeFilterPop() {
  const pop = $("tfPop");
  if (modeTag(snap!.mode) !== "TypeFilter") {
    pop.classList.remove("open");
    return;
  }
  const grid = (snap!.mode as { TypeFilter: TypeFilterView }).TypeFilter;
  const inner = $("tfInner");
  inner.innerHTML = typeFilterHTML(grid);
  wireTypeFilter(inner, grid, { send });
  if (!pop.classList.contains("open")) {
    const r = $("btnTypeFilter").getBoundingClientRect();
    pop.style.left = `${Math.max(6, Math.min(r.left, window.innerWidth - 260))}px`;
    pop.style.top = `${r.bottom + 4}px`;
    pop.classList.add("open");
  }
}

// PageUp/PageDown step, in nav-row units. `#tfPop` is a CSS-scrollable
// popover (`max-height: 72vh; overflow-y: auto`), so instead of measuring
// pixel row heights (fragile across wrapped `.tf-grid` flex rows, zoom,
// fonts), use the visible/total scroll ratio: a fully-visible panel pages by
// its whole row count (matching a tall TUI terminal); a clipped one pages by
// roughly the fraction currently on screen.
function typeFilterPageStep(grid: TypeFilterView): number {
  const total = navRowCount(grid);
  const pop = document.getElementById("tfPop");
  if (!pop || total === 0) return 1;
  const ratio = pop.scrollHeight > 0 ? pop.clientHeight / pop.scrollHeight : 1;
  return Math.max(1, Math.min(total, Math.round(ratio * total)));
}

// The convert flow as a native `<dialog>`: a format `<select>`, an output-path
// `<input>`, and a warnings list. Open while `Mode::Convert`, closed otherwise.
// Format/path edits dispatch `SetConvertFormat`/`SetConvertPath`; the action
// button runs `ConvertRun` (or `ConvertConfirm` once warnings are shown).
function renderConvertDialog() {
  const surface = convSurface();
  if (modeTag(snap!.mode) !== "Convert") {
    if (surface.isOpen()) surface.close();
    return;
  }
  const cv = (snap!.mode as { Convert: ConvertView }).Convert;
  renderConvertDialogShared(convRefs(), cv, snap!);
}

// The native convert `<dialog>` wrapped as a `ConvertSurface` (desktop hosts the
// shared form in a native modal dialog; touch uses a bottom sheet instead).
function convSurface(): ConvertSurface {
  const dlg = $<HTMLDialogElement>("convDlg");
  return {
    isOpen: () => dlg.open,
    open: () => {
      dlg.showModal();
      // showModal() auto-focuses the first focusable control (the Format
      // select) by default; move focus to Cancel instead so opening the
      // dialog doesn't yank focus into a form field.
      $("convCancel").focus();
    },
    close: () => dlg.close(),
    onCancel: (cb) =>
      dlg.addEventListener("cancel", (e) => {
        e.preventDefault();
        cb();
      }),
  };
}

// The convert form's five children plus the dialog-backed surface, bundled as
// the refs the shared convert-dialog module operates on.
function convRefs(): ConvertRefs {
  return {
    surface: convSurface(),
    fmt: $<HTMLSelectElement>("convFmt"),
    path: $<HTMLInputElement>("convPath"),
    warns: $("convWarns"),
    run: $("convRun"),
    cancel: $("convCancel"),
  };
}

function renderFooter() {
  // Badges stay visible (design resting state); only text + `on` accent change.
  const n = snap!.rows.filter((r) => r.selected).length;
  selBadge.textContent = n === 0 ? t("web.badge.noneSelected") : tArgs("web.badge.nSelected", [String(n)]);
  selBadge.classList.toggle("on", n > 0);
  const cc = snap!.clipboard_count ?? 0;
  clipBadge.textContent = tArgs("web.badge.clipboard", [String(cc)]);
  clipBadge.classList.toggle("on", cc > 0);
}

// ---- keyboard → Intent (mirrors tui/keys.rs) ----
// Pure mode/key resolution lives in `key-intent.ts` (Task 8, see
// docs/plan/2026-08-11-web-code-audit-remediation-plan.md); this
// wrapper keeps every side effect: the modal-open guards, `ev.preventDefault()`,
// and the handful of branches that are more than a single `Intent` dispatch.
function onKey(ev: KeyboardEvent) {
  if (!session || !snap) return;
  if (!document.getElementById("ext-modal")!.classList.contains("hidden")) return;
  if (!document.getElementById("url-modal")!.classList.contains("hidden")) return;
  if (!document.getElementById("confirm-modal")!.classList.contains("hidden")) return;

  const result = resolveKeyIntent(
    snap.mode,
    ev.key,
    { ctrl: ev.ctrlKey || ev.metaKey, shift: ev.shiftKey },
    rawState !== "off",
    VSHOST,
  );
  if (!result) return;

  switch (result.kind) {
    case "intent":
      if (result.preventDefault) ev.preventDefault();
      if (result.intent === "OpenActionMenu") return openActionMenuFromKeyboard();
      // The Action menu's own whole-file item takes the same stale-tree gate
      // the band's control does (the keyboard commits by cursor, so the id has
      // to be read off the live mode here).
      if (result.intent === "ActionMenuCommit" && actionMenuCursorIsEditDocument() && editDocumentBlocked()) {
        return;
      }
      return send(result.intent);
    case "nav":
      if (result.preventDefault) ev.preventDefault();
      return navSelect(result.intent);
    case "typefilter-page": {
      ev.preventDefault();
      const mode = snap.mode;
      if (typeof mode !== "object" || !("TypeFilter" in mode)) return;
      return send({ TypeFilterMove: [result.dir * typeFilterPageStep(mode.TypeFilter), 0] });
    }
    case "tree-page": {
      ev.preventDefault();
      const step = treePageStep(snap.rows.length, $("treeWrap").clientHeight, tree.scrollHeight);
      return navSelect(result.dir < 0 ? { PageUp: step } : { PageDown: step });
    }
    case "native":
      if (result.preventDefault) ev.preventDefault();
      switch (result.action) {
        case "focus-search": return void $("search").focus();
        case "undo": return uiUndo();
        case "redo": return uiRedo();
        // VS Code host: ⇧⌘S/Ctrl-Shift-S is claimed by the workbench's own
        // Save-As keybinding before this handler ever sees it (proven in
        // testing — the built-in Save As fired instead of this branch), so
        // the shortcut is rebound to confy.saveAsConvert in package.json's
        // `contributes.keybindings` instead of intercepted here.
        case "save": return void doSave();
        case "open": return void doOpen();
        case "toggle-branches": return toggleSelectedBranches();
        case "save-convert": return void runSaveConvertShared(snap!, { send, doSaveAsCopy: saveCopy });
      }
  }
}

function send(i: Intent) {
  if (!session) return;
  const preClip = snap?.clipboard_count ?? 0;
  snap = session.dispatch(i);
  // A paste that just landed (direct `v`/menu `Paste`, or a collision prompt
  // resolved via `PromptKey`) consumed an armed clipboard and dropped its
  // nodes contiguously at `snap.cursor` within its parent (mirrors
  // `do_paste`'s own landing-slot arithmetic, `clipboard.rs`) — select them
  // so the just-pasted set stays visibly highlighted. Deliberately a real
  // `SetSelection`, not a parallel flag: desktop's `navSelect`/`focusRow`
  // (below/above) already collapse `Selection` onto the cursor on the very
  // next plain nav or click, so this never outlives the gesture that
  // follows — unlike the `e6f4965`/`27f1b50` bug, where core-side
  // `Selection` survived cursor-only arrow-key movement with no such
  // compensator (TUI has none either, which is why this stays desktop-only,
  // client-side, and untouched at the core/`do_paste` level).
  if (preClip > 0 && !(snap.clipboard_count ?? 0) && snap.notice?.severity !== "error" && snap.mode === "Normal") {
    const parent = snap.cursor.slice(0, -1);
    const siblings = session.children(parent).map((c) => c.path);
    const idx = siblings.findIndex((p) => JSON.stringify(p) === JSON.stringify(snap!.cursor));
    if (idx >= 0) {
      const pasted = siblings.slice(idx, idx + preClip);
      snap = session.dispatch({ SetSelection: { paths: pasted } });
    }
  }
  if (!isBatching()) {
    render();
    notifyHost();
  }
}

// ---- VS Code host bridge (no-op unless VSHOST) ----
// M1.5: VS Code's TextDocument is the single source of truth. The Session is
// a view: user mutations post `edit {serialize()}`; every document change the
// webview doesn't already hold comes back as `text-changed` and reloads the
// Session (expansion + cursor restored by path).
let hostInitiated = false; // reloading from host text — don't echo it back
let lastNotifyText: string | null = null;
// The text the host and this webview last agreed on, exactly as it crossed the
// channel (`serialize()` need not reproduce it) — the `base` of the next `edit`.
let hostText = "";
// (hostDirty / staleTree are declared up near `const VSHOST` — render() reads
// hostDirty and sits above this block in module-scope order.)

function hostDispatch(i: Intent) {
  hostInitiated = true;
  try {
    send(i);
  } finally {
    hostInitiated = false;
  }
}

// Called after every render outside a batch (and once per batch): posts `edit`
// whenever the serialized text actually moved. Navigation-only intents change
// nothing and post nothing.
function notifyHost() {
  if (!VSHOST || !session || !snap) return;
  // Edit-mode gating (plan Decisions #2): defer while an inline edit is in
  // flight — BEFORE lastNotifyText moves, so an add→Esc rollback that lands
  // back on lastNotifyText posts nothing at all, and a commit posts one edit.
  if (typeof snap.mode === "object" && "Edit" in snap.mode) return;
  const text = session.serialize();
  if (text === lastNotifyText) return;
  lastNotifyText = text;
  if (hostInitiated || staleTree) return;
  hostDirty = true;
  document.body.classList.toggle("dirty", true);
  post({ type: "edit", base: hostText, text });
  hostText = text;
}

// Expansion + cursor survive a text-changed reload by path. A branch row is
// expanded iff its successor row is deeper (ViewRow carries no expanded flag).
function isExpandedRow(rows: ViewRow[], i: number): boolean {
  return rows[i].is_branch && i + 1 < rows.length && rows[i + 1].depth > rows[i].depth;
}

function captureTreeState(): { expanded: Path[]; cursor: Path } | null {
  if (!snap) return null;
  const expanded = snap.rows.filter((_, i) => isExpandedRow(snap!.rows, i)).map((r) => r.path);
  return { expanded, cursor: snap.cursor };
}

function restoreTreeState(saved: { expanded: Path[]; cursor: Path } | null) {
  if (!saved || !session || !snap) return;
  // Parents precede children in row order, so expanding in order always finds
  // the child row once its parent is open. dispatch() directly (not send) —
  // no notifyHost churn for view-only changes.
  for (const p of saved.expanded) {
    const rows = snap.rows;
    const key = JSON.stringify(p);
    const i = rows.findIndex((r) => JSON.stringify(r.path) === key);
    if (i >= 0 && !isExpandedRow(rows, i)) {
      snap = session.dispatch({ SetCursor: p });
      snap = session.dispatch("ToggleExpand");
    }
  }
  if (rowAt(saved.cursor)) snap = session.dispatch({ SetCursor: saved.cursor });
  render();
}

// A `text-changed` reload swaps in a brand-new Session, so core's pending
// whole-file edit (and the empty-path lock it holds) is gone — while the host
// is still sitting in Raw write mode with the user's buffer. Without this, an
// Escape would no-op on the new Session and an Apply would silently overwrite
// the newer side-by-side text using a baseline from the old one. Re-arm the
// pending edit and re-seed the baseline to the reloaded text (keeping the
// user's typing, which is the one thing the reload must not throw away), then
// say so: the buffer is now dirty *relative to newer text*.
function rearmRawWriteAfterReload() {
  if (rawState !== "write" || !session) return;
  hostDispatch("BeginEditDocument");
  rawWriteBaseline = session.serialize();
  setStatus("", t("web.raw.host-changed"));
}

// Reload the Session from host-provided text (init dirty carry / text-changed).
function reloadFromHost(text: string, format: ConfigFormat, name: string | null) {
  const saved = captureTreeState();
  const search = $<HTMLInputElement>("search").value;
  const exact = snap?.filter_exact;
  const before = session;
  hostInitiated = true;
  try {
    openText(text, format, null, name);
    // openText dispatches directly (not via send), so no notification fires on
    // its own — run notifyHost explicitly to prime lastNotifyText with this text.
    notifyHost();
  } finally {
    hostInitiated = false;
  }
  if (session !== before) {
    hostText = text;
    staleTree = false;
    restoreTreeState(saved);
    if (search) {
      // Same document, newer text: the search the user has on screen stays.
      setSearchText(search);
      if (exact !== snap?.filter_exact) hostDispatch("ToggleFilterMatch");
      hostDispatch({ SetFilter: search });
    }
    rearmRawWriteAfterReload();
  } else {
    // Parse failed: replaceSession left the old session in place. Freeze it —
    // see staleTree above. Status carries the reason (replaceSession already
    // wrote the parse error via its err callback; append the pause notice).
    staleTree = true;
    setStatus("", t("web.vscode.staleTree"));
  }
  // Visual cue while stale (grilling Q3): the tree dims but stays browsable.
  document.body.classList.toggle("stale-tree", staleTree);
}

function handleHostMsg(msg: HostToWebview) {
  switch (msg.type) {
    case "init": {
      // VS Code's display language and theme mode are authoritative in this
      // host (both persisted host-side via globalState). Apply theme before
      // openText/render so the first paint uses the right palette.
      trackVsCodeTheme(msg.theme);
      setLang(msg.lang === "zh-TW" ? "zh-TW" : "en");
      hostDirty = msg.dirty;
      hostInitiated = true;
      try {
        openText(msg.text, msg.format, null, msg.name);
        hostText = msg.text;
        notifyHost();
      } finally {
        hostInitiated = false;
      }
      // openText leaves `session` untouched on a parse failure — surface it to
      // the host so it can offer the plain text editor instead.
      if (!session) {
        post({ type: "parse-error", message: errorEl.textContent || "parse failed" });
      }
      break;
    }
    case "text-changed":
      hostDirty = msg.dirty;
      reloadFromHost(msg.text, formatFromName(fileName ?? "config.toml"), fileName);
      break;
    case "saved":
      hostDirty = false;
      // Session may be stale (see staleTree) — the class toggle below still
      // runs via render(); marking the session clean is safe either way.
      hostDispatch("Save");
      break;
    case "exec":
      if (!session) break;
      if (msg.action === "save-as") {
        if (!staleTree) openSaveAs(); // guarded per spec: a stale tree can't be saved/converted
      } else if (msg.action === "help") {
        send("EnterHelp"); // always lands on the Help tab
      } else if (msg.action === "about") {
        send("EnterHelp"); // always lands on Help; flip to About
        send("ToggleHelpTab");
      }
      break;
    case "set-lang":
      chooseLang(msg.lang);
      break;
    case "set-theme":
      trackVsCodeTheme(msg.theme);
      break;
  }
}

// Path-keyed lookup into the current snapshot's rows, rebuilt lazily when the
// snapshot changes (replaces the O(rows) `find` + JSON.stringify per candidate
// that several hot paths — wheel, bool toggle, menus — used to run).
let rowMap: Map<string, ViewRow> | null = null;
let rowMapSnap: SessionSnapshot | null = null;
function rowAt(path: Path): ViewRow | undefined {
  if (!snap) return undefined;
  if (rowMapSnap !== snap || !rowMap) {
    rowMap = new Map(snap.rows.map((r) => [JSON.stringify(r.path), r]));
    rowMapSnap = snap;
  }
  return rowMap.get(JSON.stringify(path));
}

// With a multi-selection, Enter toggles every selected branch (each independently,
// like the per-row caret); a single/zero selection keeps the plain cursor toggle.
function toggleSelectedBranches() {
  const branches = snap?.rows.filter((r) => r.selected && r.is_branch) ?? [];
  if (branches.length <= 1) return send("ToggleExpand");
  const keep = snap!.rows.filter((r) => r.selected).map((r) => r.path);
  for (const r of branches) {
    send({ SetCursor: r.path });
    send("ToggleExpand");
  }
  send({ SetSelection: { paths: keep } }); // restore the multi-selection
}

// Plain cursor navigation that also collapses the selection onto the new cursor
// row, so the selected highlight (and what d/c/x act on) never decouples from
// the cursor bar. Skipped in paste mode, where arrows move the insertion slot
// and the selection is frozen.
function navSelect(i: Intent) {
  send(i);
  if (snap && (snap.clipboard_count ?? 0) > 0) {
    // Paste mode: the arrows move the insertion slot, not the cursor. Core
    // emits the slots in screen order now (ADR 0013 D5), so an upward step
    // reaches the document *top* — no host-side correction.
    return;
  }
  if (snap) {
    send({ SetSelection: { paths: [snap!.cursor] } });
  }
}

// ---- external-edit async handshake (§8.2) ----
function openExternalEdit(ext: { initial: string; kind: unknown }) {
  const modal = $("ext-modal");
  const txt = $("ext-text") as HTMLTextAreaElement;
  // Every render lands here while the edit is pending; refilling an open
  // pop-up would wipe what the user typed since.
  if (!modal.classList.contains("hidden")) return;
  txt.value = ext.initial;
  modal.classList.remove("hidden");
  txt.focus();
  // One kind since the Block switchover: the buffer is the node's own
  // document text whatever the node is (a Comment included).
  const kind = ext.kind as { Value: { path: unknown } };
  const path = kind.Value.path as unknown;
  const confirm = $("ext-confirm");
  const cancel = $("ext-cancel");
  const close = () => {
    modal.classList.add("hidden");
    confirm.onclick = null;
    cancel.onclick = null;
    txt.onkeydown = null;
  };
  confirm.onclick = () => {
    // The Block route (BEHAVIOR_MATRIX §6.3): a rejected buffer must not cost
    // the user their typing, so the pop-up stays open holding their text and
    // the error arrives as a notice — the TUI's `$EDITOR` re-spawn, expressed
    // in the surface this host has. Success is read off `doc_revision`, the
    // same signal `applyRawEdit` uses and for the same reason (F4: a
    // rejection can surface at any severity, so the notice cannot be the
    // test).
    const before = snap?.doc_revision;
    send({ ApplyBlockText: { path: path as never, text: txt.value } });
    if (!!snap && snap.doc_revision !== before) close();
    else txt.focus();
  };
  const doCancel = () => {
    close();
    send("Escape"); // peel the pending edit
  };
  cancel.onclick = doCancel;
  // Esc cancels/closes the modal (Enter stays free for newlines in the editor).
  txt.onkeydown = (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      doCancel();
    }
  };
}

// ---- save / open / download ----
// Instant Save: in-place write to an open handle, or a first Save-As if none
// yet. Shared with touch/app.ts (host-io.ts's `doQuickSave`) so the two hosts
// can't drift; the toolbar Save button and ⌘S both call this — the separate
// "Save / Convert…" panel (`openSaveConvert`) is the explicit destination/
// format-picking flow.
function doSave(): Promise<void> {
  if (!flushRawEdit()) return Promise.resolve();
  // VS Code host: saving is the workbench's job (dirty tracking + save-ok
  // ack); the webview only requests it.
  if (VSHOST) {
    post({ type: "request-save" });
    return Promise.resolve();
  }
  return doQuickSave(io);
}

// The "Save / Convert…" panel works on the document, so it flushes Raw too.
function openSaveAs() {
  if (flushRawEdit()) openSaveConvert(io);
}

// Undo/redo single-owner rule (spec §Undo): in the VS Code host these forward
// to the workbench so its edit stack stays the sole entry point; the Session
// executes them only via the host's undo/redo callback messages.
//
// While a document buffer is open they mean the *buffer's* history instead
// (`rawBufferHistory`): core refuses `Undo`/`Redo` then (R24), so the
// affordance used to answer with a lock notice rather than the undo the user
// asked for. Every entry point — these two buttons, the ⋯ overflow rows and
// Tauri's native Edit menu — comes through here.
function uiUndo() {
  if (rawBufferHistory("undo")) return;
  if (snap && (snap.clipboard_count ?? 0) > 0) {
    send({ SetHostNotice: { key: "core.clipboard.action-locked", args: [], source: "host-web" } });
    return;
  }
  if (VSHOST) post({ type: "request-undo" });
  else send("Undo");
}
function uiRedo() {
  if (rawBufferHistory("redo")) return;
  if (snap && (snap.clipboard_count ?? 0) > 0) {
    send({ SetHostNotice: { key: "core.clipboard.action-locked", args: [], source: "host-web" } });
    return;
  }
  if (VSHOST) post({ type: "request-redo" });
  else send("Redo");
}

// Same-format "save a copy" out of the Save/Convert panel. VS Code host: the
// destination pick is the host's save dialog, same as a convert output.
function saveCopy(path: string) {
  if (VSHOST) {
    const text = session?.serialize();
    if (text == null) return;
    send("ExitConvert");
    post({ type: "convert-save", suggestedName: path.split("/").pop() || path, text });
    return;
  }
  void doSaveAsCopy(io, path);
}

// Open: the FS Access API picker where available (keeps a handle for in-place
// save), else a native `<input type=file>` — file reading works in every
// browser, so the paste modal is no longer needed.
async function doOpen() {
  if (VSHOST) return; // tab-bound document — opening is VS Code's job
  if (FS_AVAILABLE) {
    const opened = await pickOpenFile();
    if (!opened) return;
    const fmt = formatFromName(opened.name);
    if ((await replaceDocument(opened.text, fmt, opened.handle, opened.name)) && opened.path) {
      recentAdd(opened.path, opened.name);
      void rebuildMenu();
    }
    tree.focus();
    return;
  }
  openViaFileInput();
}

// Native file-picker fallback (no FS Access API): read the chosen file's text
// and name. No on-disk handle, so a later Save falls back to Save As / download.
function openViaFileInput() {
  const input = $<HTMLInputElement>("fileInput");
  input.value = ""; // allow re-opening the same file
  input.onchange = async () => {
    const file = input.files?.[0];
    if (!file) return;
    const text = await file.text();
    await replaceDocument(text, formatFromName(file.name), null, file.name);
    tree.focus();
  };
  input.click();
}

// Show the combined Open modal (local file browse + open from URL). Confirm/Esc
// are wired in bindGlobal, mirroring the paste-source load modal.
function openOpenModal() {
  const input = $<HTMLInputElement>("url-input");
  input.value = "";
  $("url-modal").classList.remove("hidden");
  // Focus the browse button, not the URL input/select — keeps focus inside the
  // modal (so Esc/Enter, wired on the modal element, still bubble correctly)
  // without landing the user in a text field ready to type.
  $("url-browse").focus();
}

// Menu > File > Open > Open from URL: same modal, but the caller already
// picked "URL" intent — land focus straight in the URL field.
function openUrlModal() {
  const input = $<HTMLInputElement>("url-input");
  input.value = "";
  $("url-modal").classList.remove("hidden");
  input.focus();
}

// Schema-driven hover tooltip (spec req 4, desktop-only — no hover on touch,
// see touch/render.ts which never applies this). Formatting itself lives in
// `schemaHintText` (panel.js) — shared with the idle status-line hint below
// and with touch's own status line.

// Lazy, on-demand — resolves the hint only for the cell actually hovered
// (not eagerly for the whole visible tree), mirroring the existing
// `kind_options`/`schemaHint` on-demand-per-path precedent. `mouseover`
// (not `mouseenter`) so one delegated listener on the tree wrap covers every
// row, matching `onTreeClick`'s delegation pattern.
function onTreeHover(ev: MouseEvent) {
  if (!session) return;
  const target = ev.target as HTMLElement;
  const cell = target.closest('[data-edit="val"], [data-kind]') as HTMLElement | null;
  if (!cell || cell.title) return;
  const rowEl = cell.closest(".row") as HTMLElement | null;
  const raw = rowEl?.dataset.path;
  if (raw === undefined) return;
  const path = JSON.parse(raw) as Path;
  const lines: string[] = [];
  // The badge's container label is an outline glyph (`{}`/`[]`), so the kind
  // word only exists here and in the detail panel.
  if (cell.matches("[data-kind]")) {
    const idx = Number(rowEl?.dataset.index);
    const r = Number.isNaN(idx) ? undefined : snap?.rows[idx];
    if (r) lines.push(r.badge_note ? `${kindWord(r)} · ${r.badge_note}` : kindWord(r));
  }
  const text = schemaHintText(session.schemaHint(path));
  if (text) lines.push(text);
  if (lines.length) cell.title = lines.join("\n");
}

// Pointer analogue of arrow-key `PasteSlot` stepping (ADR 0004 §1): while the
// clipboard is armed, a click positions the paste target precisely
// (`Into`/`After`) from the click's row + relative vertical position, instead
// of always falling back to the bare cursor (`After(cursor)`). Shared by
// `onTreeClick`'s plain row-body branch and `focusRow` (caret/kind-badge/
// edit-cell affordance clicks), so every click while armed narrows the target
// the same way.
function armedPasteTarget(path: Path, ev: MouseEvent): Intent {
  const rowEl = (ev.target as HTMLElement).closest(".row") as HTMLElement | null;
  if (rowEl && session) {
    const r = rowEl.getBoundingClientRect();
    const relY = (ev.clientY - r.top) / (r.height || 1);
    const slot = session.pointerSlot(path, relY);
    if (slot) return { SetPasteSlot: slot };
  }
  return { SetCursor: path };
}

// A click on any row affordance (caret, kind badge, ±, key/value edit) should
// leave the row visibly selected — not just cursored — same as a blank-area
// body click. Routes through the same `resolveClick` gesture resolution
// (plain replaces, ⇧ ranges, ⌘/Ctrl toggles) so the shift-range anchor stays
// consistent with whatever the user last clicked. Paste mode freezes the
// selection (core's `SetSelection` is a no-op there), so while armed these
// clicks position the paste target instead (`armedPasteTarget`).
function focusRow(path: Path, ev: MouseEvent) {
  if (!snap) return;
  if ((snap.clipboard_count ?? 0) > 0) return send(armedPasteTarget(path, ev));
  send({ SetSelection: { paths: resolveClick(snap, path, ev) } });
}

// ---- pointer: click routing for every row affordance ----
function onTreeClick(ev: MouseEvent) {
  if (!session || !snap) return;
  if (suppressClick) {
    suppressClick = false;
    return;
  }
  const target = ev.target as HTMLElement;
  // Clicks inside the live edit input are handled by the input itself.
  if (target.closest("[data-editing]")) return;
  const rowEl = target.closest(".row") as HTMLElement | null;
  if (!rowEl) {
    // Click on empty tree space (including the wrap's blank area below the
    // last row) clears the multi-select (cursor stays put) and any error banner.
    if (snap.rows.some((r) => r.selected)) send({ SetSelection: { paths: [] } });
    if (snap.notice?.severity === "error") {
      errorEl.textContent = "";
      errorEl.classList.add("hidden");
    }
    return;
  }
  const raw = rowEl.dataset.path;
  if (raw === undefined) return;
  const path = JSON.parse(raw) as Path;

  // A live kind picker (the datetime `Mode::SchemaEnum` in the popover) is
  // modal in core: it must be *cancelled*, not merely hidden, before this
  // click's own navigation/edit runs — otherwise the click acts inside the
  // picker's mode, and the deferred outside-click closer fires afterwards and
  // shuts whatever the click just opened. `#kindMenu`'s own toggle-shut case
  // is handled below, so exclude a second click on the *same* badge.
  if (kindPickerState() && kindMenuPath !== JSON.stringify(path)) closePops();

  // Kind badge → toggle the kind-conversion popover (second click on the same
  // badge closes it).
  const kindEl = target.closest("[data-kind]") as HTMLElement | null;
  if (kindEl) {
    if ((snap.clipboard_count ?? 0) > 0) {
      send({ SetHostNotice: { key: "core.clipboard.action-locked", args: [], source: "host-web" } });
      return;
    }
    const pathKey = JSON.stringify(path);
    if ($("kindMenu").classList.contains("open") && kindMenuPath === pathKey) {
      return closePops();
    }
    const r = kindEl.getBoundingClientRect(); // capture before the re-render
    focusRow(path, ev);
    return openKindMenuAt(path, r.left, r.bottom + 4);
  }
  // Caret → toggle expand without editing. `focusRow` arms the paste target
  // (not the cursor) while a clipboard is armed — `SetCursor` never disturbs
  // that (it's a separate field), and is otherwise a same-path no-op since a
  // plain click's `SetSelection` already follows the click here — so without
  // it, `ToggleExpand` (cursor-based) kept toggling the frozen clipboard
  // source instead of whatever branch was actually clicked.
  if (target.closest("[data-caret]")) {
    focusRow(path, ev);
    send({ SetCursor: path });
    return send("ToggleExpand");
  }
  // Editable cells: key → rename, value/comment-node → inline edit, trailing
  // comment → its own separate editor (web-native; the TUI bundles it with the
  // value, but the web edits it independently).
  const editEl = target.closest("[data-edit]") as HTMLElement | null;
  if (editEl) {
    if ((snap.clipboard_count ?? 0) > 0) {
      send({ SetHostNotice: { key: "core.clipboard.action-locked", args: [], source: "host-web" } });
      return;
    }
    if (editEl.dataset.edit === "note") {
      focusRow(path, ev);
      // `focusRow` re-rendered the tree, detaching `rowEl` — look up its
      // replacement so the trailing-comment input lands in the live DOM.
      return beginTrailingEdit(rowElByPath(path) ?? rowEl, path);
    }
    focusRow(path, ev);
    return send(editEl.dataset.edit === "key" ? "BeginRename" : "BeginEdit");
  }
  // In paste mode the clipboard freezes the selection, so a click can't
  // reselect — it positions the paste target (`Into`/`After`, from the
  // click's row-relative Y) instead, and the green `.drag-over-into`/
  // `#dropLine` cue makes it visible (ADR 0004 §1).
  if ((snap.clipboard_count ?? 0) > 0) {
    return send(armedPasteTarget(path, ev));
  }
  // Plain row-body click → selection gesture (plain / ⇧range / ⌘toggle). Core
  // moves the cursor to the focal path; expand stays on the caret (design).
  // Manual double-click detection: a second *plain* click on the same path's
  // empty area within 350ms opens the Detail panel for that row.
  // Native `dblclick` is unreliable here (the first click re-renders/scrolls the
  // row), so we time it ourselves — and only empty-space clicks reach this far.
  const key = JSON.stringify(path);
  const plain = !ev.shiftKey && !ev.ctrlKey && !ev.metaKey;
  if (plain && lastBodyClick && lastBodyClick.key === key && Date.now() - lastBodyClick.t < 350) {
    lastBodyClick = null;
    send({ SetCursor: path });
    // Double-click toggles the Detail panel (open if closed, close if open).
    send("ToggleDetail");
    return;
  }
  lastBodyClick = plain ? { key, t: Date.now() } : null;
  send({ SetSelection: { paths: resolveClick(snap, path, ev) } });
}
// Last plain empty-area body click (path + time) for manual double-click detect.
let lastBodyClick: { key: string; t: number } | null = null;


// Focus the live edit `<input>` (rendered by render.ts in Edit mode) and commit
// on Enter/blur via `CommitEdit`, cancel on Escape. Native text entry — the
// modal `EditChar` keyboard path is bypassed for the pointer UI.
function focusInlineEdit() {
  const edit = getEdit();
  if (!edit) return;
  const input = tree.querySelector("input[data-editing]") as HTMLInputElement | null;
  if (!input || document.activeElement === input) return;
  input.focus();
  const n = input.value.length;
  input.setSelectionRange(n, n);
  if (edit.field === "Value") {
    const row = snap?.rows.find(
      (r) => JSON.stringify(r.path) === JSON.stringify(snap!.cursor),
    );
    if (row && (row.scalar_type === "Integer" || row.scalar_type === "Float")) {
      wireValueNudgeWheel(input, snap!.cursor);
    }
  }
  // Grow with the typed text (render.ts seeded the initial width the same way).
  input.addEventListener("input", () => {
    input.style.width = editWidthCh(input.value);
  });
  let done = false;
  const finish = (commit: boolean) => {
    if (done) return;
    done = true;
    if (!commit) return send("EditCancel");
    if (edit.field === "Value") {
      // The value `<input>` holds the value only (the trailing comment is edited
      // in its own cell). Re-attach the unchanged comment so a value edit never
      // drops it — core bundles `value␠␠# comment` and re-splits on commit.
      const r = snap?.rows.find(
        (row) => JSON.stringify(row.path) === JSON.stringify(snap!.cursor),
      );
      const tc = edit.is_comment ? undefined : r?.trailing_comment;
      const value = tc ? `${input.value}  ${tc}` : input.value;
      send({ CommitEdit: { value, name: null } });
    } else send({ CommitEdit: { value: null, name: input.value } });
  };
  input.onkeydown = (e) => {
    e.stopPropagation(); // native typing; don't leak to the global key handler
    if (e.key === "Enter") {
      e.preventDefault();
      finish(true);
    } else if (e.key === "Escape") {
      e.preventDefault();
      finish(false);
    }
  };
  input.onblur = () => finish(true);
}

// While `input` (the tree's inline value editor) is focused, capture every
// wheel tick anywhere on the page — not just while the pointer sits over the
// input — and write the nudged text straight into the input via a stateless
// core query. No Intent is dispatched, no re-render happens, and the
// caret/focus are never disturbed; the value only lands in the document on
// the normal commit path (Enter/blur -> CommitEdit). Torn down on blur so a
// later wheel scrolls the page normally again.
function wireValueNudgeWheel(input: HTMLInputElement, path: Path): void {
  const onWheel = (e: WheelEvent) => {
    e.preventDefault();
    const delta = e.deltaY < 0 ? 1 : -1;
    const next = session!.nudgeRepr(path, input.value, delta);
    if (next === undefined) return;
    input.value = next;
    const n = input.value.length;
    input.setSelectionRange(n, n);
  };
  window.addEventListener("wheel", onWheel, { passive: false, capture: true });
  input.addEventListener(
    "blur",
    () => window.removeEventListener("wheel", onWheel, { capture: true }),
    { once: true },
  );
}

// Focus the schema-enum `<select>` (rendered by render.ts when snap.mode is the
// SchemaEnum variant) and commit on change via SchemaEnumMove/SchemaEnumCommit,
// cancel on Escape. Native picker — the constrained-value editor for enum/const
// schema hints (spec §3).
//
// Clicking a *different* row while this picker is open used to leave `Mode::
// SchemaEnum` pinned to the original path while the pointer-driven `SetCursor`/
// `SetSelection` click handler (`onTreeClick`) moved the tree cursor anyway —
// nothing gates pointer navigation the way `key-intent.ts` gates keyboard nav
// during this mode. Since `renderValue` draws the picker on whichever row is
// `is_cursor`, the select would visually "jump" onto the newly-clicked row and
// cover its real value (bug: schema-enum picker relocates onto next click).
// `blur` fires synchronously on mousedown, before that click's own handler
// runs, so cancelling here (mirroring Escape) beats the cursor move. A commit
// or an own Escape keypress already dispatches its own intent, so a plain
// click-away must be told apart from `blur`s the picker causes on itself —
// and it causes them constantly: every `SchemaEnumMove` (cursor-key or
// click-driven option change) re-renders *while still in* `Mode::SchemaEnum`,
// which re-runs this function and rebinds a fresh `<select>` — so the old one
// is removed from the DOM mid-`onchange`, and a still-in-flight
// `SchemaEnumCommit` right after does the same again when it leaves the mode
// entirely. Chromium fires `blur` synchronously on that removal (Firefox/
// Safari don't), so naively cancelling on every `blur` — or gating on the
// `snap.mode` read *at that instant* — both fire mid-flight, before the
// commit/rebind two lines later gets to finish, cancelling the type-change
// confirmation the moment it opens. Deferred via `queueMicrotask`, the check
// instead runs once every synchronous `send`/re-render this `blur` is part of
// has settled: only cancel when the mode is *still* `SchemaEnum` and no
// schema-enum select currently holds focus — i.e. this really was the last
// word (a genuine click/tab-away), not a mid-flight rebind or a commit that
// already moved the mode on.
function focusSchemaEnumSelect() {
  const select = tree.querySelector("select[data-schema-enum]") as HTMLSelectElement | null;
  if (!select) return;
  select.focus();
  select.onchange = () => {
    const idx = Number(select.value);
    const current = snap && typeof snap.mode === "object" && "SchemaEnum" in snap.mode ? snap.mode.SchemaEnum.cursor : 0;
    send({ SchemaEnumMove: idx - current });
    send("SchemaEnumCommit");
  };
  select.onkeydown = (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      send("Escape");
    }
  };
  select.onblur = () => {
    queueMicrotask(() => {
      const stillOpen = snap && typeof snap.mode === "object" && "SchemaEnum" in snap.mode;
      if (!stillOpen) return;
      const stillFocused = document.activeElement === tree.querySelector("select[data-schema-enum]");
      if (!stillFocused) send("Escape");
    });
  };
}

// The rendered `.row` element for a path (the menu reopens against a still-live
// DOM after `closePops`, so we look it up rather than threading the element).
function rowElByPath(path: Path): HTMLElement | null {
  const key = JSON.stringify(path);
  return (
    Array.from(tree.querySelectorAll<HTMLElement>(".row")).find(
      (el) => el.dataset.path === key,
    ) ?? null
  );
}

// Line-comment leader for the current document (TOML/YAML `#`, JSON/JSONC `//`).
function commentPrefix(): string {
  return snap?.doc_format === "Json" ? "//" : "#";
}

// Edit (or append, when the row has none yet) a node's **trailing** inline
// comment in its own small `<input>`, separate from the value cell. A transient
// web-local affordance: it lives in the DOM only until commit/cancel (no core
// edit-mode), so opening it issues no `send()` and survives until the user is
// done. Enter/blur → `SetTrailing` (empty clears); Escape restores via re-render.
function beginTrailingEdit(rowEl: HTMLElement, path: Path) {
  if (!snap) return;
  const row = snap.rows.find((r) => JSON.stringify(r.path) === JSON.stringify(path));
  const input = document.createElement("input");
  input.className = "cell-input mono comment-input";
  input.dataset.editing = "trailing";
  input.value = row?.trailing_comment ?? "";
  input.placeholder = `${commentPrefix()} comment`;
  // Open at the existing comment's own width and grow while typing (same
  // formula as render.ts's seeded editors; CSS min/max-width clamp).
  input.style.width = editWidthCh(input.value);
  input.addEventListener("input", () => {
    input.style.width = editWidthCh(input.value);
  });
  const note = rowEl.querySelector('[data-edit="note"]');
  const actions = rowEl.querySelector(".row-actions");
  if (note) note.replaceWith(input);
  else if (actions) rowEl.insertBefore(input, actions);
  else rowEl.appendChild(input);
  // render.ts's keyed diff skips a row whose HTML still matches its cached
  // `data-html` — this row was just mutated out of band, so drop the cache
  // or a later render (e.g. Escape's `render()` below) would see no change
  // and leave the injected `<input>` stuck in place instead of restoring it.
  delete rowEl.dataset.html;
  input.focus();
  const n = input.value.length;
  input.setSelectionRange(n, n);
  let done = false;
  const finish = (commit: boolean) => {
    if (done) return;
    done = true;
    if (!commit) return render(); // restore the original row DOM
    const text = input.value.trim();
    let comment: string | null;
    if (text === "") comment = null;
    else {
      const pfx = commentPrefix();
      comment = text.startsWith(pfx) ? text : `${pfx} ${text}`;
    }
    send({ SetTrailing: { path, comment } });
  };
  input.onkeydown = (e) => {
    e.stopPropagation(); // native typing; don't leak to the global key handler
    if (e.key === "Enter") {
      e.preventDefault();
      finish(true);
    } else if (e.key === "Escape") {
      e.preventDefault();
      finish(false);
    }
  };
  input.onblur = () => finish(true);
}

// ---- popovers: kind switch + context menu ----
// Only the click-driven menus live here; the type-filter `#tfPop` is mode-driven
// and managed solely by `renderTypeFilterPop`, so these never touch it (else the
// two would open/close together).
function clickMenus(): HTMLElement[] {
  return [$("kindMenu"), $("ctxMenu"), $("moreMenu"), $("langMenu"), $("saveMenu")];
}
// One shared outside-click closer; closing always removes it so listeners never
// accumulate (a stale one fires on the reopening click and flashes the menu shut
// — the "must click elsewhere first to reopen" bug).
let popCloser: ((e: MouseEvent) => void) | null = null;
// The path the kind menu is currently open for, so a second click on the same
// badge toggles it shut (rather than reopening).
let kindMenuPath: string | null = null;
// Anchor for a `from_kind_switch` SchemaEnum (the ADR 0012 datetime type list)
// that was opened by *clicking* the kind badge: those are kind options, so they
// belong in the `#kindMenu` popover, right where a notation list would have
// appeared. `null` means the mode was entered from the keyboard (`K`), which
// renders in the `#overlay` list — the same split the notation lists already
// have (click → popover, key → overlay).
let kindPickerAnchor: { path: Path; x: number; y: number } | null = null;
// Set while (re)opening that popover, so the `closePops()` inside `placePopAt`
// doesn't read its own open as a dismissal and cancel the mode.
let openingKindPicker = false;
function kindPickerState(): { options: string[]; cursor: number } | null {
  return snap && typeof snap.mode === "object" && "SchemaEnum" in snap.mode && snap.mode.SchemaEnum.from_kind_switch
    ? snap.mode.SchemaEnum
    : null;
}
function closePops() {
  // Dismissing the popover (outside click, another menu opening, …) must also
  // leave the mode it was displaying — otherwise the picker keeps swallowing
  // keys with nothing on screen.
  const cancelPicker = !openingKindPicker && kindPickerAnchor !== null && kindPickerState() !== null;
  for (const m of clickMenus()) m.classList.remove("open");
  kindMenuPath = null;
  kindPickerAnchor = null;
  if (popCloser) {
    document.removeEventListener("click", popCloser);
    popCloser = null;
  }
  if (cancelPicker) send("Escape");
}
function anyClickMenuOpen(): boolean {
  return clickMenus().some((m) => m.classList.contains("open"));
}
function placePopAt(pop: HTMLElement, x: number, y: number) {
  // Synchronously close any other click-menu and drop its stale closer *before*
  // opening, so the reopening click can't immediately re-close the new menu.
  closePops();
  pop.style.left = `${Math.max(6, Math.min(x, window.innerWidth - 220))}px`;
  // Reveal first so the menu has a measurable height, then clamp `top` so a menu
  // opened near the bottom of the viewport slides up to stay fully visible
  // rather than spilling below the fold.
  pop.style.top = "0px";
  pop.classList.add("open");
  const h = pop.offsetHeight;
  pop.style.top = `${Math.max(8, Math.min(y, window.innerHeight - h - 8))}px`;
  // Defer registering the outside-click closer so this very click doesn't trip it.
  setTimeout(() => {
    popCloser = (e: MouseEvent) => {
      if (!(e.target as HTMLElement).closest(".pop")) closePops();
    };
    document.addEventListener("click", popCloser);
  }, 0);
}

function openKindMenuAt(path: Path, x: number, y: number) {
  if (snap && (snap.clipboard_count ?? 0) > 0) {
    send({ SetHostNotice: { key: "core.clipboard.action-locked", args: [], source: "host-web" } });
    return;
  }
  const opts = session!.kindOptions(path);
  if (!opts.length) {
    // ADR 0012: a TOML datetime's four types are a *value* `Replace`, not a
    // notation switch, so they are deliberately absent from `kind_options` —
    // core's `open_kind_switch` diverts them to `Mode::SchemaEnum` instead.
    // Hand the decision to core rather than reporting "no options" here: it
    // opens the value picker when it can, and otherwise raises its own
    // `core.kind-switch.unsupported`. Anchoring first makes the render pass
    // draw that mode in *this* popover (`renderKindPickerPop`), so a datetime
    // badge click yields the same list box as every other kind badge click.
    kindPickerAnchor = { path, x, y };
    send("OpenKindSwitch");
    if (!kindPickerState()) kindPickerAnchor = null; // core declined
    return;
  }
  paintKindMenu(path, x, y, opts.map((o) => o.label), null, (i) => {
    closePops();
    send({ CommitKind: { path, target: opts[i].target } });
  });
}

// The one kind-option popover body — a notation switch (`kindOptions` →
// `CommitKind`) and the datetime type switch (the `from_kind_switch` SchemaEnum
// → `SchemaEnumMove`+`SchemaEnumCommit`) paint through here, so both get the
// `Convert kind` label, the disabled `Current: …` header, the separator, the
// `.kind-label` aligned columns, and — via `kindMenuPath` — the same
// interactions the badge click path already had: a second click on the same
// badge toggles it shut, a click anywhere else (another node included) closes
// it through `popCloser`. The datetime list used to hand-roll its own markup
// and skipped all of that.
//
// `cursor` is the highlighted index (the mode-driven list has one; a notation
// list is stateless and passes `null`).
function paintKindMenu(
  path: Path,
  x: number,
  y: number,
  labels: string[],
  cursor: number | null,
  onPick: (i: number) => void,
) {
  const menu = $("kindMenu");
  // Disabled "Current: …" header (design's `目前：…` row) so the popup shows the
  // node's present kind/notation before listing the alternatives.
  const key = JSON.stringify(path);
  const row = snap!.rows.find((r) => JSON.stringify(r.path) === key);
  const cur = row
    ? `<button class="menu-item" disabled><span class="ic">${IC_CARET}</span>Current: ${escapeHtml(currentKindLabel(row))}</button><div class="menu-sep"></div>`
    : "";
  menu.innerHTML =
    `<div class="menu-label">Convert kind</div>` +
    cur +
    labels
      .map(
        (label, i) =>
          `<button class="menu-item${i === cursor ? " sel" : ""}" data-i="${i}"><span class="ic">${IC_CARET}</span><span class="kind-label">${escapeHtml(label)}</span></button>`,
      )
      .join("");
  openingKindPicker = true;
  placePopAt(menu, x, y); // calls closePops() first, which clears kindMenuPath
  openingKindPicker = false;
  kindMenuPath = key;
  menu.querySelectorAll<HTMLElement>("[data-i]").forEach((b) => {
    const i = Number(b.dataset.i);
    b.onclick = () => onPick(i);
  });
}

// The `from_kind_switch` SchemaEnum (datetime type list) drawn in the kind
// popover, when the mode was entered by clicking the badge. Mode-driven, like
// touch's equivalent sheet: every `SchemaEnumMove` re-renders and rebuilds this
// list in place, so the highlight follows the cursor whether it moved by click
// or by arrow key.
function renderKindPickerPop() {
  const st = kindPickerState();
  if (!st) {
    // Mode left (commit / Escape / a prompt opening): drop the popover, and
    // clear the anchor first so `closePops` doesn't try to cancel a mode that
    // has already moved on.
    if (kindPickerAnchor) {
      kindPickerAnchor = null;
      closePops();
    }
    return;
  }
  if (!kindPickerAnchor) return; // keyboard entry — `renderOverlay` draws it
  const { path, x, y } = kindPickerAnchor;
  paintKindMenu(path, x, y, st.options, st.cursor, (i) => {
    // Commit uses whatever cursor index is current, so move first (same
    // two-step the inline `<select>` and touch's sheet use).
    send({ SchemaEnumMove: i - st.cursor });
    send("SchemaEnumCommit");
  });
  kindPickerAnchor = { path, x, y }; // `placePopAt`'s closePops() cleared it
}

// Whether the Action menu cursor currently sits on the whole-file item —
// the keyboard commit path's half of the `editDocumentBlocked` gate.
function actionMenuCursorIsEditDocument(): boolean {
  const mode = snap?.mode;
  const am = typeof mode === "object" && mode !== null && "ActionMenu" in mode ? mode.ActionMenu : null;
  return am?.items[am.cursor]?.id === "EditDocument";
}

function buildActionMenu(): HTMLElement {
  const mode = snap!.mode;
  const am = typeof mode === "object" && "ActionMenu" in mode ? mode.ActionMenu : null;
  const menu = $("ctxMenu");
  if (!am) {
    menu.innerHTML = "";
    return menu;
  }
  menu.innerHTML =
    `<div class="menu-label">${escapeHtml(am.target_label)}</div>` +
    am.items.map((it, i) => actionItemHTML(it, i, i === am.cursor)).join("");
  menu.querySelectorAll<HTMLElement>("[data-i]:not([disabled])").forEach((b) => {
    const i = Number(b.dataset.i);
    b.onclick = () => {
      closePops();
      if (am.items[i].id === "EditDocument" && editDocumentBlocked()) return;
      send({ ActionMenuPick: am.items[i].id });
    };
  });
  return menu;
}
function openActionMenuAt(x: number, y: number) {
  placePopAt(buildActionMenu(), x, y);
}
// Keep the popover in sync with core's `Mode` on every render: refreshes
// cursor highlight/labels while open (`ActionMenuMove` etc. never reposition
// or reopen it — position is set once, by whichever trigger opened it), and
// closes it if a keyboard path (Escape / Enter-commit) left `Mode::ActionMenu`
// without going through a click handler's own `closePops()`.
function renderActionMenu() {
  const open = typeof snap!.mode === "object" && "ActionMenu" in snap!.mode;
  if (!open) {
    if ($("ctxMenu").classList.contains("open")) closePops();
    return;
  }
  buildActionMenu();
}

// Mirrors `buildActionMenu`/`renderActionMenu` exactly (reuses `#ctxMenu` —
// the two modes never coexist, so there is no risk of the popup showing a
// stale mix of items). Unlike ActionMenu, every entry point (keyboard `a`,
// the Action menu's "Add child"/"Append sibling", the touch FAB chain)
// reaches `Mode::AddPicker` through a plain intent dispatch with no
// dedicated "open" call site (`docs` decision: no per-host special-casing),
// so `renderAddPicker` itself detects the not-yet-open transition and
// positions the popup near the cursor row — the one place this diverges
// from the `renderActionMenu` template.
function buildAddPicker(): HTMLElement {
  const mode = snap!.mode;
  const ap = typeof mode === "object" && "AddPicker" in mode ? mode.AddPicker : null;
  const menu = $("ctxMenu");
  if (!ap) {
    menu.innerHTML = "";
    return menu;
  }
  menu.innerHTML =
    `<div class="menu-label">${escapeHtml(t("core.add.picker.title"))}</div>` +
    ap.options.map((o, i) => addPickerItemHTML(o.label, i, i === ap.cursor)).join("");
  menu.querySelectorAll<HTMLElement>("[data-i]").forEach((b) => {
    const i = Number(b.dataset.i);
    b.onclick = () => {
      closePops();
      send({ AddPickerPick: i });
    };
  });
  return menu;
}
function renderAddPicker() {
  const open = typeof snap!.mode === "object" && "AddPicker" in snap!.mode;
  if (!open) {
    if ($("ctxMenu").classList.contains("open")) closePops();
    return;
  }
  const menu = buildAddPicker();
  if (!menu.classList.contains("open")) {
    const cur = tree.querySelector(".row.cursor") as HTMLElement | null;
    const r = cur ? cur.getBoundingClientRect() : $("fab").getBoundingClientRect();
    placePopAt(menu, r.left, r.bottom + 4);
  }
}

// Whether `path`'s immediate parent is a single-line container (TOML inline
// table, JSON single-line object/array, YAML flow map/seq — all projected as
// `Format::Inline` by core). Such containers can't hold comments — core
// rejects `SetTrailingComment`/`InsertComment` into them — so this gates
// the Detail panel's trailing-comment input up front instead of
// round-tripping to a failed mutation + error banner.
function parentIsInline(path: Path): boolean {
  if (!snap || path.length === 0) return false;
  const parentKey = JSON.stringify(path.slice(0, -1));
  const parent = snap.rows.find((r) => JSON.stringify(r.path) === parentKey);
  return parent?.format === "Inline";
}

// A toolbar button is "folded" (→ belongs in the ⋯ menu) when its group is
// CSS `display:none`'d at the current width, so it isn't laid out (mirrors the
// touch UI's `isFolded`). Without this check the menu listed every candidate
// unconditionally — a duplicate of buttons that were still visible in the header.
function isToolbarFolded(id: string): boolean {
  const el = document.getElementById(id);
  return !!el && el.offsetParent === null;
}

// The language popup opener, shared by the toolbar `#btnLang` click and the
// folded ⋯-menu row so both paths open the identical popup (never diverge).
function openLangMenuNear(el: HTMLElement) {
  const r = el.getBoundingClientRect();
  placePopAt(buildLangMenu(), r.left, r.bottom + 4);
}

// The single source of truth for every toolbar control that can fold into the
// "⋯ More" menu, in toolbar display order. `key` is the element id
// `isToolbarFolded` checks; the ⋯ menu is derived from this list via
// `foldedEntries` rather than a hand-maintained parallel array, so a button
// added to `#editGroup`/`#navGroup`/`#histGroup`/`#viewTabs` (marked `data-foldable`) can't
// silently disappear when its group folds without also getting a menu entry
// (enforced by `web/toolbar-fold.spec.mjs`).
const TOOLBAR_ENTRIES: ToolbarEntry[] = [
  { key: "btnUndo", labelKey: "web.toolbar.undo.title", run: () => uiUndo() },
  { key: "btnRedo", labelKey: "web.toolbar.redo.title", run: () => uiRedo() },
  { key: "btnTheme", labelKey: "web.toolbar.theme.title", run: toggleTheme },
  { key: "btnLang", labelKey: "web.toolbar.lang.title", run: () => openLangMenuNear($("btnMore")) },
  { key: "btnInfo", labelKey: "web.toolbar.info.title", run: () => send("EnterHelp") },
  { key: "btnExpandAll", labelKey: "web.toolbar.expandAll.title", run: () => send("ExpandAll") },
  { key: "btnCollapseAll", labelKey: "web.toolbar.collapseAll.title", run: () => send("CollapseAll") },
  { key: "btnViewToggle", labelKey: "web.toolbar.viewToggle.title", run: () => (rawState === "write" ? void exitRawWrite("off") : setRawState(rawState === "off" ? "view" : "off")) },
  // The primary control's menu row carries the same state-dependent label the
  // button does (a getter: `TOOLBAR_ENTRIES` is built once, read per menu).
  {
    key: "btnRawToggle",
    get labelKey() {
      return rawState === "write" ? "web.raw.controls.cancel" : "web.raw.controls.edit";
    },
    run: () => rawToggle(),
  },
  { key: "btnRawApply", labelKey: "web.raw.controls.apply", run: () => applyRawAndExit() },
];

// The "⋯ More" overflow menu (shown only under the narrow breakpoint): only the
// secondary actions the CSS actually hides from the toolbar / filter row at the
// current width, as a popup.
// Candidates that are only ever "folded" (in the `isToolbarFolded` sense) for
// a business reason, not a narrow width: the raw-controls band is hidden
// outright when Raw is off, and Cancel is inert within it unless Raw
// is in write mode. `isToolbarFolded`'s `offsetParent === null` check can't
// tell "hidden by width" from "hidden by state", so exclude them here
// instead of letting them appear in the overflow menu whenever Raw is off.
const RAW_PAIR_KEYS: Record<string, true> = { btnRawToggle: true };
const RAW_ACTION_KEYS: Record<string, true> = { btnRawApply: true };
function buildMoreMenu(): HTMLElement {
  let candidates = TOOLBAR_ENTRIES;
  if (rawState === "off") {
    candidates = candidates.filter((e) => !RAW_PAIR_KEYS[e.key] && !RAW_ACTION_KEYS[e.key]);
  } else if (rawState !== "write") {
    candidates = candidates.filter((e) => !RAW_ACTION_KEYS[e.key]);
  }
  const items = foldedEntries(candidates, isToolbarFolded);
  const menu = $("moreMenu");
  menu.innerHTML = items
    .map((e, i) => `<button class="menu-item" data-i="${i}">${escapeHtml(t(e.labelKey))}</button>`)
    .join("");
  menu.querySelectorAll<HTMLElement>("[data-i]").forEach((b) => {
    const i = Number(b.dataset.i);
    b.onclick = () => {
      closePops();
      items[i].run();
    };
  });
  return menu;
}

// The language-picker popup (`#langMenu`): same `.pop`/`.menu-item` anatomy as
// `#moreMenu`/`#kindMenu` — a list of choices, the active one marked `.sel`
// with a check icon, click applies and closes. Scales to any number of
// languages (`availableLangs()`), not hardcoded to 2.
function buildLangMenu(): HTMLElement {
  const cur = getLang();
  const menu = $("langMenu");
  menu.innerHTML =
    `<div class="menu-label">${escapeHtml(t("web.toolbar.lang.title"))}</div>` +
    availableLangs()
      .map((lang) => {
        const sel = lang === cur;
        return `<button class="menu-item${sel ? " sel" : ""}" data-lang="${escapeHtml(lang)}"><span class="ic">${sel ? "✓" : ""}</span>${escapeHtml(LANG_DISPLAY_NAMES[lang])}</button>`;
      })
      .join("");
  menu.querySelectorAll<HTMLElement>("[data-lang]").forEach((b) => {
    const lang = b.dataset.lang as Lang;
    b.onclick = () => {
      closePops();
      chooseLang(lang);
    };
  });
  return menu;
}

// The split-button chevron next to Save opens this — Save itself (the pill's
// main tap target) always saves in place; this menu only offers the other
// destination/format-picking path.
function buildSaveMenu(): HTMLElement {
  const menu = $("saveMenu");
  menu.innerHTML = `<button class="menu-item" data-act="saveas">${escapeHtml(t("web.toolbar.saveAs.title"))}</button>`;
  menu.querySelectorAll<HTMLElement>("[data-act]").forEach((b) => {
    b.onclick = () => {
      closePops();
      openSaveAs();
    };
  });
  return menu;
}
function openSaveMenuNear(el: HTMLElement) {
  const r = el.getBoundingClientRect();
  placePopAt(buildSaveMenu(), r.left, r.bottom + 4);
}

// Live search: the always-visible box owns the filter text and dispatches
// `SetFilter` (debounced) on every keystroke. No `Mode::Filter` is entered.
let searchTimer = 0;
// The design's `.search.has-val .clear` reveals the × only when there's text.
function setSearchText(text: string) {
  clearTimeout(searchTimer); // a keystroke still waiting belongs to the old text
  const box = $<HTMLInputElement>("search");
  if (box.value !== text) box.value = text; // rewriting it mid-composition would break an IME
  $("searchWrap").classList.toggle("has-val", text !== "");
}

function bindSearch() {
  const box = $<HTMLInputElement>("search");
  box.disabled = false;
  const clear = () => {
    setSearchText("");
    send({ SetFilter: "" });
  };
  box.addEventListener("input", () => {
    setSearchText(box.value);
    searchTimer = window.setTimeout(() => send({ SetFilter: box.value }), 80);
  });
  // Esc clears the query when there's text; when already empty it drops focus
  // back to the tree.
  box.addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    e.stopPropagation();
    if (box.value !== "") clear();
    else {
      box.blur();
      tree.focus();
    }
  });
  $("searchClear").addEventListener("click", () => {
    clear();
    box.focus();
  });
  // Exact (contiguous) vs fuzzy matching — core owns the mode; `render()`
  // mirrors `snap.filter_exact` onto aria-pressed.
  $("searchExact").addEventListener("click", () => {
    send("ToggleFilterMatch");
    box.focus();
  });
}

function bindConvertDialog() {
  wireConvertDialog(convRefs(), {
    send,
    fileStem: () => fileStem(io),
    doSaveAsCopy: saveCopy,
    getSnap: () => snap,
  });
}

function bindGlobal() {
  tree.addEventListener("keydown", onKey);
  // Q4 caret → cursor. `selectionchange` on the element is not universally
  // supported, so the three events that can move a textarea caret are bound
  // instead; `onRawCaretMove` debounces them into one dispatch.
  for (const ev of ["keyup", "mouseup", "select"]) {
    $("rawEdit").addEventListener(ev, onRawCaretMove);
  }
  $("rawEdit").addEventListener("keydown", (ev) => onRawEditKey(ev as KeyboardEvent));
  // No `input` listener on the pane: neither band control's enabled state
  // depends on the buffer's dirtiness any more (2026-09-15).
  // Prompt overlay Yes/No/… buttons (renderOverlay rewrites the innerHTML per
  // render; the delegated listener on the stable #overlay survives).
  bindPromptClicks(overlay, (i) => send(i));
  // Bound to the wrap (not `#tree`, which is only as tall as its rows) so a
  // click on the blank space below the last row also reaches `onTreeClick`'s
  // "empty area" branch — same wrap `installMarquee`'s mousedown uses.
  $("treeWrap").addEventListener("click", onTreeClick);
  $("treeWrap").addEventListener("mouseover", onTreeHover);
  $("treeWrap").addEventListener("mousemove", onArmedPasteHover);
  $("treeWrap").addEventListener("mouseleave", () => {
    if (snap) renderHoverCue(snap, undefined);
  });
  tree.addEventListener("contextmenu", onTreeContext);
  installMarquee();
  // dnd's `endDrag()`/`clearOver()` wipe the armed-paste cue (dropLine +
  // `.drag-over-into`) whenever ANY drag gesture ends, even one unrelated to
  // the armed clipboard; redraw it from the live snap so the cue survives.
  installDnd(tree, () => snap, send, (p, r) => session!.pointerSlot(p, r), () => {
    if (snap) { renderConfirmedPasteCue(snap); renderHoverCue(snap, undefined); }
  });
  $("detailClose").addEventListener("click", () => send("ExitDetail"));
  // Escape closes an open click-menu before anything else handles it (the
  // mode-driven #tfPop is closed by its own ExitTypeFilter path instead).
  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape" && anyClickMenuOpen()) {
      ev.stopPropagation();
      closePops();
    }
  });
  // A press outside the type-filter popup (and not on its toolbar button) closes
  // it, keeping the filter applied (CommitTypeFilter). Uses `mousedown`, not
  // `click`: toggling a facet cell re-renders `#tfInner` inside the cell's own
  // click handler, detaching `ev.target` — a later `click` would then see an
  // orphaned node (`closest("#tfPop")` → null) and wrongly close the popup.
  // `mousedown` fires before that re-render, so the target is still attached.
  document.addEventListener("mousedown", (ev) => {
    if (!snap || modeTag(snap.mode) !== "TypeFilter") return;
    const t = ev.target as HTMLElement;
    if (t.closest("#tfPop") || t.closest("#btnTypeFilter")) return;
    send("CommitTypeFilter");
  });
  tree.focus();
  document.body.addEventListener("keydown", (ev) => {
    if (document.activeElement !== tree && noModalOpen()) {
      // Don't hijack text entry / native form widgets (search box, convert
      // dialog inputs) — they own their own keys. A focused BUTTON must NOT be
      // guarded, or every shortcut dies after clicking a toolbar/row button.
      // A *readonly* textarea (the Raw pane in view mode, which the jump
      // focuses to show its selection) owns no keys either, so it must not
      // swallow shortcuts.
      const active = document.activeElement as HTMLElement | null;
      const tag = active?.tagName;
      if (tag === "INPUT" || tag === "SELECT") return;
      if (tag === "TEXTAREA" && !(active as HTMLTextAreaElement).readOnly) return;
      onKey(ev);
    }
  });

  bindSearch();
  bindConvertDialog();
  openBtn.addEventListener("click", openOpenModal);
  saveBtn.addEventListener("click", () => void doSave());
  saveAsBtn.addEventListener("click", () => {
    // Toggle: a second click on the chevron while its menu is open closes it.
    if ($("saveMenu").classList.contains("open")) return closePops();
    openSaveMenuNear(saveAsBtn);
  });
  fmtPill.addEventListener("click", async () => {
    if (inSampleMode() && (await confirmDiscard())) cycleSampleFormat(openSample);
  });
  themeBtn.addEventListener("click", toggleTheme);
  langBtn.addEventListener("click", (e) => {
    // Toggle: a second click on the language button while its menu is open closes it.
    if ($("langMenu").classList.contains("open")) return closePops();
    openLangMenuNear(e.currentTarget as HTMLElement);
  });
  $("btnInfo").addEventListener("click", () => send("EnterHelp"));
  $("btnMore").addEventListener("click", (e) => {
    // Toggle: a second click on ⋯ while its menu is open closes it.
    if ($("moreMenu").classList.contains("open")) return closePops();
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    placePopAt(buildMoreMenu(), r.right - 200, r.bottom + 4);
  });
  $("btnUndo").addEventListener("click", () => uiUndo());
  $("btnRedo").addEventListener("click", () => uiRedo());
  $("btnExpandAll").addEventListener("click", () => send("ExpandAll"));
  $("btnCollapseAll").addEventListener("click", () => send("CollapseAll"));
  $("btnTypeFilter").addEventListener("click", () => {
    if (snap && (snap.clipboard_count ?? 0) > 0) {
      send({ SetHostNotice: { key: "core.clipboard.action-locked", args: [], source: "host-web" } });
      return;
    }
    // Toggle: open the popup, or close it keeping the filter applied.
    send(snap && modeTag(snap.mode) === "TypeFilter" ? "CommitTypeFilter" : "EnterTypeFilter");
  });
  $("btnViewToggle").addEventListener("click", () => {
    // Leaving write mode through the header toggle must go through the same
    // R7 confirm-gate as Escape — it swaps the whole document buffer away,
    // exactly the stale-buffer overwrite that gate exists to prevent. It
    // lands on Tree in ONE press, though: the button says Tree, so a detour
    // through Raw view would make it lie (fixed 2026-09-14).
    if (rawState === "write") {
      void exitRawWrite("off");
      return;
    }
    setRawState(rawState === "off" ? "view" : "off");
  });
  // R13 (2026-09-17: left/right swapped): the crumbs-row Raw control band —
  // a left Edit↔Cancel toggle plus a static right Apply; both leave write
  // mode (the render disables the inapplicable one, and these functions
  // re-check the state so a programmatic click is honest too).
  $("btnRawToggle").addEventListener("click", () => rawToggle());
  $("btnRawApply").addEventListener("click", () => applyRawAndExit());
  // Floating add / paste / actions button — mirrors the touch FAB. Armed
  // clipboard presses Paste directly; otherwise it opens the centralized
  // Action menu (design doc `docs/spec/2026-08-30-action-menu-design.md`).
  $("fabClear").innerHTML = FAB_CLOSE_IC;
  $("fab").addEventListener("click", () => {
    if ((snap?.clipboard_count ?? 0) > 0) {
      send("Paste");
      return;
    }
    // Toggle: a second click on the Action button while its menu is open closes it.
    if ($("ctxMenu").classList.contains("open")) return closePops();
    send("OpenActionMenu");
    openActionMenuFromButton($("fab"));
  });
  $("fabClear").addEventListener("click", () => send("Escape"));

  const closeUrlModal = () => {
    $("url-modal").classList.add("hidden");
    tree.focus();
  };
  $("url-confirm").addEventListener("click", () => {
    const url = $<HTMLInputElement>("url-input").value.trim();
    $("url-modal").classList.add("hidden");
    if (url) void openFromUrl(io, replaceDocument, url);
  });
  $("url-cancel").addEventListener("click", closeUrlModal);
  $("url-browse").addEventListener("click", () => {
    $("url-modal").classList.add("hidden");
    void doOpen();
  });
  // Enter confirms, Esc cancels (onKey early-returns while the modal is open).
  $("url-modal").addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      $<HTMLButtonElement>("url-confirm").click();
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeUrlModal();
    }
  });
}

// Marquee (rubber-band) selection: drag over empty tree space (or a row body)
// to rubber-band a rectangle and select the rows it touches. ⇧/⌘/Ctrl unions
// with the current selection; a plain drag replaces it. A non-moving press is
// left to `onTreeClick` (single-row select); a real drag suppresses that click.
function installMarquee() {
  const wrap = $("treeWrap");
  const box = $("marquee");
  let sx = 0,
    sy = 0,
    active = false,
    moved = false,
    additive = false;
  wrap.addEventListener("mousedown", (ev) => {
    if (ev.button !== 0) return;
    // Raw view is read-only serialized text (`.raw-view` sets user-select:text) —
    // leave mouse drags entirely to native text selection, not row rubber-banding.
    if (rawState !== "off") return;
    // While the clipboard is armed, marquee must not hijack the gesture: any
    // incidental >4px drift during what the user intends as an armed click
    // would otherwise fire a no-op `SetSelection` (ADR 0005 §5 freezes it
    // silently) and suppress the trailing `click` that armedPasteTarget()
    // needs to set the paste target — same `paste-mode` check as `dnd.ts`.
    if (document.body.classList.contains("paste-mode")) return;
    // Don't hijack grips (native drag), buttons, inputs, or open popovers.
    if ((ev.target as HTMLElement).closest("[data-grip],button,input,.pop")) return;
    sx = ev.clientX;
    sy = ev.clientY;
    active = true;
    moved = false;
    additive = ev.ctrlKey || ev.metaKey || ev.shiftKey;
  });
  window.addEventListener("mousemove", (ev) => {
    if (!active) return;
    const dx = ev.clientX - sx;
    const dy = ev.clientY - sy;
    if (!moved && Math.hypot(dx, dy) < 4) return; // tolerance: a click, not a drag
    moved = true;
    const wr = wrap.getBoundingClientRect();
    box.style.left = `${Math.min(sx, ev.clientX) - wr.left + wrap.scrollLeft}px`;
    box.style.top = `${Math.min(sy, ev.clientY) - wr.top + wrap.scrollTop}px`;
    box.style.width = `${Math.abs(dx)}px`;
    box.style.height = `${Math.abs(dy)}px`;
    box.style.display = "block";
  });
  window.addEventListener("mouseup", (ev) => {
    if (!active) return;
    active = false;
    if (!moved || !snap) return;
    box.style.display = "none";
    const rect = new DOMRect(
      Math.min(sx, ev.clientX),
      Math.min(sy, ev.clientY),
      Math.abs(ev.clientX - sx),
      Math.abs(ev.clientY - sy),
    );
    const hit = rowsInRect(tree, rect);
    let paths = hit;
    if (additive) {
      const byKey = new Map<string, Path>();
      for (const r of snap.rows.filter((r) => r.selected)) byKey.set(JSON.stringify(r.path), r.path);
      for (const p of hit) byKey.set(JSON.stringify(p), p);
      paths = [...byKey.values()];
    }
    suppressClick = true;
    // Safety net: if the trailing `click` doesn't reach `onTreeClick` (mouseup
    // over the wrap, not a row), clear the flag so the next real click works.
    setTimeout(() => (suppressClick = false), 0);
    // The marquee result becomes the base a following shift-range unions onto.
    setAnchor(hit.length ? hit[hit.length - 1] : null, paths);
    send({ SetSelection: { paths } });
  });
}

function onTreeContext(ev: MouseEvent) {
  if (!session || !snap) return;
  const rowEl = (ev.target as HTMLElement).closest(".row") as HTMLElement | null;
  if (!rowEl || rowEl.dataset.path === undefined) return;
  ev.preventDefault();
  if ((snap.clipboard_count ?? 0) > 0) {
    send({ SetHostNotice: { key: "core.clipboard.action-locked", args: [], source: "host-web" } });
    return;
  }
  const path = JSON.parse(rowEl.dataset.path) as Path;
  selectForMenu(path);
  send("OpenActionMenu");
  openActionMenuAt(ev.clientX, ev.clientY);
}

// Anchored above/left of the Action button, reusing `placePopAt`'s own
// viewport clamp (the button sits bottom-right, so the naive `r.top` anchor
// gets clamped upward to stay clear of the footer — same mechanism the ⋯/Kind
// popovers rely on, not a bespoke measure-then-place pass).
function openActionMenuFromButton(el: HTMLElement) {
  const r = el.getBoundingClientRect();
  openActionMenuAt(r.right - 220, r.top);
}

// The `m` key: opens on the cursor row, same clipboard-armed guard the
// button/right-click paths use. Reads the row's rect BEFORE dispatching —
// `send()` re-renders the tree, detaching the row `getBoundingClientRect()`
// was about to read (same ordering the row `⋮`/kind-badge clicks used).
function openActionMenuFromKeyboard() {
  if (!snap || (snap.clipboard_count ?? 0) > 0) {
    send({ SetHostNotice: { key: "core.clipboard.action-locked", args: [], source: "host-web" } });
    return;
  }
  const cur = tree.querySelector(".row.cursor") as HTMLElement | null;
  const r = cur?.getBoundingClientRect();
  send("OpenActionMenu");
  if (r) openActionMenuAt(r.left, r.bottom + 4);
}

// Align the selection with the row a menu is opening for, so the menu acts on
// what was clicked — Copy/Cut/Delete operate on the *selection*, so a bare
// SetCursor would silently target a different (still-selected) node. Standard
// desktop rule: opening the menu on a row inside the current multi-selection
// keeps it (act on all); on a row outside it, select just that row.
function selectForMenu(path: Path) {
  const key = JSON.stringify(path);
  const inSel = snap?.rows.some((r) => r.selected && JSON.stringify(r.path) === key);
  if (inSel) send({ SetCursor: path });
  else send({ SetSelection: { paths: [path] } });
}

function noModalOpen(): boolean {
  return (
    document.getElementById("ext-modal")!.classList.contains("hidden") &&
    document.getElementById("url-modal")!.classList.contains("hidden") &&
    document.getElementById("confirm-modal")!.classList.contains("hidden")
  );
}

// ---- utils ----
function setStatus(status: string | undefined, error: string | undefined) {
  statusEl.textContent = status ?? "";
  const err = error ?? "";
  errorEl.textContent = err;
  errorEl.classList.toggle("hidden", err === "");
}

let toastT: number | undefined;
let lastNoticeKey: string | undefined;
function renderNotice(notice: Notice | undefined) {
  if (!notice) {
    // Clear everything
    lastNoticeKey = undefined;
    toastEl.textContent = "";
    toastEl.classList.remove("show");
    statusEl.textContent = "";
    errorEl.textContent = "";
    errorEl.classList.add("hidden");
    return;
  }

  const { severity, text } = notice;
  // Dedupe: navigation intents (cursor move, ToggleExpand, SetPasteSlot, …)
  // leave a stale success notice sitting in Session.notice (MESSAGES.md
  // §1.1); without this guard, `render()` calling this on every dispatch
  // replays the toast's enter animation/timer for the same notice on every
  // unrelated redraw (same fix as touch/app.ts's lastNoticeKey).
  const key = `${severity}|${text}`;

  // Clear previous states
  toastEl.textContent = "";
  toastEl.classList.remove("show");
  statusEl.textContent = "";
  errorEl.textContent = "";
  errorEl.classList.add("hidden");
  statusEl.classList.remove("sev-info", "sev-success", "sev-warn", "sev-error");

  switch (severity) {
    case "success":
      // Toast (1.6s auto-hide, same animation as touch) + status bar
      statusEl.textContent = text;
      statusEl.classList.add("sev-success");
      if (key !== lastNoticeKey) {
        toastEl.textContent = text;
        toastEl.classList.add("show");
        clearTimeout(toastT);
        toastT = setTimeout(() => toastEl.classList.remove("show"), 1600);
      }
      break;
    case "error":
      // Error element (red) + click-to-clear
      errorEl.textContent = text;
      errorEl.classList.remove("hidden");
      break;
    case "info":
    case "warn":
      // Status bar only
      statusEl.textContent = text;
      statusEl.classList.add(`sev-${severity}`);
      break;
  }
  lastNoticeKey = key;
}

// Click-to-clear for error element
errorEl.addEventListener("click", () => {
  errorEl.textContent = "";
  errorEl.classList.add("hidden");
});

main().catch((e) => setStatus("", String(e)));
