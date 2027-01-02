import test from "node:test";
import assert from "node:assert/strict";
import { setImmediate } from "node:timers/promises";
import { browser, failure, until } from "./ui/dom.mjs";
import { render as consolePage } from "../web/js/pages/console.js";
import { render as jobsPage } from "../web/js/pages/jobs.js";
import { mountPlanner } from "../web/js/import.js";
import { reportError, trimSlashes } from "../web/js/util.js";

const xbox = "/api/consoles/1";
const job = { id: 41, title: "Transfer", started: 1, status: "failed", pct: 35, step: "Copying" };
const plan = {ok:true, console:"Test", entries:[], destinations:[], problems:[],
  capacity:{available_bytes:1024, upload_bytes:300, reserve_bytes:20}};

async function consoleView(t, state = "online") {
  const b = browser(t);
  b.routes.set("/api/consoles", [{id:1, name:"Test", game_paths:["Hdd1/Games"]}]);
  b.routes.set("/api/libraries", []);
  b.routes.set(xbox+"/status", {state});
  b.routes.set(xbox+"/inventory?library=0", {items:[], console_games:[], scanned:true});
  await consolePage(b.root, b.ctx);
  await until(() => b.$("#g-scan") && !b.$("#c-check").disabled);
  return b;
}

test("offline inventory stays readable and live actions require a successful recheck", async t => {
  const { $, routes, opened } = await consoleView(t, "offline");
  assert.ok($("#g-scan").disabled);
  assert.ok($("#c-folder").disabled);
  routes.set(xbox+"/status", failure("No route"));
  $("#c-check").click();
  await until(() => !$("#c-check").disabled);
  assert.ok($("#g-scan").disabled);
  routes.set(xbox+"/status", {state:"online"});
  $("#c-check").click();
  await until(() => !$("#g-scan").disabled);
  routes.set(xbox+"/scan", {job:12});
  $("#g-scan").click();
  await until(() => opened[0] === 12);
});

test("FTP browse ignores a late listing after disconnect and restores cached games", async t => {
  const { $, routes } = await consoleView(t);
  const pending = Promise.withResolvers();
  routes.set(xbox+"/ls?path=%2F", () => pending.promise);
  $("[data-tab=browse]").click();
  await until(() => $("#c-body").textContent.includes("Connecting"));
  routes.set(xbox+"/status", {state:"offline"});
  $("#c-check").click();
  await until(() => $("#g-scan"));
  pending.resolve({path:"/stale", entries:[]});
  await setImmediate();
  assert.equal(sessionStorage.getItem("console-path"), null);
  assert.ok($("#g-scan").disabled);
});

test("folder send uses only the newest plan and recovers after a rejected start", async t => {
  const { $, routes, opened, calls } = await consoleView(t);
  routes.set("/api/fs/browse?path=", {path:"/source", dirs:[]});
  routes.set("/api/import/scan", {candidates:[{id:2, name:"Test", content_kind:"game", kind:"iso"}]});
  const pending = Promise.withResolvers();
  routes.set(xbox+"/send/plan", () => pending.promise);
  $("#c-folder").click();
  await until(() => $("#pk-ok") && !$("#pk-ok").disabled);
  $("#pk-ok").click();
  await until(() => $(".ff"));
  $(".ff").click();
  $("#ff-go").click();
  await until(() => $("#sd-go"));
  assert.ok($("#sd-go").disabled);
  routes.set(xbox+"/send/plan", plan);
  $("#sd-repair").click();
  await until(() => !$("#sd-go").disabled);
  pending.resolve({...plan,ok:false});
  await setImmediate();
  assert.equal($("#sd-go").disabled, false);
  routes.set(xbox+"/send/start", failure("Console busy"));
  $("#sd-go").click();
  assert.ok($("#sd-go").disabled);
  await until(() => $("#sd-plan").textContent.includes("Console busy"));
  assert.equal($("#sd-go").disabled, false);
  routes.set(xbox+"/send/start", {job:42});
  $("#sd-go").click();
  await until(() => opened.length);
  assert.equal(calls.at(-1).body.repair, true);
  assert.equal(calls.at(-1).body.replace, false);
  assert.deepEqual(opened, [42]);
});

