// Run with: node tests/job_follower.mjs
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

let resolveApi;
globalThis.testApi = () => new Promise(resolve => { resolveApi = resolve; });
const source = (await readFile(new URL('../web/js/jobs.js', import.meta.url), 'utf8'))
  .replace('import { api, esc } from "./util.js";', 'const api = globalThis.testApi; const esc = String;');
const { followJob } = await import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`);
const streams = [];
globalThis.EventSource = class {
  constructor() { streams.push(this); }
  addEventListener() {}
  close() { this.closed = true; }
};
const timers = new Map();
globalThis.setTimeout = fn => { timers.set(1, fn); return 1; };
globalThis.clearTimeout = id => timers.delete(id);
const container = { querySelector: () => ({}) };

// A scheduled reconnect must be cancelled when leaving the page.
let follower = followJob(1, container);
const failed = streams.at(-1).onerror();
resolveApi({ events: [], job: { status: 'running' } });
await failed;
assert.equal(timers.size, 1);
follower.close();
assert.equal(timers.size, 0);

// Leaving while catch-up is in flight must not replay events or schedule another stream.
follower = followJob(2, container);
const catchingUp = streams.at(-1).onerror();
follower.close();
resolveApi({ events: [{ type: 'step', msg: 'stale' }], job: { status: 'running' } });
await catchingUp;
assert.equal(timers.size, 0);
assert.equal(streams.length, 2);
assert.ok(streams.every(s => s.closed));
console.log('Job follower lifecycle checks passed');
