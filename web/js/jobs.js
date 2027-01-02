// Following a job: replays its event log, then streams new events over SSE, and recovers
// from dropped connections by catching up from the plain JSON endpoint.
import { api, esc, fmtBytes, reportError } from "./util.js";

const TERMINAL = ["done", "failed", "cancelled"];
export const isActive = (j) => !TERMINAL.includes(j.status);

export function transferOptions(plan, previous = {}) {
  const eligible = plan.entries.filter(e => e.cover_rom != null);
  const count = new Set(eligible.map(e => e.title_id)).size;
  const available = plan.actions?.artwork && count;
  const help = !plan.actions?.artwork ? "Check the configured Aurora folder for Aurora.xex."
    : !count ? "No matching RomM title. Refresh RomM and index the source files."
    : `${count} matched title${count === 1 ? "" : "s"}. A new title may need an Aurora content scan. Retry just the cover from Jobs.${eligible.length < plan.entries.length ? " Unmatched items are skipped." : ""}`;
  const bytes = plan.entries.reduce((n,e) => n + (e.retry_bytes || 0), 0);
  return `<label class="field">RomM cover art for Aurora
    <select class="artwork-mode" ${available ? "" : "disabled"}>
      <option value="off">Leave covers alone</option>
      <option value="missing" ${available && previous.artwork === "missing" ? "selected" : ""}>Add missing covers</option>
      <option value="replace" ${available && previous.artwork === "replace" ? "selected" : ""}>Add or replace covers and keep backups</option>
    </select><small>${help}</small></label>
    ${bytes ? `<label class="check"><input type="checkbox" class="retain-god" ${previous.retain_god ? "checked" : ""}><span>Keep converted GOD files if the transfer fails<small>About ${fmtBytes(bytes)} if all eligible RomM API transfers fail. Retry within 24 hours. Successful transfers clean up immediately.</small></span></label>` : ""}`;
}
export function transferValues(container) {
  return { artwork: container.querySelector(".artwork-mode")?.value || "off", retain_god: !!container.querySelector(".retain-god")?.checked };
}

const MAX_LINES = 1600;
const PAGE_LINES = 150;

function timeLeft(seconds) {
  if (seconds == null) return "Estimating…";
  if (!seconds) return "Finishing";
  if (seconds < 60) return `${seconds}s`;
  const mins = Math.floor(seconds / 60);
  return mins >= 60 ? `${Math.floor(mins / 60)}h ${mins % 60}m` : `${mins}m ${seconds % 60}s`;
}

