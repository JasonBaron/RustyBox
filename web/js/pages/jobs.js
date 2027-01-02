import { api, esc, fmtBytes, fmtTime, toast, reportError } from "../util.js";
import { followJob, showResult, isActive } from "../jobs.js";

export const title = "Jobs";
const PAGE = 25;
const filters = {
  All: () => true, Active: isActive, Failed: (j) => j.status === "failed",
  Completed: (j) => j.status === "done", Cancelled: (j) => j.status === "cancelled",
};

function duration(job) {
  const seconds = Math.max(0, Math.floor((job.finished || Date.now()/1000) - job.started));
  const minutes = Math.floor(seconds / 60);
  return minutes >= 60 ? `${Math.floor(minutes/60)}h ${minutes%60}m`
    : minutes ? `${minutes}m ${seconds%60}s` : `${seconds}s`;
}

async function recovery(box, id, ctx) {
  const base = `/api/jobs/${id}`;
  try {
    const {items,covers,replace} = await api(`${base}/recovery`);
    if (covers && box.isConnected) {
      box.innerHTML = `<div class="card"><b>${covers} Aurora cover${covers === 1 ? "" : "s"} pending</b>
        <p>Run a content scan in Aurora for new games. ${replace ? "Existing covers will be backed up before replacement." : "Existing covers will be kept."} Game files stay in place.</p>
        <button class="btn">Retry artwork only</button></div>`;
      const art = box.querySelector("button");
      art.onclick = async () => {
        art.disabled = true;
        try { const {job} = await api(`${base}/artwork`, {method:"POST"}); ctx.openJob(job); }
        catch(e) { toast(e.message,"err"); art.disabled = false; }
      };
    }
    if (!items.length || !box.isConnected) return;
    box.insertAdjacentHTML("beforeend", `<div class="card retry-panel">
      <h2>Retry a transfer <span class="muted">· ${items.length} unfinished</span></h2>
      <div class="row"><select class="grow" aria-label="Unfinished transfer">${items.length>1 ? `<option value="all">All ${items.length} unfinished items</option>` : ""}${items.map((item, i) =>
        `<option value="${i}">${item.state === "failed" ? "Failed" : "Unfinished"} · ${esc(item.name)}${item.disc ? " · Disc " + item.disc : ""} · ${esc(item.source)}</option>`).join("")}</select>
      <button class="btn check-retry">Review retry</button></div>
      <div class="retry-detail"></div></div>`);
    const q = (s) => box.querySelector(s);
    const select = q("select"), check = q(".check-retry"), detail = q(".retry-detail");
    const describe = () => {
      if (select.value === "all") { detail.textContent = items.map(i=>i.name).join(" · "); return; }
      const item = items[select.value];
      detail.innerHTML = `<p class="mono">${esc(item.source)} → ${esc(item.output)}</p>${item.error ? `<p class="muted">${esc(item.error)}</p>` : ""}`;
    };
    select.onchange = describe;
    describe();
    check.onclick = async () => {
      const path = `${base}/retry/${select.value === "all" ? "all" : items[select.value].index}`;
      check.disabled = select.disabled = true;
      detail.textContent = "Checking source, destination and free space…";
      try {
        const plan = await api(`${path}/plan`, {method:"POST"});
        const cap = plan.capacity;
        const issues = [...plan.problems, ...plan.entries.flatMap(e=>[...e.problems,...e.warnings]), cap.warning].filter(Boolean);
        detail.innerHTML = `<p><b>${esc(plan.console)}</b> · ${fmtBytes(cap.upload_bytes)} estimated upload · ${fmtBytes(cap.reserve_bytes)} reserve · ${cap.available_bytes == null ? "Free space unknown" : fmtBytes(cap.available_bytes) + " free"}</p>
          ${plan.entries.map(e=>`<p class="mono">${esc(e.source_path)} → ${esc(e.output)}</p>`).join("")}
          <p>Replace, repair, artwork and dashboard actions are off. Matching files will be skipped after verification. A conflicting file stops the retry.</p>
          ${issues.map((s) => `<p class="muted">${esc(s)}</p>`).join("")}
          <button class="btn primary start-retry" ${plan.ok ? "" : "disabled"}>Retry ${plan.entries.length === 1 ? "this item" : "all " + plan.entries.length + " items"}</button>`;
        const start = q(".start-retry");
        start.onclick = async () => {
          start.disabled = select.disabled = check.disabled = true;
          try {
            const {job} = await api(`${path}/start`, {method:"POST"});
            ctx.openJob(job);
          } catch (e) {
            detail.textContent = e.message;
            check.disabled = select.disabled = false;
          }
        };
      } catch (e) { detail.textContent = e.message; }
      finally { check.disabled = select.disabled = false; }
    };
  } catch (e) { if (box.isConnected) box.textContent = e.message; }
}

