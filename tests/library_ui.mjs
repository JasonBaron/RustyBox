import { test } from "node:test";
import assert from "node:assert/strict";
import { setImmediate, setTimeout as delay } from "node:timers/promises";
import { browser, failure, until } from "./ui/dom.mjs";
import { openSend } from "../web/js/import.js";
import { openConvert } from "../web/js/convert.js";
import { installLocal } from "../web/js/install.js";
import { render as updates } from "../web/js/pages/updates.js";
import { render as content } from "../web/js/pages/content.js";
import { render as games } from "../web/js/pages/games.js";
import { render as tools } from "../web/js/pages/tools.js";

const plan = {ok:true,entries:[],destinations:[],problems:[]};
const items = [{library_id:1,item_id:7}];
const machines = [{id:1,name:"First"},{id:2,name:"Second"}];

function setup(t) {
  const b = browser(t);
  b.routes.set("/api/libraries",["god","iso","patches"].map((kind,i)=>({
    name:kind,kind,id:i+1,paths:[{id:4,path:"/files",writable:true,health:{online:true}}]
  })));
  b.routes.set("/api/consoles",machines);
  b.routes.set("/api/romm",{configured:false});
  b.routes.set("/api/settings",{});
  return b;
}

test("a failed callback after a successful library copy cannot submit the job twice", async t => {
  const { $, routes, calls } = setup(t);
  routes.set("/api/import/plan",plan);
  routes.set("/api/import/start",{job:5});
  await openSend({items,onStarted:async () => { throw new Error("Navigation failed"); }});
  await until(() => !$("#pl-go").disabled);
  const button = $("#pl-go");
  button.click();
  button.click();
  await until(() => $("#toasts").textContent.includes("Navigation failed"));
  assert.equal(calls.filter(c=>c.url.endsWith("/start")).length,1);
  assert.equal($("#sd-body"),null);
});

test("conversion uses the selected operation and writable destination", async t => {
  const { $, routes, calls, opened, ctx } = setup(t);
  routes.set("/api/convert/plan", plan);
  routes.set("/api/convert/start", {job:9});
  await openConvert({items,ops:["iso_to_god","god_to_iso"],onStarted:ctx.openJob});
  await until(() => !$("#cv-go").disabled);
  $("#cv-op").value = "god_to_iso";
  for (const id of ["op","lib","path","layout","over"]) {
    $("#cv-"+id).dispatchEvent(new window.Event("change"));
    assert.ok($("#cv-go").disabled);
    await until(() => !$("#cv-go").disabled);
  }
  $("#cv-go").click();
  await until(() => opened.length);
  assert.deepEqual(opened,[9]);
  assert.equal(calls.at(-1).body.dest_library_id,2);
  assert.equal(calls.at(-1).body.op,"god_to_iso");
});

test("create ISO from a folder shows plan errors and blocks Start", async t => {
  const { $, routes, root, ctx } = setup(t);
  routes.set("/api/fs/browse",{path:"/game",dirs:[]});
  routes.set("/api/convert/plan",failure("Folder unavailable"));
  await tools(root,ctx);
  $("#mk").click();
  await until(() => !$("#pk-ok").disabled);
  $("#pk-ok").click();
  await until(() => $("#cv-plan")?.textContent.includes("Folder unavailable"));
  assert.ok($("#cv-go").disabled);
});

test("local install invalidates the plan when the destination changes", async t => {
  const { $, routes, ctx, calls } = setup(t);
  routes.set("/api/content/install/plan",{dest:"Games",plan:{...plan,files:[],warnings:[]}});
  await installLocal(3,{id:20,name:"Tools"},ctx);
  await until(() => !$("#il-go").disabled);
  $("#il-dest").value = "Apps";
  $("#il-dest").oninput();
  assert.ok($("#il-go").disabled);
  await delay(400);
  assert.equal(calls.at(-1).body.local.dest,"Apps");
  routes.set("/api/content/install/plan",failure("Read only"));
  $("#il-c").onchange();
  await until(() => $("#il-plan").textContent.includes("Read only"));
  assert.ok($("#il-go").disabled);
});

