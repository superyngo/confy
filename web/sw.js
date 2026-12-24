// confy PWA service worker — network-first with cache fallback.
//
// Strategy: every same-origin GET goes to the network (so a fresh deploy is
// picked up immediately, matching the push-to-main → Cloudflare flow) and the
// successful response is copied into the cache; only when the network fails
// (offline) is the cached copy served. The app shell is precached on install
// so the app works offline after the very first visit.
const CACHE = "confy-shell-v2";
const SHELL = [
  "./",
  "./index.html",
  "./touch.html",
  "./entry-desktop.js",
  "./entry-touch.js",
  "./register-sw.js",
  "./style.css",
  "./ui.js",
  "./touch/style.css",
  "./touch/app.js",
  "./pkg/confy_ffi.js",
  "./pkg/confy_ffi_bg.wasm",
  "./manifest.webmanifest",
  "./icons/icon-192.png",
  "./icons/icon-512.png",
  "./schema-sample.json",
];

// The site answers `/touch.html` with a redirect to `/touch`. A browser refuses
// a redirected response for a page load, so the cache gets a plain copy.
function plainCopy(res) {
  if (!res.redirected) return res.clone();
  const { body, status, statusText, headers } = res.clone();
  return new Response(body, { status, statusText, headers });
}

async function precache(path) {
  const res = await fetch(path);
  if (!res.ok) throw new Error(`${path}: HTTP ${res.status}`);
  await (await caches.open(CACHE)).put(path, plainCopy(res));
}

async function cached(request) {
  // Navigations carry volatile query strings (?ui=, ?url=) — ignore them when
  // falling back to the cached page.
  const page = request.mode === "navigate";
  const hit = await caches.match(request, { ignoreSearch: page });
  if (hit || !page) return hit;
  // `/touch`, the address after the redirect, is stored as `/touch.html`.
  const url = new URL(request.url);
  return caches.match(`${url.origin}${url.pathname}.html`);
}

self.addEventListener("install", (e) => {
  e.waitUntil(Promise.all(SHELL.map(precache)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (e) => {
  e.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim())
  );
});

self.addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (e.request.method !== "GET" || url.origin !== location.origin) return;
  e.respondWith(
    fetch(e.request)
      .then((res) => {
        if (res.ok) {
          const copy = plainCopy(res);
          caches.open(CACHE).then((c) => c.put(e.request, copy));
        }
        return res;
      })
      .catch(async () => (await cached(e.request)) ?? Response.error())
  );
});
