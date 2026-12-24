// The service worker's offline copy: it holds every file the two pages load,
// and it serves both pages under the addresses the deployed site uses, which
// redirects `/touch.html` to `/touch` and `/index.html` to `/`.

import assert from "node:assert";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const here = path.dirname(fileURLToPath(import.meta.url));
const ORIGIN = "https://confy.test";
const read = (f) => readFileSync(path.join(here, f), "utf8");

const store = new Map();
const cache = {
  put: async (key, res) => void store.set(new URL(key.url ?? key, `${ORIGIN}/`).href, res),
};
const caches = {
  open: async () => cache,
  match: async (key, { ignoreSearch } = {}) => {
    const url = new URL(key.url ?? key);
    if (ignoreSearch) url.search = "";
    return store.get(url.href)?.clone();
  },
};
let online = true;
async function fetch(req) {
  if (!online) throw new TypeError("offline");
  const { pathname } = new URL(req.url ?? req, `${ORIGIN}/`);
  const res = new Response(`body of ${pathname}`, { headers: { "content-type": "text/html" } });
  if (pathname.endsWith(".html")) Object.defineProperty(res, "redirected", { value: true });
  return res;
}
const handlers = {};
const self = {
  addEventListener: (name, fn) => (handlers[name] = fn),
  skipWaiting: async () => {},
};
vm.runInNewContext(read("sw.js"), { self, caches, fetch, location: { origin: ORIGIN }, URL, Response });

let installed;
handlers.install({ waitUntil: (p) => (installed = p) });
await installed;

for (const page of ["index.html", "touch.html"]) {
  for (const [, file] of read(page).matchAll(/(?:src|href)="(\.\/[^"]+)"/g)) {
    assert.ok(store.has(new URL(file, `${ORIGIN}/`).href), `${page} loads ${file}, which is not cached`);
  }
}

online = false;
async function open(address, mode = "navigate") {
  let answer;
  const request = { url: ORIGIN + address, method: "GET", mode };
  handlers.fetch({ request, respondWith: (p) => (answer = p) });
  return answer;
}
for (const [address, body] of [
  ["/", "body of /"],
  ["/?ui=desktop", "body of /"],
  ["/index.html", "body of /index.html"],
  ["/touch.html", "body of /touch.html"],
  ["/touch.html?ui=touch", "body of /touch.html"],
  ["/touch", "body of /touch.html"],
  ["/touch?ui=touch", "body of /touch.html"],
]) {
  const res = await open(address);
  assert.equal(await res.text(), body, address);
  assert.equal(res.redirected, false, `${address} is a redirected response`);
  assert.equal(res.headers.get("content-type"), "text/html");
}
assert.equal((await open("/nothing")).type, "error");
assert.equal((await open("/touch", "cors")).type, "error");

console.log("sw.spec.mjs: ok");
