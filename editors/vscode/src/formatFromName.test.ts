import { test } from "node:test";
import assert from "node:assert";
import { formatFromName } from "./formatFromName.ts";

test("extensions match in any case", () => {
  const names = ["SETTINGS.JSON", "a.JsonC", "B.YAML", "c.Yml", "d.TOML"];
  assert.deepStrictEqual(names.map(formatFromName), ["json", "json", "yaml", "yaml", "toml"]);
});
