// Host-side I/O + theme flows shared by the two orchestrators (desktop
// web/ui.ts and touch web/touch/app.ts). Each function is parameterized on the
// small `HostIo` surface where the hosts actually differ (status line vs toast,
// sheet dismissal, download hints), so the save-copy / convert-write /
// open-from-URL flows are written once and cannot drift between UIs.
import {
  changedOnDisk,
  downloadText,
  extFor,
  fetchUrlFile,
  pickSaveFile,
  readSiblingFile,
  writeFile,
  type FsHandle,
} from "./fs.js";
import { extForTag } from "./convert-dialog.js";
import { Session } from "./confy.js";
import { t } from "./i18n.js";
import type { Intent, SessionSnapshot } from "./types.js";
import type { ConfigFormat } from "./vscode-protocol.js";
import { isVsCode, requestSchemaUrl } from "./vscode.js";

export type { ConfigFormat } from "./vscode-protocol.js";

// The differing surface between the two hosts.
export interface HostIo {
  fsAvailable: boolean;
  /** Can the host pick a *new* save destination? True everywhere except the
   * VS Code webview host, which forces it false (see `ui.ts`'s `VSHOST`
   * gate) — an already-open handle can still be saved in place regardless
   * of this flag. Kept as a capability flag for that one remaining
   * consumer; no function in this file branches on it anymore (see
   * `fs.ts`'s `canSaveAs`). */
  canSaveAs: boolean;
  getSnap(): SessionSnapshot | null;
  /** The open document. Saves are asynchronous, so they compare it afterwards:
   * a different object means another document was opened meanwhile. */
  getSession(): Session | null;
  send(i: Intent): void;
  /** Dispatch several intents with a single re-render at the end. */
  batch(fn: () => void): void;
  /** Live document text (`session.serialize()`), or null with no session. */
  serialize(): string | null;
  getFileName(): string | null;
  getHandle(): FsHandle | null;
  setHandle(h: FsHandle | null): void;
  /** In-page yes/no question; false when the user declines. */
  ask(message: string, okLabel: string): Promise<boolean>;
  ok(msg: string): void; // success feedback (status line / toast)
  err(msg: string): void; // failure feedback
  /** Host hook before a convert result is written (touch closes its sheets). */
  beforeConvertWrite?(): void;
  /** Host hook after a download-fallback write (touch toasts + FxiOS hint). */
  afterDownload?(filename: string, msg: string): void;
  /** Host hook after a first Save adopts a new handle (desktop: recent-files
   * bookkeeping; touch has nothing extra to do). */
  afterSaveAs?(handle: FsHandle, name: string): void;
  /** Adopt a freshly written file as the new open document — re-parse `text`
   * and switch to `handle`/`name`, so the app continues editing what was
   * just converted (like Open). Convert only: a save keeps the live document
   * and calls `attachFile`. */
  adoptFile(text: string, format: ConfigFormat, handle: FsHandle, name: string): void;
  /** Point the open document at the file it was just saved to. The document
   * itself stays, with its undo history and any edit made during the write. */
  attachFile(handle: FsHandle, name: string): void;
  /** Text typed into the Raw pane but not applied (desktop only). */
  hasUnappliedText?(): boolean;
}

export function formatFromName(name: string): ConfigFormat {
  const lower = name.toLowerCase();
  return lower.endsWith(".json") || lower.endsWith(".jsonc")
    ? "json"
    : lower.endsWith(".yaml") || lower.endsWith(".yml")
      ? "yaml"
      : "toml";
}

// Like formatFromName, but falls back to the HTTP Content-Type when the URL's
// last path segment has no recognizable extension (defaults to toml).
export function formatFromNameOrType(
  name: string,
  contentType: string | null,
): ConfigFormat {
  if (/\.(toml|json|jsonc|ya?ml)$/i.test(name)) return formatFromName(name);
  const ct = (contentType ?? "").toLowerCase();
  if (ct.includes("json")) return "json";
  if (ct.includes("yaml")) return "yaml";
  return "toml";
}

