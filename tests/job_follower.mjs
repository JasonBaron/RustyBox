// Run with: node tests/job_follower.mjs
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

let resolveApi;
let requested;
globalThis.testApi = (url) => new Promise(resolve => { requested = url; resolveApi = resolve; });
const source = (await readFile(new URL('../web/js/jobs.js', import.meta.url), 'utf8'))
  .replace('import { api, esc, fmtBytes } from "./util.js";', 'const api = globalThis.testApi; const esc = String; const fmtBytes = String;');
const { followJob, transferOptions, transferValues } = await import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`);
const eligible = {actions:{artwork:true},entries:[{title_id:"ABCDEF12",cover_rom:7,retry_bytes:123},{title_id:"ABCDEF12",cover_rom:7}]};
assert.match(transferOptions(eligible), /1 matched title\./);
assert.match(transferOptions(eligible), /24 hours/);
assert.match(transferOptions(eligible,{artwork:"missing"}), /value="missing" selected/);
assert.match(transferOptions({...eligible,actions:{}}), /class="artwork-mode" disabled/);
assert.deepEqual(transferValues({querySelector:()=>null}), {artwork:"off",retain_god:false});
const streams = [];
globalThis.EventSource = class {
  constructor(url) { this.url = url; streams.push(this); }
  addEventListener(name, callback) { this[name] = callback; }
  close() { this.closed = true; }
};
const timers = new Map();
globalThis.setTimeout = fn => { timers.set(1, fn); return 1; };
globalThis.clearTimeout = id => timers.delete(id);
globalThis.requestAnimationFrame = () => 42;
globalThis.cancelAnimationFrame = () => {};
const elements = new Map();
const container = { querySelector(selector) {
  if (!elements.has(selector)) elements.set(selector, {
    classList:{toggle(){},remove(){},add(){}},style:{},parentElement:{},setAttribute(){},
  });
  return elements.get(selector);
}};
const snapshot = {job:{title:'Test',status:'running',step:'Copying',pct:10},from:200,next:201,events:[{type:'log',msg:'Hello'}]};
let follower = followJob(1, container);
resolveApi(snapshot);
await Promise.resolve();
assert.equal(streams[0].url, '/api/jobs/1/events?from=201');
streams[0].onmessage({lastEventId:'202',data:JSON.stringify({
  type:'upload',file:'Data0002',item:'1 of 2 · Mafia II',attempt:1,rate:4194304,
  file_done:10,file_bytes:70,item_done:210,item_bytes:400,file_seconds:12,item_seconds:1605,batch_seconds:3830,
})});
assert.equal(elements.get('.jp-file-eta').textContent, '12s');
assert.equal(elements.get('.jp-item-eta').textContent, '26m 45s');
assert.equal(elements.get('.jp-batch-eta').textContent, '1h 3m');
assert.equal(elements.get('.jp-rate').textContent, '4.0 MiB/s average');
streams[0].onmessage({lastEventId:'203',data:JSON.stringify({
  type:'upload',file:'Data0005',item:'1 of 1 · Star Wars',attempt:1,rate:3984590,single_item:true,
  file_done:88,file_bytes:163,item_done:901,item_bytes:6800,file_seconds:20,item_seconds:1579,batch_seconds:1579,
})});
assert.equal(elements.get('.jp-file-eta').textContent, '20s');
assert.equal(elements.get('.jp-item-eta').textContent, '26m 19s');
assert.equal(elements.get('.jp-batch-label').textContent,'Estimated upload finish');
assert.notEqual(elements.get('.jp-batch-eta').textContent,'26m 19s');
streams[0].onerror();
assert.equal(timers.size, 1);
follower.close();
assert.equal(timers.size, 0);

follower = followJob(2, container);
resolveApi(snapshot);
await Promise.resolve();
streams[1].onmessage({lastEventId:'212',data:JSON.stringify({type:'step',msg:'Latest'})});
streams[1].onerror();
const catchingUp = timers.get(1)();
assert.equal(requested, '/api/jobs/2?from=212');
follower.close();
resolveApi({ ...snapshot, events:[{type:'step',msg:'stale'}] });
await catchingUp;
assert.equal(elements.get('.jp-step').textContent,'Latest');
assert.equal(timers.size, 0);
assert.ok(streams.every(s => s.closed));

let finished = 0;
follower = followJob(3,container,{onEnd:()=>finished++});
resolveApi({...snapshot,job:{...snapshot.job,status:'done'},log_expired:false,
  earlier:[{type:'step',msg:'Early step'},{type:'log',msg:'First file verified'}]});
await Promise.resolve();
assert.equal(finished,1);
let exported;
globalThis.document = {createElement:()=>({click(){}})};
URL.createObjectURL = blob => { exported = blob; return 'blob:mock'; };
elements.get('.jp-export').onclick();
const body = await exported.text();
assert.match(body,/Early step\nFirst file verified\nHello/);
assert.doesNotMatch(body,/Earlier events expired/);
assert.equal(streams.length,2, 'completed job does not replay history over SSE');
follower.close();
console.log('Job cursor, completed replay, navigation and reconnect checks passed');