test("title update plan for an old console cannot enable install on a different console", async t => {
  const { $, routes, root, ctx } = setup(t);
  routes.set("/api/updates/local",{updates:[{path_id:4,tu:{name:"Update",relpath:"test.tu"}}]});
  const old = Promise.withResolvers();
  routes.set("/api/updates/install/plan",()=>old.promise);
  await updates(root,ctx);
  await until(() => $("#l-all"));
  $("#u-lib").dispatchEvent(new window.Event("change"));
  await until(() => $("#l-all"));
  $("#l-all").click();
  $("#l-install").click();
  await until(() => $("#ui-go"));
  routes.set("/api/updates/install/plan",failure("Second is offline"));
  $("#ui-c").value = "2";
  $("#ui-c").onchange();
  await until(() => $("#ui-plan").textContent.includes("offline"));
  old.resolve(plan);
  await setImmediate();
  assert.ok($("#ui-go").disabled);
  $("#ui-no").click();
  $("#x-q").value="ABCDEF01";
  $("#x-q").onkeydown({key:"Enter"});
  await until(() => $("#x-out").textContent.includes("ABCDEF01"));
});

test("content filters refresh independently of console and local health", async t => {
  const { $, routes, root, ctx, calls } = setup(t);
  routes.set("/api/content/status",{counts:{trainers:1}});
  routes.set("/api/romm",{});
  routes.set("/api/content",{items:[],total:62});
  routes.set("/api/content/check",{});
  routes.set("/api/consoles/1/status",{state:"offline"});
  routes.set("/api/consoles/2/status",{state:"online"});
  routes.set("/api/content/xbox/scan",{});
  await content(root,ctx);
  await until(() => $("#c-more"));
  $("#c-more").click();
  await setImmediate();
  assert.ok(calls.some(c=>c.url.includes("offset=60")));
  $("#c-console").value="2";
  $("#c-console").onchange();
  await until(() => $("#c-connection").textContent.includes("online"));
  $("#c-filter").onchange();
  $("#c-xfilter").onchange();
  $("#c-owned").click();
  $("#c-q").value = "Title";
  $("#c-q").dispatchEvent(new window.Event("input"));
  await delay(400);
  assert.match(calls.at(-1).url,/q=Title&owned=true/);
  $("[data-kind=mods]").click();
  await until(() => calls.some(c=>c.url.includes("kind=mods")));
});

test("game filter reloads with the current search term", async t => {
  const { $, routes, root, ctx, calls } = setup(t);
  routes.set("/api/igdb/status",{configured:false});
  routes.set("/api/games",{games:[]});
  await games(root,ctx);
  $("#g-q").value = "Test Game";
  $("#g-q").dispatchEvent(new window.Event("input"));
  await delay(400);
  assert.match(calls.at(-1).url,/q=Test%20Game/);
});

test("import scans the normalized library path and keeps a failed scan visible", async t => {
  const { render } = await import("../web/js/pages/import.js");
  const { $, root, ctx, routes, calls } = setup(t);
  routes.set("/api/libraries/1/paths/4/dirs",{path:"Games",dirs:[]});
  routes.set("/api/import/scan",failure("Path unavailable"));
  await render(root,ctx);
  $('input[name=src][value=drive]').click();
  $("#src-rel").value = "//Games//";
  $("#src-browse").click();
  await until(() => $("#lf-path").textContent === "/Games");
  assert.match(calls.at(-1).url,/path=Games$/);
  $("#lf-ok").click();
  await setImmediate();
  $("#src-rel").value = " /Games/ ";
  await $("#src-scan").onclick();
  assert.equal(calls.at(-1).body.source.rel,"Games");
  assert.match($("#toasts").textContent,/Path unavailable/);
});

