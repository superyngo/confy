import * as vscode from "vscode";
import type { HostToWebview, WebviewToHost } from "../../../web/vscode-protocol.js";

import { formatFromName } from "./formatFromName.js";
import { mergeEdit } from "./mergeEdit.js";
import { createWriteQueue } from "./writeQueue.js";

function basename(uri: vscode.Uri): string {
  return uri.path.split("/").pop() ?? "config.toml";
}

/** True for a POSIX (`/…`) or Windows (`C:\\…`/`C:/…`/`\\server\…`) absolute
 * path — mirrors web/fs.ts's isAbsolutePath, same absolute-vs-relative rule
 * applied on the extension host side for VS Code's local schema reads. */
function isAbsolutePath(p: string): boolean {
  return p.startsWith("/") || /^[A-Za-z]:[\\/]/.test(p) || p.startsWith("\\\\");
}

// M1.5: VS Code's TextDocument owns the content, dirty state, undo stack,
// save, revert, backup, and hot exit. This provider is a view adapter:
// webview `edit` → minimal WorkspaceEdit; document change → `text-changed`.
export class ConfyEditorProvider implements vscode.CustomTextEditorProvider {
  static readonly viewType = "confy.editor";

  private activeDocument: vscode.TextDocument | undefined;
  private activePanel: vscode.WebviewPanel | undefined;

  get activeUri(): vscode.Uri | undefined {
    return this.activeDocument?.uri;
  }

  // "…" More Actions title-bar commands (Save As/Convert, Help, About, Choose
  // Language) have no keyboard/toolbar entry point inside the webview's own
  // chrome (hidden under host-vscode — see VSCODE.md § Chrome trimming), so
  // they post straight to whichever confy webview panel is currently active.
  postToActive(msg: HostToWebview): void {
    void this.activePanel?.webview.postMessage(msg);
  }

  constructor(private readonly context: vscode.ExtensionContext) {}