// The `DocFormat` tag a convert output path implies (extension → target).
// Routed through `formatFromName` so the synonyms count: `.jsonc` is a `Json`
// output and `.yml` a `Yaml` one, where an `endsWith(".json")` test fell
// through to `Toml` and picked the wrong target extension.
function targetTagFor(path: string): string {
  const fmt = formatFromName(path);
  return fmt === "json" ? "Json" : fmt === "yaml" ? "Yaml" : "Toml";
}

// The format a `DocFormat` tag was written in. A just-saved file is adopted as
// this, never by its name: the picker lets the user type `foo.conf`, and a
// name-based guess would fail to parse and leave the old document open.
function writtenFormat(tag: string): ConfigFormat {
  return tag.toLowerCase() as ConfigFormat;
}

// The open file's stem (no directory, no extension) — the suggested output name.
export function fileStem(io: HostIo): string {
  const base = (io.getFileName() ?? "config").split("/").pop()!;
  const dot = base.lastIndexOf(".");
  return dot > 0 ? base.slice(0, dot) : base;
}

// Ensure `name` carries an extension for `ext`'s format (`ext` starts with
// `.`). A name already spelled with a *synonym* of that extension — `.jsonc`
// for `.json`, `.yml` for `.yaml`, both the same `DocFormat` — is left alone:
// appending would stack a second extension (the reported `x.jsonc.json`).
export function ensureExt(name: string, ext: string): string {
  const lower = name.toLowerCase();
  return /\.(toml|jsonc?|ya?ml)$/.test(lower) && formatFromName(lower) === formatFromName(ext)
    ? name
    : name + ext;
}

// Parse `text` into a fresh Session; a parse failure is reported through
// `err` and returns null, leaving `prev` untouched and still usable (the host
// keeps its state, as the old inline scaffold did). `prev` is freed only once
// the replacement has actually parsed — freeing it first would leave the
// caller's still-referenced `session` variable dangling on failure, and a
// later call passing that same freed object back in double-frees it (wasm
// "null pointer passed to rust"). The rest of openText (file/name/sample
// bookkeeping + render) stays host-owned.
export function replaceSession(
  prev: Session | null,
  text: string,
  format: ConfigFormat | "yml",
  err: (msg: string) => void,
): Session | null {
  let next: Session;
  try {
    next = Session.fromText(text, format);
  } catch (e) {
    err(String((e as Error).message ?? e));
    return null;
  }
  prev?.free();
  return next;
}

// Open a config file fetched from a URL. No on-disk handle, so a later Save
// falls back to Save As / download (same as the file-input path). Returns
// whether the fetch succeeded (the desktop host focuses the tree on success).
export async function openFromUrl(
  io: HostIo,
  openText: (
    text: string,
    format: ConfigFormat,
    handle: null,
    name: string,
  ) => void | Promise<unknown>,
  url: string,
): Promise<boolean> {
  try {
    const { name, text, contentType } = await fetchUrlFile(url);
    await openText(text, formatFromNameOrType(name, contentType), null, name);
    return true;
  } catch (e) {
    io.err(`Open URL failed: ${String((e as Error).message ?? e)}`);
    return false;
  }
}

// Best-effort file name from a handle (falls back to the last-known name on
// read failure, matching the old per-host `deriveName` helpers).
async function deriveName(handle: FsHandle, fallback: string): Promise<string> {
  try {
    return (await handle.getFile()).name;
  } catch {
    return fallback;
  }
}

// Writes run one after another: two overlapping writes to one file could finish
// in the wrong order and leave the older text on disk.
let lastWrite: Promise<void> = Promise.resolve();
function queueWrite(job: () => Promise<void>): Promise<void> {
  const run = lastWrite.then(job);
  lastWrite = run.catch(() => {});
  return run;
}

