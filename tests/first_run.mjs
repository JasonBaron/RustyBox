import assert from "node:assert/strict";
import { setupGuide } from "../web/js/first-run.js";

const show = options => setupGuide({ libs: [], consoles: [], ...options });
const empty = show({ romm: { configured: false } });
for (const href of ["console", "libraries?setup=local", "settings?section=romm", "settings?section=security"]) {
  assert.ok(empty.includes('href="#' + href + '"'));
}
assert.match(empty, /setup-guide" open/);
assert.match(empty, /Set the server URL/);
assert.equal(show({ mock: true, requested: true }), "");
assert.doesNotMatch(show({ consoles: [{}] }), /setup-guide" open/);
assert.doesNotMatch(show({ libs: [{ kind: "iso", paths: [{}] }] }), /setup-guide" open/);
assert.match(show({ libs: [{ kind: "mods", paths: [{}] }] }), /setup-guide" open/);
assert.match(show({ consoles: [{}], requested: true }), /setup-guide" open/);
assert.match(show({ romm: { configured: true, api: true } }), /API configured/);
assert.match(show({ romm: { configured: true, api: false } }), /Mount mode/);
assert.match(show({ romm: null }), /Status unavailable/);
assert.doesNotMatch(show({ login: true }), /section=security/);
console.log("First-run options passed");