test("a deselected import invalidates the pending preview before the debounce expires", async t => {
  const { $, routes, root, calls } = browser(t);
  routes.set("/api/libraries", [{id:1, name:"Games",kind:"god",paths:[{id:2,writable:true,health:{online:true}}]}]);
  routes.set("/api/settings", {});
  const pending = Promise.withResolvers();
  routes.set("/api/import/plan", () => pending.promise);
  let source = {select:[1]};
  const planner = await mountPlanner(root,{sourceBody:() => source});
  source = null;
  planner.refresh();
  pending.resolve(plan);
  await setImmediate();
  assert.ok($("#pl-go").disabled);
  await untilPlan();
  assert.ok($("#pl-go").disabled);
  source = {select:[2]};
  routes.set("/api/import/plan", plan);
  routes.set("/api/import/start", failure("Storage offline"));
  planner.refresh();
  await untilPlan();
  $("#pl-go").click();
  await until(() => $("#pl-plan").textContent.includes("Storage offline"));
  assert.deepEqual(calls.at(-1).body.select,[2]);
  assert.equal($("#pl-go").disabled,false);
  function untilPlan() { return new Promise(resolve => setTimeout(resolve,250)); }
});

function history(t, recovery) {
  const b = browser(t);
  b.routes.set("/api/jobs",[job]);
  b.routes.set("/api/jobs/41?from=0",{job, from:0, next:1, events:[]});
  b.routes.set("/api/jobs/41/recovery",recovery);
  return b;
}

test("retry plans use original item indices and never start after failed checks", async t => {
  const { $, routes, root, ctx, opened, calls } = history(t,{items:[{name:"Test",index:8,state:"failed"}]});
  const path = "/api/jobs/41/retry/8";
  await jobsPage(root,ctx,"41");
  await until(() => $(".check-retry"));
  routes.set(path+"/plan",failure("Missing source"));
  $(".check-retry").click();
  await until(() => !$(".check-retry").disabled);
  assert.match($(".retry-detail").textContent,/Missing source/);
  assert.equal($(".start-retry"),null);
  routes.set(path+"/plan",{...plan,ok:false,problems:["Conflict"]});
  $(".check-retry").click();
  await until(() => $(".start-retry"));
  $(".start-retry").click();
  assert.equal(calls.at(-1).url,path+"/plan");
  routes.set(path+"/plan",plan);
  routes.set(path+"/start",failure("Offline"));
  $(".check-retry").click();
  await until(() => $(".start-retry"));
  $(".start-retry").click();
  await until(() => !$(".check-retry").disabled);
  assert.match($(".retry-detail").textContent,/Offline/);
  routes.set(path+"/start",{job:43});
  $(".check-retry").click();
  await until(() => $(".start-retry"));
  $(".start-retry").click();
  await until(() => opened.length);
  assert.deepEqual(opened,[43]);
});

test("terminal event during history load forces a fresh list and artwork retries stay separate", async t => {
  const { $, routes, root, ctx, opened, calls } = history(t,{items:[],covers:1});
  const first = Promise.withResolvers();
  routes.set("/api/jobs", () => first.promise);
  const rendering = jobsPage(root,ctx,"41");
  await until(() => $("#job-recovery button"));
  routes.set("/api/jobs",[job]);
  first.resolve([{...job,status:"running"}]);
  await rendering;
  assert.match($("#job-list").textContent,/failed/);
  routes.set("/api/jobs/41/artwork",failure("Scan Aurora"));
  $("#job-recovery button").click();
  await until(() => !$("#job-recovery button").disabled);
  assert.match($("#toasts").textContent,/Scan Aurora/);
  routes.set("/api/jobs/41/artwork",{job:44});
  $("#job-recovery button").click();
  await until(() => opened.length);
  assert.deepEqual(opened,[44]);
  assert.ok(calls.filter(c=>c.method === "POST").every(c=>c.url.endsWith("/artwork")));
});

test("errors render as text and path cleanup preserves inner slashes", t => {
  const { $ } = browser(t);
  reportError(new Error("<img src=x>"));
  reportError(null);
  assert.equal($("#toasts img"),null);
  assert.match($("#toasts").textContent,/Action failed/);
  for (const value of ["", "/", "///"]) assert.equal(trimSlashes(value),"");
  assert.equal(trimSlashes("///Games//A///"),"Games//A");
});