// Pick a new destination, write `text`, and point `source` at the new file if it
// is still the open document. Shared by a first Save and Save As.
async function saveToNewFile(
  io: HostIo,
  source: Session | null,
  text: string,
  fmt: string,
  suggested: string,
  okMsg: (name: string) => string,
): Promise<void> {
  try {
    const picked = await pickSaveFile(fmt, suggested);
    if (!picked) return; // cancelled (Tauri: null)
    await writeFile(picked, text);
    const name = await deriveName(picked, suggested);
    if (io.getSession() === source) {
      io.attachFile(picked, name);
      io.send({ SaveWritten: text });
    }
    io.afterSaveAs?.(picked, name);
    io.ok(okMsg(name));
  } catch (e) {
    // Browsers reject `showSaveFilePicker()` with AbortError on cancel
    // (rather than resolving null like the Tauri path) — treat it the same.
    if (e instanceof Error && e.name === "AbortError") return;
    io.err(`save failed: ${String((e as Error).message ?? e)}`);
  }
}

// Quick Save: write in place to the currently open handle, or — if there is
// none yet (a new/unsaved doc) — behave like a first Save As. Unlike
// `doSaveAsCopy`/`doConvertWrite`, an in-place write to an *already open*
// handle never needs `canSaveAs` — that flag only gates picking a NEW
// destination. This is the fast path both hosts' primary Save action uses;
// `openSaveConvert` (below) is the separate, explicit "choose a destination /
// format" flow.
export async function doQuickSave(io: HostIo): Promise<void> {
  const source = io.getSession();
  let text = io.serialize();
  if (text === null) return;
  let handle = io.getHandle();
  const fmt = io.getSnap()!.doc_format;
  const suggested = ensureExt(io.getFileName() ?? "confy-export", extFor(fmt));
  if (!handle && !io.fsAvailable) {
    downloadText(suggested, text);
    io.afterDownload?.(suggested, "Downloaded");
    io.send("Save");
    return;
  }
  return queueWrite(async () => {
    // While this waited its turn the document may have changed or got a file.
    if (io.getSession() === source) {
      text = io.serialize()!;
      handle = io.getHandle();
    }
    if (!handle) return saveToNewFile(io, source, text!, fmt, suggested, () => "Saved");
    try {
      if (
        (await changedOnDisk(handle)) &&
        !(await io.ask(t("core.prompt.save-conflict"), t("web.prompt.btn.overwrite")))
      )
        return;
      await writeFile(handle, text!);
      if (io.getSession() === source) io.send({ SaveWritten: text! });
      io.ok("Saved");
    } catch (e) {
      io.err(`save failed: ${String((e as Error).message ?? e)}`);
    }
  });
}

// Open the unified "Save / Convert" panel. Convert is document-scoped (ADR
// 0013 D10) and no longer needs a Root cursor — this used to fake one with a
// `SetCursor: []` that the Root's own row no longer exists to justify.
// `open_convert`
// leaves `target` = the current format (the panel's default), so the dialog
// opens on "save in the current format"; seed the output name from the open
// file's stem (core would otherwise default to "out.<ext>").
export function openSaveConvert(io: HostIo): void {
  io.batch(() => {
    io.send("OpenConvert");
    io.send({
      SetConvertPath: fileStem(io) + extForTag(io.getSnap()?.doc_format ?? "Toml"),
    });
  });
}

// Faithful "save a copy" of the live document (byte-for-byte `serialize()`),
// used when the panel's format equals the open format. The document continues
// in the new file.
export async function doSaveAsCopy(io: HostIo, path: string): Promise<void> {
  const source = io.getSession();
  const text = io.serialize();
  if (text === null) return;
  const fmt = io.getSnap()!.doc_format;
  const baseName = ensureExt(path.split("/").pop() || "confy-export", extFor(fmt));
  io.send("ExitConvert");
  if (io.fsAvailable) {
    return queueWrite(() =>
      saveToNewFile(io, source, text, fmt, baseName, (name) => `Saved copy → ${name}`),
    );
  }
  downloadText(baseName, text);
  io.afterDownload?.(baseName, "Downloaded");
}