export async function render(root, ctx, arg) {
  const id = /^\d+$/.test(arg) ? Number(arg) : null;
  let jobs = [], page = 0, filter = "All", query = "", closed = false, loading = false;
  let follower, lastFetch = 0, lastRows, lastChips;
  const q = (selector) => root.querySelector(selector);
  root.innerHTML = `
    <div class="page-head row"><div class="grow"><h1>Jobs</h1><div class="muted">Recent jobs and transfer logs</div></div>
    ${id ? '<a class="btn" href="#jobs">Close details</a>' : ""}</div>
    <div id="job-open"></div><div id="job-recovery"></div>
    <div class="card job-history"><div class="row log-controls">
      <div class="fchips grow" id="job-chips"></div>
      <input type="search" class="console-search" placeholder="Search jobs, IDs or errors" aria-label="Search jobs">
      <button class="btn small danger" id="job-remove" disabled>Remove selected</button>
    </div><div id="job-list"></div>
    <div class="row log-controls"><span class="muted grow" id="job-count"></span>
      <button class="btn small" id="job-prev">Previous</button><button class="btn small" id="job-next">Next</button></div></div>`;
  ctx.leave.push(() => { closed = true; follower?.close(); });
  const selected = new Set();
  let removable = [];
  const syncSelection = () => {
    const count = selected.size;
    q("#job-remove").textContent = count ? `Remove selected (${count})` : "Remove selected";
    q("#job-remove").disabled = !count;
    const all = q("#job-all");
    if (all) {
      all.disabled = !removable.length;
      all.checked = !!count && count === removable.length;
      all.indeterminate = !!count && !all.checked;
    }
  };
  async function forget(ids) {
    if (!ids.length || !confirm(`Remove ${ids.length === 1 ? "job #" + ids[0] : ids.length + " jobs"} from history? This permanently removes the selected logs and retry details. Game files and deployment records stay in place.`)) return;
    try {
      await api("/api/jobs/history/remove", {body:{ids}});
      if (closed) return;
      if (ids.includes(id)) { location.hash = "jobs"; return; }
      jobs = jobs.filter(j => !ids.includes(j.id));
      ids.forEach(n => selected.delete(n));
      draw();
    } catch (e) { if (!closed) { toast(e.message, "err"); await refresh(); } }
  }
  q("#job-remove").onclick = () => forget([...selected]);
  const draw = () => {
    const matches = jobs.filter((j) => !query || `#${j.id} ${j.title} ${j.step} ${j.kind} ${j.error?.message || ""}`.toLowerCase().includes(query));
    const chips = Object.entries(filters).map(([name, fn]) =>
      `<button class="fchip ${filter === name ? "on" : ""}" data-f="${name}" aria-pressed="${filter === name}">${name}<small>${matches.filter(fn).length}</small></button>`).join("");
    if (chips !== lastChips) q("#job-chips").innerHTML = lastChips = chips;
    const shown = matches.filter(job => filters[filter](job));
    page = Math.min(page, Math.max(0, Math.ceil(shown.length/PAGE)-1));
    const offset = page * PAGE;
    const visible = shown.slice(offset, offset + PAGE);
    q("#job-count").textContent = shown.length ? `${offset + 1}–${offset + visible.length} of ${shown.length} jobs` : "0 jobs";
    q("#job-prev").disabled = !page;
    q("#job-next").disabled = offset + PAGE >= shown.length;
    removable = visible.filter(j => !isActive(j)).map(j => j.id);
    for (const n of selected) if (!removable.includes(n)) selected.delete(n);
    function controls(j) {
      if (!isActive(j) || !j.transfer) return "";
      const button = (action,label,disabled=false) => `<button class="btn small" data-transfer="${action}" ${disabled?"disabled":""}>${label}</button> `;
      if (j.status !== "queued") return j.transfer === "active" ? button("pause","Pause") : button("resume",j.transfer==="paused"?"Resume":"Undo pause");
      const queue = jobs.filter(k=>k.status==="queued" && k.transfer && k.resources.some(r=>r.startsWith("console:") && j.resources.includes(r))).sort((a,b)=>a.queue_order-b.queue_order);
      const i = queue.indexOf(j);
      return `Queue ${i+1}/${queue.length} ${button("earlier","Earlier",i===0)}${button("later","Later",i===queue.length-1)}`;
    }
    const rows = visible.map((j) => `<tr data-id="${j.id}" class="${id === j.id ? "job-current" : ""}">
      <td>${isActive(j) ? "" : `<input type="checkbox" aria-label="Select job ${j.id}" data-select="${j.id}" ${selected.has(j.id) ? "checked" : ""}>`}</td>
      <td><a href="#jobs/${j.id}">#${j.id}</a></td>
      <td><b>${esc(j.title)}</b><div class="muted">${esc(j.error ? j.error.message.split("\n")[0] : j.step)}</div></td>
      <td><span class="badge ${j.status}">${j.status}</span></td><td>${Math.round(j.pct)}%</td>
      <td class="muted">${fmtTime(j.started)}<div>${duration(j)}</div></td>
      <td>${controls(j)}${isActive(j) ? `<button class="btn small danger" data-stop="${j.id}">Stop</button>` : `<button class="btn small danger" data-forget="${j.id}">Remove</button>`}</td></tr>`).join("");
    if (lastRows !== rows) {
      lastRows = rows;
      q("#job-list").innerHTML = rows ? `<table><thead><tr><th><input type="checkbox" id="job-all" aria-label="Select finished jobs on this page" title="Select finished jobs on this page"></th><th>ID</th><th>Job</th><th>Status</th><th>Progress</th><th>Started / elapsed</th><th></th></tr></thead>
        <tbody>${rows}</tbody></table>` : '<div class="empty">No matching jobs.</div>';
    }
    syncSelection();
  };
  let pendingRefresh = false;
  async function refresh() {
    if (closed) return;
    if (loading) { pendingRefresh = true; return; }
    loading = true;
    try {
      jobs = await api("/api/jobs");
      if (!closed) { lastFetch = Date.now(); draw(); }
    } catch (e) { if (!closed) toast(e.message, "err"); }
    finally { loading = false; }
    if (pendingRefresh) {
      pendingRefresh = false;
      await refresh();
    }
  }
  q("#job-chips").onclick = (e) => {
    const b = e.target.closest("[data-f]");
    if (b) { filter = b.dataset.f; page = 0; draw(); }
  };
  q(".job-history input").oninput = (e) => { query = e.target.value.trim().toLowerCase(); page = 0; draw(); };
  q("#job-prev").onclick = () => { page--; draw(); };
  q("#job-next").onclick = () => { page++; draw(); };
  q("#job-list").onchange = (e) => {
    const box = e.target;
    if (box.id === "job-all") {
      selected.clear();
      if (box.checked) removable.forEach(n => selected.add(n));
      q("#job-list").querySelectorAll("[data-select]").forEach(b => b.checked = box.checked);
    } else if (box.dataset.select) {
      const n = +box.dataset.select;
      box.checked ? selected.add(n) : selected.delete(n);
    }
    syncSelection();
  };
  q("#job-list").onclick = async (e) => {
    if (e.target.closest("input")) return;
    const remove = e.target.closest("[data-forget]");
    if (remove) return forget([+remove.dataset.forget]);
    const row = e.target.closest("tr[data-id]");
    if (!row || e.target.closest("a")) return;
    const control = e.target.closest("[data-transfer]");
    if (control) {
      control.disabled = true;
      try { await api(`/api/jobs/${row.dataset.id}/transfer/${control.dataset.transfer}`,{method:"POST"}); }
      catch (err) { toast(err.message,"err"); }
      finally { control.disabled=false; await refresh(); }
      return;
    }
    const stop = e.target.closest("[data-stop]");
    if (!stop) return ctx.openJob(row.dataset.id);
    if (!confirm("Stop this job? Completed files stay in place.")) return;
    stop.disabled = true;
    try { await api(`/api/jobs/${stop.dataset.stop}/cancel`, { method: "POST" }); }
    catch (err) { toast(err.message, "err"); }
    await refresh();
  };
  ctx.onJobsChanged = (active) => {
    if (closed || loading || !active) return;
    const live = new Map(active.map((j) => [j.id, j]));
    if (Date.now() - lastFetch > 30000 || jobs.filter(isActive).length !== live.size ||
        jobs.some((j) => isActive(j) && !live.has(j.id))) return refresh();
    if (live.size) { jobs = jobs.map((j) => live.get(j.id) || j); draw(); }
  };
  if (id) follower = followJob(id, q("#job-open"), {
    onResult: showResult,
    onEnd: (status) => {
      if (closed) return;
      if (["failed","cancelled","done"].includes(status)) recovery(q("#job-recovery"), id, ctx).catch(reportError);
      if (loading || jobs.some((j) => j.id === id && isActive(j))) refresh().catch(reportError);
    },
  });
  await refresh();
}
