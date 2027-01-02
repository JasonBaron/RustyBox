import assert from "node:assert/strict";
import { constants, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { findTool, generate } from "../scripts/app-covers.mjs";

const attempts = [];
function missing(path, mode) {
  assert.equal(mode, constants.X_OK);
  attempts.push(path);
  throw Object.assign(new Error("missing"), {code: "ENOENT"});
}
assert.throws(() => findTool("../magick", missing), /Unsupported/);
assert.throws(() => findTool("magick", missing), /Install magick/);
assert.deepEqual(attempts, ["/usr/bin/magick", "/opt/homebrew/bin/magick", "/usr/local/bin/magick"]);
assert.equal(findTool("magick", path => {
  if (path === "/usr/bin/magick") throw Object.assign(new Error(), {code: "EACCES"});
}), "/opt/homebrew/bin/magick");
assert.throws(() => findTool("magick", () => {throw new Error("disk failure");}), /disk failure/);

const dir = mkdtempSync(join(tmpdir(), "rustybox-covers-"));
try {
  const catalog = JSON.parse(readFileSync(new URL("../web/app-covers/catalog.json", import.meta.url)));
  const outputs = [];
  generate(dir, (path, args, options) => {
    assert.deepEqual(options.env, {PATH: "/usr/bin:/opt/homebrew/bin:/usr/local/bin"});
    assert.equal(options.shell, undefined);
    if (path === "/usr/bin/rsvg-convert") {
      assert.match(options.input, /^<svg /);
      return Buffer.from("rendered");
    }
    assert.equal(path, "/usr/bin/magick");
    assert.equal(options.input.toString(), "rendered");
    outputs.push(args.at(-1));
  }, name => findTool(name, () => {}));
  assert.deepEqual(outputs, catalog.map(item => join(dir, item.id + ".webp")));
  assert.deepEqual(JSON.parse(readFileSync(join(dir, "catalog.json"))), catalog);
} finally {
  rmSync(dir, {recursive: true, force: true});
}
console.log("Artwork tool resolution, child environment and catalog passed");