// The convert flow always produces a new file. Prefer Save As when the host
// supports it, else download. The Save-As picker gets the *target* format
// (derived from the output path core produced), not the source `doc_format`.
// Adopts the new file as the open document (see `HostIo.adoptFile`) — the app
// continues editing what was just converted, like Open — unless the document
// changed during the write, which the new file does not contain.
export async function doConvertWrite(
  io: HostIo,
  path: string,
  text: string,
): Promise<void> {
  const source = io.getSession();
  const before = io.serialize();
  io.beforeConvertWrite?.();
  const baseName = path.split("/").pop() ?? "confy-converted";
  if (io.fsAvailable) {
    const target = targetTagFor(path);
    const outExt = extFor(target);
    return queueWrite(async () => {
      try {
        const handle = await pickSaveFile(
          target,
          ensureExt(baseName, outExt),
        );
        if (!handle) return; // cancelled (Tauri: null)
        await writeFile(handle, text);
        const name = await deriveName(handle, baseName);
        const unchanged =
          io.getSession() === source && io.serialize() === before && !io.hasUnappliedText?.();
        if (unchanged) io.adoptFile(text, writtenFormat(target), handle, name);
        io.afterSaveAs?.(handle, name);
        io.ok(`Converted → ${name}`);
      } catch (e) {
        if (e instanceof Error && e.name === "AbortError") return; // browser cancel
        io.err(`convert write failed: ${String((e as Error).message ?? e)}`);
      }
    });
  }
  downloadText(baseName, text);
  io.afterDownload?.(baseName, "Converted (downloaded)");
}

/**
 * `http://` → `https://` only when the current page is itself https, where the
 * browser would block the plain-http fetch as mixed content. Exported for the
 * spec suite; see the call site for the full rationale.
 */
export function upgradeForMixedContent(url: string): string {
  const https =
    typeof location !== "undefined" && location.protocol === "https:";
  return https ? url.replace(/^http:\/\//, "https://") : url;
}

/**
 * Resolve `snap.schema_fetch_request` (if any) and dispatch the result back
 * as `Intent::SchemaLoaded`. Mirrors `openFromUrl`'s try/catch-to-soft-error
 * shape — a failure here never surfaces as `io.err`'s blocking banner, only
 * as `SchemaStatus.load_error` on the next snapshot (spec §1).
 * Null when `isCurrent` says another document replaced `session` meanwhile:
 * that session is freed, and the answer belongs to nobody.
 */
export async function resolveSchemaFetchRequest(
  io: HostIo,
  session: Session,
  request: { Local: string } | { Url: string },
  currentFilePath: string | null,
  isCurrent: () => boolean,
): Promise<SessionSnapshot | null> {
  const source = "Local" in request
    ? { Local: request.Local }
    : { Url: request.Url };
  let text: { Ok: string } | { Err: string };
  try {
    const raw = "Local" in request
      ? await readSiblingFile(request.Local, currentFilePath)
      : isVsCode()
        ? await requestSchemaUrl(request.Url)
        // Browser fetch: upgrade `http://` hints to `https://` **only on an
        // https page**. An https page blocks an `http://` fetch as mixed
        // content before the server's 301 redirect can run (`TypeError:
        // Failed to fetch`), while the https endpoints of schema hosts (e.g.
        // json-schema.org, which 301s http→https anyway) send
        // `access-control-allow-origin: *`. On an http origin there is no
        // mixed content to dodge, and upgrading breaks the built-in sample:
        // its `$schema` is derived from `location.href` (samples.ts), so a
        // local dev server / Tauri's `http://tauri.localhost` would be
        // rewritten to an https URL nothing serves. The Tauri/VS Code
        // branches are native and don't need this.
        : (await fetchUrlFile(upgradeForMixedContent(request.Url))).text;
    text = { Ok: raw };
  } catch (e) {
    text = { Err: String((e as Error).message ?? e) };
  }
  if (!isCurrent()) return null;
  return session.dispatch({ SchemaLoaded: { source, text } });
}

// ---- theme (identical in both hosts) ----
type Theme = "dark" | "light";

export function initTheme(): void {
  let stored: string | null = null;
  try {
    stored = localStorage.getItem("confy-theme");
  } catch {
    // storage blocked (sandboxed webview) — fall through to the dark default
  }
  document.documentElement.dataset.theme = stored === "light" ? "light" : "dark";
}

export function toggleTheme(): void {
  const next: Theme =
    document.documentElement.dataset.theme === "light" ? "dark" : "light";
  try {
    localStorage.setItem("confy-theme", next);
  } catch {
    // storage blocked — theme still applies for this session
  }
  document.documentElement.dataset.theme = next;
}