test("a failed result renderer or recovery callback does not replay a finished job", async t => {
  const { routes, calls, root, $ } = browser(t);
  const { followJob } = await import("../web/js/jobs.js");
  routes.set("/api/jobs/41?from=0", {job,from:0,next:1,events:[{type:"result"}]});
  let finished = 0;
  const follower = followJob(41,root,{
    onResult() { throw new Error("Result failed"); },
    async onEnd() { finished++; throw new Error("Recovery failed"); },
  });
  await setImmediate();
  await new Promise(resolve => requestAnimationFrame(resolve));
  assert.match($(".jp-log").textContent,/Result failed/);
  assert.match($(".jp-log").textContent,/Recovery failed/);
  assert.equal(finished,1);
  assert.equal(calls.length,1);
  follower.close();
});

test("opening and renaming an FTP folder re-lists the current path after each write", async t => {
  const { $, routes, calls } = await consoleView(t);
  routes.set(xbox+"/ls",{path:"/Hdd1",entries:[{name:"Old",is_dir:true}]});
  $("[data-tab=browse]").click();
  await until(() => $("[data-ren]"));
  globalThis.prompt = () => "New";
  routes.set(xbox+"/mkdir",{});
  routes.set(xbox+"/rename",{});
  $("#b-new").click();
  await until(() => calls.some(c=>c.url.endsWith("/mkdir")) && $("[data-ren]"));
  await setImmediate();
  $("[data-ren]").click();
  await setImmediate();
  assert.equal(calls.filter(c=>c.url.includes("/ls?")).length,3);
  assert.deepEqual(calls.at(-2).body,{from:"/Hdd1/Old",to:"/Hdd1/New"});
  $("a[data-go]").click();
  await setImmediate();
  assert.match(calls.at(-1).url, /Old/);
});

test("cached game inventory can retry a failure and preview a checksum check", async t => {
  const { $, routes, calls } = await consoleView(t);
  const url = xbox+"/inventory?library=0";
  routes.set(url,failure("Unavailable"));
  $("#g-lib").onchange({target:{value:"0"}});
  await until(() => $("#c-body .err button"));
  const source = {library_id:1,item_id:10,title_id:"12345678",name:"Example",kind:"iso",disc:1,
    discs:1,media_id:"AABBCCDD",available:true,size:9000,relpath:"example.iso"};
  const copy = {title_id:source.title_id,name:"Example",path:"/Hdd1/Games/12345678",
    packages:[{path:"00007000/AABBCCDD",disc:1,media_id:source.media_id,health:null}]};
  routes.set(url,{scanned:true,items:[source],console_games:[copy]});
  sessionStorage.setItem("console-open:12345678","1");
  $("#c-body .err button").click();
  await until(() => $("[data-disc]"));
  routes.set(xbox+"/delete",failure("Locked"));
  $("[data-delete]").click();
  await until(() => $("#toasts").textContent.includes("Locked"));
  $("[data-disc]").click();
  routes.set(xbox+"/send/plan",plan);
  $("#g-verify").click();
  await until(() => $(".checks .notice"));
  assert.equal(calls.at(-1).url,xbox+"/send/plan");
  assert.equal(calls.some(c=>c.url.endsWith("/verify")),false);
});

test("browser drive stops every worker on expired registration and ignores late work", async t => {
  const { routes, calls } = browser(t);
  const agent = await import("../web/js/browser-agent.js");
  window.isSecureContext = true;
  window.showDirectoryPicker = () => {};
  const drive = {id:10, handle:{queryPermission:async () => "granted"}};
  const database = {transaction() {
    const transaction = {objectStore:() => ({getAll:() => ({result:[drive]})})};
    queueMicrotask(() => transaction.oncomplete());
    return transaction;
  }};
  globalThis.indexedDB = {open() {
    const request = {result:database};
    queueMicrotask(() => request.onsuccess());
    return request;
  }};
  const late = Promise.withResolvers();
  let count = 0;
  routes.set("/api/browser-agent/10/poll", () => {
    if (++count === 1) return new Response(null,{status:401});
    return late.promise;
  });
  await agent.resume();
  await until(() => agent.drives()[0]?.state === "error");
  late.resolve({job:1});
  await setImmediate();
  assert.equal(calls.length,3);
  assert.match(agent.drives()[0].message,/Connect it again/);
});
