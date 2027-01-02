import { createRequire } from "node:module";
import { setTimeout as delay } from "node:timers/promises";
import assert from "node:assert/strict";

const { JSDOM } = createRequire(import.meta.url)("jsdom");

export async function until(check) {
  for (let i = 0; i < 100; i++) {
    await delay(10);
    if (check()) return;
  }
  assert.fail(`Timed out waiting for ${check}`);
}

export function browser(t, html = '<main></main><div id="toasts"></div>') {
  const dom = new JSDOM(html, { url: "http://localhost/#help", pretendToBeVisual: true });
  const { window } = dom;
  window.scrollTo = () => {};
  Object.assign(globalThis, {window});
  for (const name of ["document", "sessionStorage", "localStorage", "location", "history",
    "MutationObserver", "HTMLElement", "requestAnimationFrame", "cancelAnimationFrame"]) {
    globalThis[name] = window[name];
  }
  const $ = selector => document.querySelector(selector);
  const routes = new Map(), calls = [], opened = [], unexpected = [];
  const ctx = {params:new URLSearchParams(), leave: [], openJob: id => opened.push(id)};
  globalThis.fetch = async (url, options) => {
    const body = options.body && JSON.parse(options.body);
    calls.push({url, body, method: options.method});
    const route = routes.has(url) ? url : url.split("?")[0];
    if (!routes.has(route)) {
      unexpected.push(url);
      throw new Error("Unexpected request " + url);
    }
    const handler = routes.get(route);
    const data = typeof handler === "function" ? await handler(body) : handler;
    return data instanceof Response ? data : Response.json(data);
  };
  t.after(() => {
    ctx.leave.splice(0).forEach(fn => fn());
    window.close();
    assert.deepEqual(unexpected, []);
  });
  return { $, ctx, root: $("main"), routes, calls, opened };
}

export function failure(message) {
  return Response.json({message}, {status: 503});
}
