// Asking before unsaved edits are lost: the in-page confirmation both hosts
// share, and the guard on closing or reloading the page.
import { isTauri, isTauriMobile } from "./fs.js";

// In-page confirmation dialog (`#confirm-modal`), deliberately NOT
// `window.confirm`: VS Code builds its webview iframe with
// `sandbox="allow-scripts allow-same-origin allow-forms allow-pointer-lock
// allow-downloads"` — no `allow-modals` — so Chromium resolves a native
// `confirm()` to `false` without ever prompting (measured 2026-09-16 with
// those exact flags). That silently trapped Raw write mode in that host:
// Escape and the Tree/Raw toggle both took the "user said no" branch forever.
// One in-page dialog keeps all hosts on ONE code path (no VSHOST
// branch) — `web/no-native-modal.spec.mjs` guards against a relapse.
export function askConfirm(message: string, okLabel: string): Promise<boolean> {
  const modal = document.getElementById("confirm-modal")!;
  const ok = document.getElementById("confirmOk") as HTMLButtonElement;
  document.getElementById("confirmMsg")!.textContent = message;
  ok.textContent = okLabel;
  modal.classList.remove("hidden");
  ok.focus();
  return new Promise<boolean>((resolve) => {
    const done = (answer: boolean) => {
      modal.classList.add("hidden");
      modal.onkeydown = null;
      resolve(answer);
    };
    ok.onclick = () => done(true);
    document.getElementById("confirmCancel")!.onclick = () => done(false);
    // Keys are handled on the dialog itself (focus sits on its OK button), and
    // stopped there so the tree's global delegation never sees them.
    modal.onkeydown = (ev) => {
      ev.stopPropagation();
      if (ev.key === "Escape") done(false);
      else if (ev.key === "Enter") done(true);
    };
  });
}

interface CloseRequestedEvent {
  preventDefault(): void;
}
interface ClosableWindow {
  onCloseRequested(handler: (e: CloseRequestedEvent) => Promise<void>): Promise<() => void>;
}

/**
 * Ask before the page goes away with unsaved edits. A browser shows its own
 * generic question on close and reload (iOS never does). The Tauri window asks
 * through `confirmDiscard`; its wrapper closes the window unless prevented, so
 * a failing check lets it close rather than trap the user.
 */
export function guardClose(dirty: () => boolean, confirmDiscard: () => Promise<boolean>): void {
  addEventListener("beforeunload", (e) => {
    if (dirty()) e.preventDefault();
  });
  if (!isTauri() || isTauriMobile()) return;
  const w = window as unknown as {
    __TAURI__?: { window?: { getCurrentWindow: () => ClosableWindow } };
  };
  void w.__TAURI__?.window?.getCurrentWindow().onCloseRequested(async (e) => {
    if (!(await confirmDiscard().catch(() => true))) e.preventDefault();
  });
}
