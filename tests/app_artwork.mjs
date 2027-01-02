import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {bestCover} from "../web/js/app-artwork.js";

const catalog = JSON.parse(readFileSync(new URL("../web/app-covers/catalog.json",import.meta.url)));
for (const {id,name,aliases} of catalog) {
  for (const n of [name,...aliases]) assert.equal(bestCover("/Hdd1/Apps/"+n,catalog),id);
}
assert.equal(bestCover("/Hdd1/Apps/unlisted",catalog),"homebrew");
assert.equal(bestCover("/Hdd1/Apps/AnyLink 360 Manager",catalog),"anylink360manager");
console.log(catalog.length+" application covers and aliases passed");