  async resolveCustomTextEditor(
    document: vscode.TextDocument,
    panel: vscode.WebviewPanel,
  ): Promise<void> {
    this.activeDocument = document;
    this.activePanel = panel;
    const mediaRoot = vscode.Uri.joinPath(this.context.extensionUri, "media");
    panel.webview.options = { enableScripts: true, localResourceRoots: [mediaRoot] };
    panel.webview.html = await this.html(panel.webview, mediaRoot);

    // Last text the webview is known to hold — set on init, on every received
    // `edit`, and on every posted `text-changed`. A document-change event whose
    // result equals it is the echo of our own applyEdit: skip it.
    let webviewText: string | null = null;
    let debounce: ReturnType<typeof setTimeout> | undefined;
    // Webview writes are applied asynchronously (`applyWebviewEdit` awaits
    // `workspace.applyEdit`), so anything that consumes the document's content
    // queues behind the edits already started — see `writeQueue.ts` for why
    // the Raw pane's ⌘S makes this mandatory rather than theoretical.
    const writes = createWriteQueue();

    const postMsg = (msg: HostToWebview) => void panel.webview.postMessage(msg);

    const postText = () => {
      const text = document.getText();
      if (text === webviewText) return;
      webviewText = text;
      postMsg({ type: "text-changed", text, dirty: document.isDirty });
    };

    const changeSub = vscode.workspace.onDidChangeTextDocument((e) => {
      if (e.document.uri.toString() !== document.uri.toString()) return;
      if (e.document.getText() === webviewText) return; // echo of our applyEdit
      // Coalesce side-by-side keystrokes; each reload reparses the whole doc.
      clearTimeout(debounce);
      debounce = setTimeout(postText, 150);
    });

    const saveSub = vscode.workspace.onDidSaveTextDocument((d) => {
      if (d.uri.toString() !== document.uri.toString()) return;
      postMsg({ type: "saved" });
    });

    panel.onDidChangeViewState(() => {
      if (panel.active) {
        this.activeDocument = document;
        this.activePanel = panel;
      }
    });

    panel.onDidDispose(() => {
      clearTimeout(debounce);
      changeSub.dispose();
      saveSub.dispose();
      if (this.activeDocument === document) this.activeDocument = undefined;
      if (this.activePanel === panel) this.activePanel = undefined;
    });

    panel.webview.onDidReceiveMessage((msg: WebviewToHost) => {
      switch (msg.type) {
        case "ready": {
          const name = basename(document.uri);
          // A user-picked language (confy.chooseLanguage → globalState) wins
          // over VS Code's display language once set; otherwise fall back to
          // the same env.language mapping as before.
          const savedLang = this.context.globalState.get<string>("confy.lang");
          const lang: "en" | "zh-TW" =
            savedLang === "en" || savedLang === "zh-TW"
              ? savedLang
              : vscode.env.language.toLowerCase() === "zh-tw"
                ? "zh-TW"
                : "en";
          // A user-picked theme mode (confy.theme{Auto,Light,Dark} →
          // globalState) wins; default "auto" preserves the original
          // follow-VS-Code behavior.
          const savedTheme = this.context.globalState.get<string>("confy.theme");
          const theme: "auto" | "light" | "dark" =
            savedTheme === "light" || savedTheme === "dark" ? savedTheme : "auto";
          webviewText = document.getText();
          postMsg({
            type: "init",
            text: webviewText,
            name,
            format: formatFromName(name),
            theme,
            lang,
            dirty: document.isDirty,
          });
          break;
        }
        case "edit":
          void writes.run(async () => {
            // A `text-changed` crossed this edit on its way: the webview has
            // since reloaded, so it must be told the outcome in any case.
            const crossed = msg.base !== webviewText;
            // Before the await: the change event must already see this as an echo.
            webviewText = msg.text;
            const applied = await this.applyWebviewEdit(document, msg.base, msg.text);
            if (crossed || !applied) webviewText = null;
            // Posts only when the document differs from what the webview holds
            // (a merge, a refusal, or the crossing above).
            clearTimeout(debounce);
            postText();
          });
          break;
        case "request-undo":
          void vscode.commands.executeCommand("undo");
          break;
        case "request-redo":
          void vscode.commands.executeCommand("redo");
          break;
        case "request-save":
          void writes.run(() => vscode.commands.executeCommand("workbench.action.files.save"));
          break;
        case "convert-save":
          void writes.run(() => this.convertSave(document, msg.suggestedName, msg.text));
          break;
        case "parse-error":
          void this.parseError(document, panel, msg.message);
          break;
        case "read-schema-file":
          void this.readSchemaFile(document, msg.relativePath).then(
            (text) => postMsg({ type: "schema-file", text }),
            (e: unknown) => postMsg({ type: "schema-file-error", message: String((e as Error).message ?? e) }),
          );
          break;
        case "read-schema-url":
          void this.fetchSchemaUrl(msg.url).then(
            (text) => postMsg({ type: "schema-url", text }),
            (e: unknown) => postMsg({ type: "schema-url-error", message: String((e as Error).message ?? e) }),
          );
          break;
      }
    });
  }

  // Apply a webview serialize() to the TextDocument, replacing only the span
  // the webview changed, so a side-by-side text editor's cursor and scroll
  // survive confy edits — and so does text the webview has not seen yet
  // (`mergeEdit.ts`). False when the edit could not be applied.
  private async applyWebviewEdit(
    document: vscode.TextDocument,
    base: string,
    text: string,
  ): Promise<boolean> {
    const eol = document.eol === vscode.EndOfLine.CRLF ? "\r\n" : "\n";
    for (;;) {
      const version = document.version;
      const merged = mergeEdit(base, document.getText(), text, eol);
      if (merged.kind === "none") return true;
      if (merged.kind === "conflict") break;
      const { start, end, insert } = merged.edit;
      const edit = new vscode.WorkspaceEdit();
      edit.replace(
        document.uri,
        new vscode.Range(document.positionAt(start), document.positionAt(end)),
        insert,
      );
      if (await vscode.workspace.applyEdit(edit)) return true;
      // VS Code refuses an edit computed against an older version: merge again
      // with the newer text. Any other refusal (readonly file, …) is final.
      if (document.version === version) break;
    }
    void this.offerRefusedText(document, text);
    return false;
  }

  // The document kept its own text; the webview is about to be reloaded from
  // it, so what the user had there must stay reachable.
  private async offerRefusedText(document: vscode.TextDocument, text: string): Promise<void> {
    const action = await vscode.window.showWarningMessage(
      `confy: your edit to ${basename(document.uri)} was not applied, because the file changed in the same place.`,
      "Open My Version",
    );
    if (!action) return;
    const mine = await vscode.workspace.openTextDocument({
      content: text,
      language: document.languageId,
    });
    await vscode.window.showTextDocument(mine, { preview: false });
  }

