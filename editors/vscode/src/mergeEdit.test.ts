import { test } from "node:test";
import assert from "node:assert";
import { mergeEdit } from "./mergeEdit.ts";

function apply(base: string, current: string, mine: string, eol = "\n"): string {
  const r = mergeEdit(base, current, mine, eol);
  if (r.kind !== "apply") return r.kind;
  return current.slice(0, r.edit.start) + r.edit.insert + current.slice(r.edit.end);
}

const BASE = "a = 1\nb = 2\nc = 3\n";

test("an unmoved document takes the edit as it is", () => {
  assert.strictEqual(apply(BASE, BASE, "a = 1\nb = 9\nc = 3\n"), "a = 1\nb = 9\nc = 3\n");
});

test("a newer change after the edit survives it", () => {
  assert.strictEqual(apply(BASE, "a = 1\nb = 2\nc = 345\n", "a = 7\nb = 2\nc = 3\n"), "a = 7\nb = 2\nc = 345\n");
});

test("a newer change before the edit shifts it", () => {
  assert.strictEqual(apply(BASE, "a = 1000\nb = 2\nc = 3\n", "a = 1\nb = 2\n"), "a = 1000\nb = 2\n");
  assert.strictEqual(apply(BASE, "b = 2\nc = 3\n", "a = 1\nb = 2\nc = 4\n"), "b = 2\nc = 4\n");
});

test("the same text changed on both sides is a conflict", () => {
  assert.strictEqual(apply(BASE, "a = 1\nb = 25\nc = 3\n", "a = 1\nc = 3\n"), "conflict");
});

test("directly adjoining changes are a conflict", () => {
  assert.strictEqual(apply("abcd", "aXcd", "abYd"), "conflict");
  assert.strictEqual(apply("ab", "aXb", "aYb"), "conflict");
});

test("the same change on both sides is nothing to do", () => {
  const same = "a = 1\nb = 9\nc = 3\n";
  assert.strictEqual(apply(BASE, same, same), "none");
});

test("no change in the webview never touches the document", () => {
  assert.strictEqual(apply(BASE, "a = 5\n", BASE), "none");
});

test("a second edit posted before the merged text came back still merges", () => {
  const one = "a = 7\nb = 2\nc = 3\n";
  const two = "a = 7\nb = 8\nc = 3\n";
  const doc = apply(BASE, BASE + "d = 4\n", one);
  assert.strictEqual(doc, one + "d = 4\n");
  assert.strictEqual(apply(one, doc, two), two + "d = 4\n");
});

test("line endings alone are not a change", () => {
  const crlf = BASE.replace(/\n/g, "\r\n");
  assert.strictEqual(apply(BASE, crlf, "a = 1\nb = 9\nc = 3\n", "\r\n"), "a = 1\r\nb = 9\r\nc = 3\r\n");
  assert.strictEqual(apply(crlf, crlf, "a = 1\r\nx = 0\nb = 2\r\nc = 3\r\n", "\r\n"), "a = 1\r\nx = 0\r\nb = 2\r\nc = 3\r\n");
});