test("comparison displays errors without opening a copy dialog", async t => {
  const { render } = await import("../web/js/pages/compare.js");
  const { $, root, ctx, routes } = setup(t);
  routes.set("/api/compare",failure("Source offline"));
  for (const id of [1,2]) routes.set("/api/libraries/"+id+"/duplicates",{groups:[]});
  await render(root,ctx);
  $("#go").click();
  await until(() => $("#out").textContent.includes("Source offline"));
  assert.equal($("#pl-go"),null);
});

test("Wanted reports lookup and blocklist errors, then allows a clean retry", async t => {
  const { render } = await import("../web/js/pages/wanted.js");
  const { $, root, ctx, routes } = setup(t);
  routes.set("/api/wanted",{items:[],ready:true});
  routes.set("/api/wanted/lookup",failure("Lookup offline"));
  routes.set("/api/grab/blocklist",{blocked:[{id:9,title:"Example"}]});
  routes.set("/api/grab/blocklist/9",failure("Still blocked"));
  routes.set("/api/grab/config",failure("Setup unavailable"));
  sessionStorage.setItem("wanted-open-setup","1");
  await render(root,ctx);
  await until(() => $("#toasts").textContent.includes("Setup unavailable"));
  $("#w-add").click();
  $("#ad-q").value = "Example";
  $("#ad-q").onkeydown({key:"Enter"});
  await until(() => $("#ad-out").textContent.includes("Lookup offline"));
  $("#ad-no").click();
  $("[data-tab=blocklist]").click();
  await until(() => $("[data-un]"));
  $("[data-un]").click();
  await until(() => $("#toasts").textContent.includes("Still blocked"));
  assert.equal($("[data-un]").disabled,false);
  routes.set("/api/grab/blocklist/9",{});
  routes.set("/api/grab/blocklist",{blocked:[]});
  $("[data-un]").click();
  await until(() => $("#w-body").textContent.includes("Nothing is blocked"));
});

test("torrent folder paging and offline state only read the catalog", async t => {
  const { render } = await import("../web/js/pages/torrents.js");
  const { $, root, ctx, routes, calls } = setup(t);
  routes.set("/api/torrents/status",{dirs:[{index:0,path:"/one",online:true,count:101},{index:1,path:"/two",online:false}]});
  routes.set("/api/torrents/files",{files:[],total:101,all:101});
  routes.set("/api/grab/activity",{grabs:[]});
  await render(root,ctx);
  $("#t-more").click();
  await until(() => calls.some(c=>c.url.includes("limit=300")));
  $("#t-dir").value = "1";
  $("#t-dir").dispatchEvent(new window.Event("change"));
  assert.match($("#t-list").textContent,/available right now/);
  assert.ok(calls.every(c=>c.method === "GET"));
});

test("Xbox folder import requires a new review after selecting optional RomM storage", async t => {
  const { $, routes, calls, opened, root, ctx } = setup(t);
  routes.set("/api/romm",{configured:true});
  const preview = {title_id:"4D530805",disc:1,files:2,bytes:1000,required:3000,output:"/files/4D530805"};
  routes.set("/api/consoles/1/xex/plan",preview);
  routes.set("/api/consoles/1/xex/start",{job:15});
  await tools(root,ctx);
  const button = $("#xex-import button");
  $("#xex-import input[name=source]").value = "/Hdd1/Games/Test";
  button.click();
  await until(()=>button.textContent==="Start import");
  assert.equal(calls.at(-1).body.romm,false);
  $("#xex-import input[name=romm]").click();
  assert.equal(button.textContent,"Review import");
  button.click();
  await until(()=>button.textContent==="Start import");
  assert.equal(calls.at(-1).body.romm,true);
  button.click();
  button.click();
  await until(()=>opened.length===1);
  assert.deepEqual(calls.at(-1).body.reviewed,preview);
  assert.equal(calls.filter(c=>c.url.endsWith("/xex/start")).length,1);
});
