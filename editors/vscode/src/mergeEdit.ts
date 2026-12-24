/** What to do with a webview `edit` against the live document.
 *
 * The webview posts its whole text, which says nothing about *what* it
 * changed. When the document moved after the webview last received it, a
 * plain diff counts the newer document text as removed and reverts it. The
 * webview therefore also sends `base`, the text its edit started from. */
export interface SpanEdit {
  start: number;
  /** End offset in the *current* document text. */
  end: number;
  insert: string;
}

export type MergeResult =
  | { kind: "none" }
  | { kind: "apply"; edit: SpanEdit }
  /** Both sides changed the same (or directly adjoining) text. */
  | { kind: "conflict" };

/** The one changed span between two texts (common prefix/suffix trim). */
function changedSpan(from: string, to: string): SpanEdit {
  let start = 0;
  const max = Math.min(from.length, to.length);
  while (start < max && from[start] === to[start]) start++;
  let end = from.length;
  let endTo = to.length;
  while (end > start && endTo > start && from[end - 1] === to[endTo - 1]) {
    end--;
    endTo--;
  }
  return { start, end, insert: to.slice(start, endTo) };
}

/** `eol` is the document's own line ending: VS Code normalizes everything it
 * inserts to it, so the webview's texts must be compared in that form. */
export function mergeEdit(base: string, current: string, mine: string, eol: string): MergeResult {
  const norm = (s: string) => s.replace(/\r\n|\r|\n/g, eol);
  const from = norm(base);
  const to = norm(mine);
  if (current === to) return { kind: "none" };
  const edit = changedSpan(from, to);
  if (from === to) return { kind: "none" };
  if (current === from) return { kind: "apply", edit };
  const other = changedSpan(from, current);
  if (edit.end < other.start) return { kind: "apply", edit };
  if (other.end < edit.start) {
    const shift = current.length - from.length;
    return { kind: "apply", edit: { ...edit, start: edit.start + shift, end: edit.end + shift } };
  }
  return { kind: "conflict" };
}
