// Guards for host state that must not outlive the document or popup it belongs
// to (audit L2, L4, L6, M11, M13). The behavior was checked in a browser; the
// hosts need a DOM and the wasm core, so these are source assertions, like
// `sample-strict-json.spec.mjs`.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

const here = path.dirname(fileURLToPath(import.meta.url));
const read = (f) => readFileSync(path.join(here, f), "utf8");
const body = (src, name) => src.match(new RegExp(`^(?:async )?function ${name}\\([\\s\\S]*?\\n\\}`, "m"))?.[0] ?? "";
let failures = 0;
function check(name, cond) {
  console.log(`  ${cond ? "✓" : "✗"} ${name}`);
  if (!cond) failures++;
}

const ui = read("ui.ts");
const touch = read("touch/app.ts");
const crumbs = read("breadcrumb.ts");

check("desktop openText clears the search box", /setSearchText\(""\)/.test(body(ui, "openText")));
check("touch openText clears the search box", /searchInput\.value = ""/.test(body(touch, "openText")));
check("a VS Code reload applies the search again", /SetFilter: search/.test(body(ui, "reloadFromHost")));
const ext = body(ui, "openExternalEdit");
const guard = ext.indexOf('if (!modal.classList.contains("hidden")) return;');
check("an open edit pop-up is not refilled", guard > 0 && guard < ext.indexOf("txt.value = ext.initial"));
check("the empty-document hint is removed when rows return", /querySelector\("\.tree-empty"\)\?\.remove\(\)/.test(read("render.ts")));
check("outside click and Escape unfreeze the breadcrumb", (crumbs.match(/^ +dismissMenu\(\);/gm) ?? []).length === 4);
check("Open-with URLs are deduplicated only during a cold start", /coldStartUrls = null;\n\}\n\nvoid main\(\);/.test(touch));

console.log(failures === 0 ? "\nAll checks passed." : `\n${failures} check(s) failed.`);
process.exit(failures === 0 ? 0 : 1);
