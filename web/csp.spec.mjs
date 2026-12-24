// The website sends the same Content-Security-Policy as the desktop app, but for
// what only one of them needs, and no page relies on what it blocks.
import assert from "node:assert";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const read = (f) => readFileSync(path.join(here, f), "utf8");

const policy = (text) =>
  Object.fromEntries(text.split(";").map((d) => d.trim().split(/\s+/)).map(([k, ...v]) => [k, v.join(" ")]));

const headers = read("_headers");
assert.match(headers, /^\/\*\n {2}Content-Security-Policy: /, "for every page");
const site = policy(headers.split("Content-Security-Policy:")[1]);
const app = policy(JSON.parse(read("../crates/confy-tauri/tauri.conf.json")).app.security.csp);
app["connect-src"] = app["connect-src"].replace(" ipc: http://ipc.localhost", "");
assert.deepEqual(site, { ...app, "form-action": "'none'" });

assert.match(read("assemble-dist.mjs"), /"_headers"/, "shipped in dist");
for (const page of ["index.html", "touch.html", "privacy.html"]) {
  const html = read(page);
  assert.doesNotMatch(html, /<script(?![^>]*\ssrc=)/, `${page}: inline script`);
  assert.doesNotMatch(html, /\son[a-z]+=/, `${page}: inline handler`);
}
console.log("csp.spec: ok");