export function followJob(jobId, container, { onEnd, onResult } = {}) {
  container.innerHTML = `
    <div class="jobpanel card">
      <div class="head"><b class="jp-title">Job #${esc(jobId)}</b><span class="badge jp-status">Loading</span>
        <span class="grow"></span><span class="jp-percent mono"></span><button class="btn small danger jp-cancel hidden">Cancel</button></div>
      <div class="bar"><i class="jp-bar"></i></div>
      <div class="stepline muted jp-step"></div>
      <section class="jp-upload hidden" aria-label="Upload time remaining">
        <div><span>Current file</span><strong class="jp-file-eta"></strong><small class="jp-file-bytes"></small></div>
        <div><span class="jp-item-label">Current item</span><strong class="jp-item-eta"></strong><small class="jp-item-bytes"></small></div>
        <div><span class="jp-batch-label">Batch upload</span><strong class="jp-batch-eta"></strong><small class="jp-rate"></small></div>
        <small class="muted">Estimated time left to upload. Conversion, verification and the final scan can add time.</small>
      </section>
      <div class="notice err jp-error hidden"></div>
      <div class="jp-results"></div>
      <div class="row log-controls">
        <input type="search" class="console-search grow jp-search" placeholder="Search log" aria-label="Search log">
        <select class="jp-filter" aria-label="Log entries"><option value="">All entries</option><option value="issue">Issues and retries</option><option value="step">Steps</option></select>
        <button class="btn small jp-export">Save log</button>
      </div>
      <div class="row log-controls"><span class="muted grow jp-count"></span>
        <button class="btn small jp-older">Older</button><button class="btn small jp-newer">Newer</button>
        <button class="btn small jp-follow" aria-pressed="true">Following</button></div>
      <div class="log jp-log" role="region" aria-label="Job log" tabindex="0"></div>
    </div>`;
  const q = (s) => container.querySelector(s);
  const log = q(".jp-log");
  const lines = [];
  let cursor = 0, closed = false, ended = false, stream, timer, frame, failures = 0;
  let dropped = false, follow = true, last = 0, status, title;
  const url = `/api/jobs/${jobId}`;
  const setFollow = (value) => {
    follow = value;
    q(".jp-follow").textContent = value ? "Following" : "Jump to latest";
    q(".jp-follow").setAttribute("aria-pressed", String(value));
  };
  function draw() {
    frame = null;
    if (closed) return;
    const query = q(".jp-search").value.trim().toLowerCase();
    const filter = q(".jp-filter").value;
    const matches = lines.filter((e) => (!filter || e[filter]) && (!query || e.msg.toLowerCase().includes(query)));
    last = follow ? matches.length : Math.min(matches.length, Math.max(last, PAGE_LINES));
    const first = Math.max(0, last - PAGE_LINES);
    const fragment = document.createDocumentFragment();
    for (const entry of matches.slice(first, last)) {
      const line = document.createElement("div");
      line.className = entry.issue ? "issue" : entry.step ? "step" : "";
      line.textContent = entry.msg;
      fragment.append(line);
    }
    if (!matches.length) fragment.append(lines.length ? "No matching entries." : "No log entries yet.");
    log.replaceChildren(fragment);
    q(".jp-count").textContent = (matches.length ? `${first + 1}–${last} of ${matches.length}` : "0 entries") + (dropped ? " · Earlier events expired" : "");
    q(".jp-older").disabled = !first;
    q(".jp-newer").disabled = last === matches.length;
    if (follow) log.scrollTop = log.scrollHeight;
  }
  function schedule() {
    if (!frame && !closed) frame = requestAnimationFrame(draw);
  }
  const addLog = (msg, step = false, issue = false) => {
    if (lines.length === MAX_LINES) {
      lines.shift();
      dropped = true;
      if (!follow) last--;
    }
    lines.push({msg, step, issue:issue || /(?:^✗|\b(?:error|failed|failure|retry|retries exhausted|warning|mismatch|unavailable)\b)/i.test(msg)});
    if (follow) schedule();
  };
  log.onscroll = () => {
    if (follow && log.scrollHeight - log.scrollTop - log.clientHeight > 40) setFollow(false);
  };
  q(".jp-follow").onclick = () => { setFollow(!follow); schedule(); };
  q(".jp-older").onclick = () => { setFollow(false); last = Math.max(0, last - PAGE_LINES); draw(); log.scrollTop = 0; };
  q(".jp-newer").onclick = () => { last += PAGE_LINES; draw(); log.scrollTop = 0; };
  q(".jp-search").oninput = q(".jp-filter").onchange = () => { setFollow(true); schedule(); };
  q(".jp-export").onclick = () => {
    const body = [title, status, dropped ? "Earlier events expired" : "", ...lines.map((l) => l.msg)].join("\n");
    const a = document.createElement("a");
    a.href = URL.createObjectURL(new Blob([body], {type:"text/plain"}));
    a.download = `rustybox-job-${jobId}.txt`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  };
  const setStatus = (s) => {
    status = s;
    if (TERMINAL.includes(s)) q(".jp-upload").classList.add("hidden");
    const b = q(".jp-status");
    b.textContent = s;
    b.className = "badge jp-status " + s;
    q(".jp-bar").parentElement.className = "bar " + s;
    q(".jp-cancel").classList.toggle("hidden", TERMINAL.includes(s));
  };
  // A view callback failure must never restart the stream or replay a transfer.
  async function notify(callback, ...args) {
    try { await callback?.(...args); }
    catch (error) { if (!closed) addLog(error?.message || "Job view update failed", false, true); }
  }
  const handle = (ev) => {
    if (ev.type === "step" && /: (Hashing|Verifying) /.test(ev.msg)) {
      // Keep the estimates in place between part files.
      q(".jp-file-eta").textContent = ev.msg.includes(": Hashing ") ? "Hashing" : "Verifying";
      q(".jp-file-bytes").textContent = ev.msg.split("/").pop();
    } else if (["step", "activity", "error"].includes(ev.type)) {
      q(".jp-upload").classList.add("hidden");
    }
    switch (ev.type) {
      case "upload": {
        q(".jp-upload").classList.remove("hidden");
        q(".jp-step").textContent = `${ev.item} · Uploading ${ev.file} · Attempt ${ev.attempt}`;
        q(".jp-file-eta").textContent = timeLeft(ev.file_seconds);
        q(".jp-item-eta").textContent = timeLeft(ev.item_seconds);
        q(".jp-item-label").textContent = ev.single_item ? "Upload remaining" : "Current item";
        q(".jp-batch-label").textContent = ev.single_item ? "Estimated upload finish" : "Batch upload";
        q(".jp-batch-eta").textContent = ev.single_item && Number.isFinite(ev.batch_seconds)
          ? new Date(Date.now() + ev.batch_seconds * 1000).toLocaleTimeString([], {hour:"numeric", minute:"2-digit"})
          : timeLeft(ev.batch_seconds);
        q(".jp-file-bytes").textContent = `${fmtBytes(ev.file_done)} of ${fmtBytes(ev.file_bytes)}`;
        q(".jp-item-bytes").textContent = `${fmtBytes(ev.item_done)} of ${fmtBytes(ev.item_bytes)}`;
        q(".jp-rate").textContent = ev.rate ? `${(ev.rate / 1048576).toFixed(1)} MiB/s average` : "Measuring speed…";
        break;
      }
      case "progress":
        q(".jp-bar").style.width = ev.pct + "%";
        q(".jp-percent").textContent = Math.round(ev.pct) + "%";
        break;
      case "step": q(".jp-step").textContent = ev.msg; addLog("▶ " + ev.msg, true); break;
      case "activity": q(".jp-step").textContent = ev.msg; break;
      case "log": addLog(ev.msg); break;
      case "status": setStatus(ev.status); break;
      case "result": notify(onResult, ev.name, ev.data, q(".jp-results")).catch(reportError); break;
      case "error": {
        const e = q(".jp-error");
        e.classList.remove("hidden");
        e.textContent = ev.error + " · " + ev.message;
        addLog(e.textContent, false, true);
        break;
      }
    }
  };
  const finish = () => {
    if (closed || ended) return;
    ended = true;
    stream?.close();
    notify(onEnd, status).catch(reportError);
  };
  const reconnect = () => { catchUp().catch(reportError); };
  async function catchUp() {
    if (closed || ended) return;
    try {
      const d = await api(`${url}?from=${cursor}`);
      if (closed || ended) return;
      title = `#${jobId} · ${d.job.title}`;
      q(".jp-title").textContent = title;
      if (d.log_expired ?? (d.from > cursor)) dropped = true;
      (d.earlier || []).forEach(handle);
      if (d.next < cursor) {
        addLog("The server restarted. Earlier live updates are unavailable.", false, true);
        if (d.job.error) handle({type:"error", ...d.job.error});
      }
      setStatus(d.job.status);
      handle({type:"progress", pct:d.job.pct});
      q(".jp-step").textContent = d.job.step;
      d.events.forEach(handle);
      if (TERMINAL.includes(d.job.status)) {
        setStatus(d.job.status);
        q(".jp-step").textContent = d.job.step;
        handle({type:"progress", pct:d.job.pct});
      }
      cursor = d.next;
      failures = 0;
      schedule();
      if (TERMINAL.includes(status)) return finish();
      const es = stream = new EventSource(`${url}/events?from=${cursor}`);
      es.onmessage = (m) => {
        if (closed || es !== stream || ended) return;
        const next = Number(m.lastEventId) || cursor + 1;
        if (next <= cursor) return;
        if (next > cursor + 1) dropped = true;
        cursor = next;
        handle(JSON.parse(m.data));
      };
      es.addEventListener("end", () => { if (stream === es) finish(); });
      es.onerror = () => {
        es.close();
        if (closed || ended || es !== stream) return;
        stream = null;
        timer = setTimeout(reconnect, 1500);
      };
    } catch (e) {
      if (closed || ended) return;
      if (e.status === 404 || ++failures > 30) {
        q(".jp-status").textContent = "Unavailable";
        addLog(e.message, false, true);
        return;
      }
      timer = setTimeout(reconnect, Math.min(1500 * failures, 10000));
    }
  }
  q(".jp-cancel").onclick = async () => {
    if (!confirm("Cancel this job? Completed files stay in place.")) return;
    q(".jp-cancel").disabled = true;
    try { await api(`${url}/cancel`, {method:"POST"}); }
    catch(e) { q(".jp-cancel").disabled = false; addLog(e.message, false, true); }
  };
  reconnect();
  return { close() { closed = true; clearTimeout(timer); if (frame) cancelAnimationFrame(frame); stream?.close(); } };
}

