import assert from "node:assert/strict";
import { libraryHealth } from "../web/js/pages/content.js";

const empty = libraryHealth(null, null);
assert.match(empty, /No local validation/);
assert.doesNotMatch(empty, /HTTP 404/);
const result = libraryHealth(
  { paths: 3, affected: 1, checks: 6, warnings: 2, checked: 1000 },
  { unavailable_paths: ["a/<b>.iso", "disc 2.iso"] }
);
assert.match(result, /1 of 3 local files/);
assert.match(result, /2 warnings across 6 install checks/);
assert.match(result, /2 unavailable in RomM/);
assert.match(result, /a\/&lt;b&gt;[.]iso/);
assert.doesNotMatch(result, /<b>[.]iso/);
console.log("Content health checks passed");