  // Convert (or same-format save-a-copy) output: the destination pick is the
  // native save dialog — the webview cannot pick paths. The open document is
  // never touched; offer to open the result in a new confy tab.
  private async convertSave(
    document: vscode.TextDocument,
    suggestedName: string,
    text: string,
  ): Promise<void> {
    const target = await vscode.window.showSaveDialog({
      defaultUri: vscode.Uri.joinPath(document.uri, "..", suggestedName),
    });
    if (!target) return;
    try {
      await vscode.workspace.fs.writeFile(target, new TextEncoder().encode(text));
    } catch (e) {
      void vscode.window.showErrorMessage(`confy: write failed: ${String(e)}`);
      return;
    }
    const action = await vscode.window.showInformationMessage(
      `confy: saved ${basename(target)}`,
      "Open with confy",
    );
    if (action) {
      void vscode.commands.executeCommand("vscode.openWith", target, ConfyEditorProvider.viewType);
    }
  }

  // Initial text failed to parse in the webview: never white-screen — offer
  // the default text editor for this uri instead.
  private async parseError(
    document: vscode.TextDocument,
    panel: vscode.WebviewPanel,
    message: string,
  ): Promise<void> {
    const action = await vscode.window.showErrorMessage(
      `confy: cannot parse ${basename(document.uri)}: ${message}`,
      "Open in text editor",
    );
    if (action) {
      panel.dispose();
      void vscode.commands.executeCommand("vscode.openWith", document.uri, "default");
    }
  }

  // Read a schema file by path relative to the open document's directory —
  // the webview has no filesystem access, so the extension host resolves and
  // reads it (unrestricted, mirroring the Tauri host's readSiblingFile: `../`
  // is not sandboxed, only isAbsolutePath decides whether to join at all).
  private async readSchemaFile(document: vscode.TextDocument, relativePath: string): Promise<string> {
    const target = isAbsolutePath(relativePath)
      ? vscode.Uri.file(relativePath)
      : vscode.Uri.joinPath(document.uri, "..", relativePath);
    const bytes = await vscode.workspace.fs.readFile(target);
    return new TextDecoder().decode(bytes);
  }

  // Fetch a remote $schema URL — the webview's CSP `connect-src` blocks
  // arbitrary external fetches, so the extension host (unsandboxed Node
  // network access) fetches it instead, mirroring web/fs.ts's fetchUrlFile
  // (no timeout/content-type/redirect checks — same behavior as the other
  // hosts' fetch calls).
  private async fetchSchemaUrl(url: string): Promise<string> {
    const res = await fetch(url);
    if (!res.ok) throw new Error(`HTTP ${res.status} ${res.statusText}`);
    return res.text();
  }

  // The webview page is web/dist's index.html verbatim, with: the browser-only
  // inline scripts stripped (touch-redirect entry router + service-worker
  // registration — both wrong inside a webview and blocked by CSP anyway),
  // the PWA manifest link removed, a strict CSP injected, and every relative
  // asset URL rewritten to a webview URI. ui.js resolves its wasm via
  // `new URL("./pkg/confy_ffi_bg.wasm", import.meta.url)`, which lands under
  // the rewritten media root automatically — `connect-src` allows that fetch.
  private async html(webview: vscode.Webview, mediaRoot: vscode.Uri): Promise<string> {
    const raw = new TextDecoder().decode(
      await vscode.workspace.fs.readFile(vscode.Uri.joinPath(mediaRoot, "index.html")),
    );
    const uri = (rel: string) =>
      webview.asWebviewUri(vscode.Uri.joinPath(mediaRoot, rel)).toString();
    const csp = [
      "default-src 'none'",
      `img-src ${webview.cspSource} data:`,
      `style-src ${webview.cspSource} 'unsafe-inline'`,
      `font-src ${webview.cspSource}`,
      `script-src ${webview.cspSource} 'wasm-unsafe-eval'`,
      `connect-src ${webview.cspSource}`,
    ].join("; ");
    return raw
      .replace(/<script>[\s\S]*?<\/script>/g, "")
      .replace(/<link rel="manifest"[^>]*>\s*/, "")
      .replace(
        '<meta charset="utf-8" />',
        `<meta charset="utf-8" />\n    <meta http-equiv="Content-Security-Policy" content="${csp}" />`,
      )
      .replace('href="./style.css"', `href="${uri("style.css")}"`)
      .replace('src="./ui.js"', `src="${uri("ui.js")}"`)
      .replace(/"\.\/icons\/icon-192\.png"/g, `"${uri("icons/icon-192.png")}"`);
  }
}