// Summaries for the structured results jobs report.
export function showResult(name, d, box) {
  if (name === "library_audit") {
    const link = document.createElement("a");
    link.href = "#audit";
    link.textContent = `View library audit · ${d.total} sources · ${d.failed} need attention`;
    box.append(link);
    return;
  }
  if (name === "console_verify") {
    const panel = document.createElement("div");
    panel.className = "notice";
    panel.innerHTML = `<b>Full readback · ${d.verified} verified · ${d.missing} missing · ${d.different} different</b>
      <p>${d.save_index ? "Title checksum updates enabled" : "Read-only report"} · ${fmtBytes(d.upload_bytes)} of game files to repair at verification time</p>
      ${d.reports.map(r => `<details><summary>${esc(r.destination)} · ${r.verified} verified · ${fmtBytes(r.upload_bytes)} to repair</summary>
        ${r.missing.map(path => `<div class="mono">Missing · ${esc(path)}</div>`).join("")}
        ${r.different.map(path => `<div class="mono">Different · ${esc(path)}</div>`).join("")}</details>`).join("")}
      ${d.missing || d.different ? '<button class="btn small">Review repair…</button><div class="review"></div>' : ""}`;
    box.append(panel);
    const review = panel.querySelector("button");
    if (!review) return;
    const url = `/api/consoles/${d.console}`, body = d.selection;
    const info = panel.querySelector(".review");
    review.onclick = async () => {
      review.disabled = true;
      info.textContent = "Checking console and free space…";
      try {
        const {state} = await api(url + "/status");
        if (state !== "online") throw new Error("Console unavailable or busy. Check FTP and retry.");
        const p = await api(url + "/send/plan", {body});
        const c = p.capacity;
        info.innerHTML = `<p>${esc(p.console)} · ${fmtBytes(c.upload_bytes)} repair space including staging + ${fmtBytes(c.reserve_bytes)} reserve · ${c.available_bytes == null ? "free space unknown" : fmtBytes(c.available_bytes) + " free"}</p>
          ${p.entries.map(e => `<p>${esc(e.name)} · ${esc(e.source_path)} → ${esc(e.output)}<br>${[...e.warnings,...e.problems].map(esc).join("<br>")}</p>`).join("")}
          ${p.problems.map(esc).join("<br>")}
          <p>Recheck every selected package and replace only missing or different files. Changes since verification can affect the total. Update title checksums and refresh inventory. No reboot or dashboard restart.</p>${transferOptions(p)}`;
        if (!p.ok) { review.disabled = false; return; }
        const start = document.createElement("button");
        start.className = "btn primary";
        start.textContent = "Start repair";
        info.append(start);
        start.onclick = async () => {
          start.disabled = true;
          try { const {job} = await api(url + "/send/start",{body:{...body,...transferValues(info)}}); location.hash = "jobs/" + job; }
          catch (e) { info.textContent = e.message; review.disabled = false; }
        };
      } catch (e) { info.textContent = e.message; review.disabled = false; }
    };
  } else if (name === "selftest") {
    box.insertAdjacentHTML("beforeend", `<div class="notice ${d.failed ? "err" : ""}">${d.failed} required checks failed; ${d.optional_failed || 0} optional checks unavailable. Full details are in the log.</div>`);
  } else if (name === "retained") {
    box.insertAdjacentHTML("beforeend", `<div class="notice">Temporary GOD retry window ends ${esc(new Date(d.expires*1000).toLocaleString())}.</div>`);
  } else if (name === "console_send" || name === "covers") {
    if (name === "console_send") box.insertAdjacentHTML("beforeend", `<div class="notice">${d.done} of ${d.total} source items completed · ${d.failed} failed
      ${d.refreshed == null ? "" : `<div>Inventory ${d.refreshed ? "refreshed" : "needs a rescan"} · Dashboard ${esc(d.dashboard)}${d.action_result !== "none" ? " · " + esc(d.action_result) : ""}</div>`}</div>`);
    for (const row of d.artwork || []) box.insertAdjacentHTML("beforeend", `<div class="notice ${row.ok ? "" : "err"}">Aurora cover · ${esc(row.title_id)} · ${esc(row.message)}</div>`);
  } else if (name === "console_index") {
    box.insertAdjacentHTML("beforeend", `<div class="notice">Console evidence refreshed: ${d.deployment_count ?? d.deployments?.length ?? 0} deployment records, ${d.confirmation_count ?? d.confirmations?.length ?? 0} file checks. REST ${d.rest_supported ? "supported" : "unsupported (optional)"}. ${d.space.map((s) => `${esc(s.drive)}: ${s.free_bytes == null ? "free space unknown" : s.free_bytes.toLocaleString() + " bytes free"}`).join("; ")}</div>`);
  } else if (name === "convert") {
    box.insertAdjacentHTML("beforeend", `<div class="notice" style="margin:8px 0"><b>${esc(d.op)}</b>: ${d.done} done${d.failed ? `, <span style="color:var(--err)">${d.failed} failed</span>` : ""}.
      ${d.outputs.map((o) => `<div class="mono">${esc(o)}</div>`).join("")}</div>`);
  } else if (name === "import") {
    box.insertAdjacentHTML("beforeend", `<div class="notice" style="margin:8px 0">Import: <b>${d.done}</b> of ${d.total} done${d.failed ? `, <span style="color:var(--err)">${d.failed} failed</span>` : ""}.</div>`);
  } else if (name === "remove") {
    box.insertAdjacentHTML("beforeend", `<div class="notice" style="margin:8px 0">Removed <b>${d.done}</b> game${d.done === 1 ? "" : "s"}${d.failed ? `, <span style="color:var(--err)">${d.failed} failed</span>` : ""}.</div>`);
  } else if (name === "igdb") {
    box.insertAdjacentHTML("beforeend", `<div class="notice" style="margin:8px 0">Game information: <b>${d.matched}</b> matched${d.unmatched ? `, ${d.unmatched} with no match (you can choose one by hand on the Games page)` : ""}${d.failed ? `, <span style="color:var(--err)">${d.failed} failed</span>` : ""}.</div>`);
  } else if (name === "tidy") {
    box.insertAdjacentHTML("beforeend", `<div class="notice" style="margin:8px 0">Moved or renamed <b>${d.moved}</b> item${d.moved === 1 ? "" : "s"}${d.failed ? `, <span style="color:var(--err)">${d.failed} failed</span>` : ""}.</div>`);
  } else if (name === "abgx") {
    box.insertAdjacentHTML("beforeend", `<div class="notice ${d.errors?.length || d.exit_code ? "err" : ""}" style="margin:8px 0">abgx360 ${d.fix ? "check and fix" : "check"} finished${d.errors?.length ? ` with ${d.errors.length} error${d.errors.length === 1 ? "" : "s"}` : d.exit_code ? ` with exit code ${d.exit_code}` : ""}. The log below is its full output.</div>`);
  } else if (name === "scan") {
    box.insertAdjacentHTML("beforeend", `<div class="notice" style="margin:8px 0">Library updated: ${d.added} added, ${d.updated} changed, ${d.removed} removed.</div>`);
  }
}
