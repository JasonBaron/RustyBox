// Mods, homebrew, trainers, cheats, saves and patches from the Arisen Studio database, with
// install to the console.
import { api, el, esc, fmtBytes, fmtTime, toast, reportError } from "../util.js";

export const title = "Content";

const KINDS = [
  ["trainers", "Trainers", "Select Aurora trainers before launch. Arisen often omits trainer options."],
  ["mods", "Mods", "Game mods and menus."],
  ["homebrew", "Homebrew", "Apps, emulators and utilities."],
  ["saves", "Saves", "Save games for the Xbox 360."],
  ["cheats", "Cheats", "Cheat lists (data: nothing to install)."],
  ["patches", "Patches", "Patch files for the Xenia emulator."],
];

function xboxStatus(x) {
  if (!x || (!x.known && !x.review && !x.installed)) return '<span class="muted">Not checked</span>';
  const label = x.review ? "Review" : x.installed ? "Installed on Xbox" : "Not found on Xbox";
  const state = x.review ? "queued" : x.installed ? "running" : "cancelled";
  return `<span class="badge ${state}">${label}</span>
    ${x.update ? '<span class="badge queued">Update available</span>' : ""}
    ${x.reason ? `<div class="muted">${esc(x.reason)}</div>` : ""}
    ${x.paths.length ? `<details><summary>Xbox files (${x.paths.length})${x.installed ? (x.version ? ` · v${esc(x.version)}` : " · Version unknown") : ""}</summary>
      ${x.paths.map(path => `<div class="mono" style="overflow-wrap:anywhere">${esc(path)}</div>`).join("")}
    </details>` : ""}`;
}

function scanSummary(inv) {
  if (!inv?.scanned) return "No Xbox inventory yet.";
  return `<details><summary>Last Xbox scan · ${fmtTime(inv.scanned)} · ${inv.files} files · ${inv.unmatched} unmatched</summary>
    <div>Checked ${inv.roots.map(esc).join(", ")}</div>
    ${inv.unmatched ? `<b>Unmatched files${inv.unmatched > inv.examples.length ? " (first 100)" : ""}</b>
      <div style="max-height:180px;overflow:auto">${inv.examples.map(path => `<div class="mono" style="overflow-wrap:anywhere">${esc(path)}</div>`).join("")}</div>` : ""}
  </details>`;
}

function packageInfo(i) {
  const game = i.game || (i.kind === "trainers" ? "Unknown game" : i.kind === "homebrew" ? "" : i.category_title);
  const title = game || i.name;
  const meta = [i.name !== title && i.name, i.version && "v"+i.version, i.mode, i.author && "by "+i.author].filter(Boolean);
  const description = i.description?.trim();
  const text = description || (i.romm?.summary ? "Game overview · " + i.romm.summary : "");
  const summary = text.length > 155 ? text.slice(0,152) + "…" : text;
  const id = i.title_id && /^[0-9a-f]{8}$/i.test(i.title_id) ? i.title_id : "";
  const cover = i.romm?.cover ? `<img class="pkg-cover" loading="lazy" alt="" src="/api/romm/cover/${encodeURIComponent(i.romm.cover)}?v=${encodeURIComponent(i.romm.fetched)}">` : "";
  return `<div class="pkg-info">${cover}<div>
    <strong>${esc(title)}</strong> ${id ? `<span class="mono muted">${esc(id)}</span>` : ""}
    <div class="pkg-meta">${meta.map(esc).join(" · ")}</div>
    ${summary ? `<div class="pkg-desc">${esc(summary)}</div>` : ""}
    ${text !== summary ? `<details><summary>Full description</summary><div class="pkg-notes">${esc(text)}</div></details>` : ""}
    ${i.cheats.length ? `<div class="pkg-desc">${i.cheats.map(esc).join(" · ")}</div>` : ""}
    ${i.romm && id ? `<details><summary>Game details · RomM</summary>${description ? esc(i.romm.summary || "") : ""} <a href="#games?q=${id}">View in Games</a></details>` : ""}
  </div></div>`;
}

function localInfo(i) {
  const files = i.copies.flat();
  const failed = files.filter(f=>f.problem).length;
  return `${i.downloaded ? '<span class="badge done">Validated</span>' : !files.length ? '<span class="muted">No local match</span>' : !failed ? '<span class="badge">Pending check</span>' : ""}
    ${failed ? `<span class="badge queued">${failed} to review</span>` : ""}
    ${files.length ? `<details><summary>Library files (${files.length})</summary>
      ${files.map(f=>`<div class="pkg-file"><b>${esc(f.library)} · ${fmtBytes(f.size)}</b>
        <div class="mono">${esc(f.relpath)}</div>
        ${f.sha256 ? `<span class="mono muted">SHA-256 ${esc(f.sha256)}</span>` : `<span class="badge queued">${esc(f.problem || "Unchecked")}</span>`}
        ${f.removable ? `<button class="btn small danger" data-delete="${esc(f.key)}">Delete local file…</button>` : ""}
      </div>`).join("")}</details>` : ""}`;
}

export function libraryHealth(health, romm) {
  const missing = romm?.unavailable_paths || [];
  const local = health
    ? `<strong>${health.affected} of ${health.paths} local files need review</strong>
      <span class="muted"> · ${health.warnings} warnings across ${health.checks} install checks · ${fmtTime(health.checked)}</span>`
    : "No local validation results yet.";
  return `<summary>Library health · ${local}${missing.length ? " · " + missing.length + " unavailable in RomM" : ""}</summary>
    <p>Each local path counts once, even if several packages use it. Choose a category and filter by <b>Needs review</b> to see individual warnings.</p>
    ${missing.length ? `<p>RomM returned HTTP 404 for these files. Check the original paths and disc numbers before replacing anything. <a href="#settings?section=romm">Review RomM settings</a></p>
    <ul style="max-height:180px;overflow:auto;overflow-wrap:anywhere">${missing.map(p=>`<li>${esc(p)}</li>`).join("")}</ul>` : ""}`;
}

export async function render(root, ctx) {
  const [status, consoles, libs, romm] = await Promise.all([
    api("/api/content/status"), api("/api/consoles"), api("/api/libraries"),
    api("/api/romm").catch(() => null)
  ]);
  const titleId = ctx.params?.get("title") || "";
  let kind = titleId ? (ctx.params.get("kind") || "trainers") : sessionStorage.getItem("content-kind") || "trainers";
  if (!KINDS.some(([k]) => k === kind)) kind = "trainers";
  let q = /^[0-9a-f]{8}$/i.test(titleId) ? titleId : "", owned = sessionStorage.getItem("content-owned") === "1", offset = 0;
  const $ = (s) => root.querySelector(s);
  const indexed = kind !== "cheats";
  const hasXbox = ["trainers", "mods"].includes(kind) && consoles.length > 0;
  const selected = sessionStorage.getItem("content-console");
  const entries = new Map();
  let generation = 0;
  const total = Object.values(status.counts).reduce((a, b) => a + b, 0);

  root.innerHTML = `
    <div class="page-head row"><div class="grow"><h1>🧩 Content</h1><div class="muted">${total ? `${total.toLocaleString()} items from the Arisen Studio database · updated ${status.fetched ? fmtTime(status.fetched) : "never"}` : "The database hasn't been downloaded yet."}${status.mock ? " (sample data in mock mode)" : ""}</div></div>
      ${indexed ? '<button class="btn" id="c-scan">Check local files</button>' : ""}
      <a class="btn" href="#homebrew">Manage homebrew</a>
      <button class="btn ${total ? "" : "primary"}" id="c-refresh">${total ? "Refresh Arisen" : "Download Arisen catalog"}</button></div>
    <details id="c-health" class="card" style="margin-bottom:12px">${libraryHealth(status.health, romm)}</details>
    <div class="row tabs" style="margin-bottom:10px;flex-wrap:wrap">${KINDS.map(([k, l]) => `<button class="btn ${k === kind ? "primary" : ""}" data-kind="${k}">${l} <span class="muted">${status.counts[k] ?? 0}</span></button>`).join("")}</div>
    <div class="card">
      ${hasXbox ? `<div class="row" style="flex-wrap:wrap;margin-bottom:12px">
        <label class="field">Console<select id="c-console">${consoles.map(c => `<option value="${c.id}" ${String(c.id) === selected ? "selected" : ""}>${esc(c.name)}</option>`).join("")}</select></label>
        <button class="btn" id="c-xscan" style="align-self:end">Scan Xbox</button>
        <div class="muted grow" id="c-last" style="min-width:180px;overflow-wrap:anywhere"></div>
      </div>` : ""}
      <div class="row" style="flex-wrap:wrap"><label class="field grow">Search<input type="text" id="c-q" placeholder="Game, title ID, author or description" autocomplete="off"></label>
      ${indexed ? `<label class="field">Library<select id="c-filter"><option value="">All</option><option value="true">Validated</option><option value="issues">Needs review</option><option value="false">No validated copy</option></select></label>` : ""}
      ${hasXbox ? `<label class="field">Xbox status<select id="c-xfilter">
        <option value="">All</option><option value="installed">Installed on Xbox</option>
        <option value="update">Update available</option><option value="missing">Not found on Xbox</option>
        <option value="review">Review</option></select></label>` : ""}
      <label class="check" style="padding-top:18px"><input type="checkbox" id="c-owned" ${owned ? "checked" : ""}><span>Only games I have</span></label></div>
      <div class="row muted" role="status"><span id="c-checks"></span><span id="c-connection"></span></div>
      <div class="muted" id="c-blurb" style="margin-top:6px"></div></div>
    <div id="c-list"></div>`;

  const container = $("#c-list");
  let stopped = false, xboxRun = 0;
  const current = () => !stopped && container === $("#c-list");
  ctx.leave?.push(()=>{ stopped=true;clearTimeout(t); });
  async function check(local, force=false) {
    const pass = local ? 0 : ++xboxRun;
    const active = () => current() && (local || pass === xboxRun);
    const label = $(local ? "#c-checks" : "#c-connection");
    const button = $(local ? "#c-scan" : "#c-xscan");
    const console_id = +$("#c-console")?.value;
    button.disabled = true;
    try {
      if (!local && !force) {
        label.textContent = "Checking console…";
        const connection = await api(`/api/consoles/${console_id}/status`);
        if (!active()) return;
        if (connection.state !== "online") {
          label.textContent = "Xbox offline · Showing the last available scan";
          return;
        }
      }
      const result = local ? await api(force ? "/api/content/scan" : "/api/content/check", {body:{}})
        : await api("/api/content/xbox/scan", {body:{console_id,automatic:!force}});
      if (!active()) return;
      if (!result.job) {
        label.textContent = local ? result.checked ? "Local files checked · "+fmtTime(result.checked) : "Add a local content library to check downloads." : "Xbox online";
        return;
      }
      for (;;) {
        const {job} = await api("/api/jobs/"+result.job);
        if (!active()) return;
        label.innerHTML = `<a href="#jobs/${result.job}">${local ? "Local files" : "Xbox"} #${result.job}</a> · ${esc(job.step || job.status)}`;
        if (job.status === "done") {
          if (local) {
            const currentStatus = await api("/api/content/status");
            if (!active()) return;
            $("#c-health").innerHTML = libraryHealth(currentStatus.health, romm);
          }
          offset = 0;
          await load();
          return;
        }
        if (["failed","cancelled"].includes(job.status)) {
          label.textContent = (local ? "Local check " : "Xbox scan ") + job.status + " · " + (job.error?.message || "See Jobs for details.");
          return;
        }
        await new Promise(resolve=>setTimeout(resolve,1100));
        if (!active()) return;
      }
    } catch(e) { if(active()) label.textContent = e.message; }
    finally { if(active()) button.disabled=false; }
  }
  if (hasXbox) {
    $("#c-console").onchange = () => {
      sessionStorage.setItem("content-console", $("#c-console").value);
      $("#c-last").textContent = "";
      check(false).catch(reportError);
      offset = 0;
      load().catch(reportError);
    };
    $("#c-xfilter").onchange = () => { offset = 0; load().catch(reportError); };
    $("#c-xscan").onclick = () => check(false,true);
  }
  if (indexed) {
    $("#c-filter").onchange = () => { offset = 0; load().catch(reportError); };
    $("#c-scan").onclick = () => check(true,true);
  }
  $("#c-refresh").onclick = async () => { try { const { job } = await api("/api/content/refresh", { method: "POST" }); ctx.openJob(job); } catch (e) { toast(e.message, "err"); } };
  root.querySelectorAll("[data-kind]").forEach((b) => (b.onclick = () => { kind = b.dataset.kind; ctx.params?.set("kind", kind); sessionStorage.setItem("content-kind", kind); render(root, ctx).catch(reportError); }));
  $("#c-q").value = q;
  let t; $("#c-q").oninput = (e) => { clearTimeout(t); t = setTimeout(() => { q = e.target.value; offset = 0; load().catch(reportError); }, 250); };
  $("#c-owned").onchange = (e) => { owned = e.target.checked; sessionStorage.setItem("content-owned", owned ? "1" : "0"); offset = 0; load().catch(reportError); };
  $("#c-blurb").textContent = KINDS.find((k) => k[0] === kind)[2] + (indexed ? " Local checks run hourly. Checks cover file structure and integrity only." : "");

  async function load(more = false) {
    if (!current()) return;
    const out = $("#c-list");
    if (!total) { out.innerHTML = `<div class="notice">Press <b>Download Arisen catalog</b> first.</div>`; return; }
    if (!more) out.innerHTML = `<span class="muted">Loading…</span>`;
    const request = ++generation;
    const filter = $("#c-filter")?.value;
    const xbox = $("#c-xfilter")?.value;
    const consoleQuery = hasXbox ? `&console_id=${$("#c-console").value}${xbox ? "&xbox=" + xbox : ""}` : "";
    const r = await api(`/api/content?kind=${kind}&q=${encodeURIComponent(q)}&owned=${owned}&limit=60&offset=${offset}${filter === "issues" ? "&issues=true" : filter ? "&downloaded="+filter : ""}${consoleQuery}`).catch((e) => ({ error: e.message }));
    if (request !== generation || out !== $("#c-list")) return;
    if (r.error) { out.innerHTML = `<div class="notice err">${esc(r.error)}</div>`; return; }
    if (!more && hasXbox) $("#c-last").innerHTML = scanSummary(r.inventory);
    if (!more) entries.clear();
    r.items.forEach(i => entries.set(i.id,i));
    const rows = r.items.map((i) => `<tr data-id="${esc(i.id)}"><td>${packageInfo(i)}</td>
      ${indexed ? `<td data-label="Local files">${localInfo(i)}</td>` : ""}
      ${hasXbox ? `<td data-label="Xbox">${xboxStatus(i.xbox)}</td>` : ""}
      <td class="pkg-actions">${i.files.some((f) => f.install_paths.length) ? `<button class="btn small primary" data-act="install">${i.xbox?.update ? "Review update…" : i.xbox?.installed ? "Reinstall…" : i.downloaded ? "Install from library…" : "Install…"}</button> ` : ""}${i.files.length && !i.downloaded ? `<button class="btn small" data-act="keep">Keep a copy…</button>` : ""}</td></tr>`).join("");
    const head = more ? "" : `<div class="muted" style="margin:8px 2px">${r.total} item${r.total === 1 ? "" : "s"}${indexed && !filter && !xbox ? ` · ${r.downloaded} validated · ${r.issues || 0} with issues${hasXbox && (r.inventory?.scanned || r.installed) ? ` · ${r.installed} installed · ${r.updates} update${r.updates === 1 ? "" : "s"}` : ""}` : ""}</div>`;
    if (!more) out.innerHTML = head + `<div class="card pkg-card"><table class="pkg-table"><thead><tr><th>${kind === "homebrew" ? "Package" : "Game &amp; content"}</th>${indexed ? "<th>Local files</th>" : ""}${hasXbox ? "<th>Xbox</th>" : ""}<th>Action</th></tr></thead><tbody id="c-rows">${rows || `<tr><td class="muted">Nothing matches.</td></tr>`}</tbody></table>${r.total > offset + r.items.length ? `<div style="margin-top:8px"><button class="btn" id="c-more">Show more</button></div>` : ""}</div>`;
    else { $("#c-rows").insertAdjacentHTML("beforeend", rows); $("#c-more")?.remove(); if (r.total > offset + r.items.length) $("#c-list .card").insertAdjacentHTML("beforeend", `<div style="margin-top:8px"><button class="btn" id="c-more">Show more</button></div>`); }
    $("#c-more")?.addEventListener("click", () => { offset += 60; load(true).catch(reportError); });
    out.querySelectorAll("tr[data-id]").forEach((tr) => {
      tr.querySelectorAll("[data-delete]").forEach(b => b.onclick = async () => {
        const body = {id:tr.dataset.id, key:b.dataset.delete};
        try {
          const preview = await api("/api/content/delete",{body});
          if (!current() || !window.confirm(`Permanently delete this local file (${fmtBytes(preview.size)})?\n\n${preview.path}\n\nOther copies and Xbox files will stay in place.`)) return;
          const {job} = await api("/api/content/delete",{body:{...body,reviewed:preview.reviewed}});
          ctx.openJob(job);
        } catch(e) { toast(e.message,"err"); }
      });
      tr.querySelectorAll("[data-act]").forEach((b) => (b.onclick = () => (b.dataset.act === "install" ? installDialog(tr.dataset.id) : keepDialog(tr.dataset.id))));
    });
  }

  async function installDialog(id) {
    if (!consoles.length) { toast("Add your console first (Console in the sidebar)", "err"); location.hash = "console"; return; }
    const item = entries.get(id);
    const consoleId = $("#c-console")?.value;
    const sources = (item.copies || []).map(group=>group.filter(f=>f.sha256)).map((files,n)=>files.length ? `
      <label class="field" style="margin-top:10px">Source · ${esc(item.files[n].name)}
        <select data-file="${n}" style="max-width:100%">
          ${files.map(f=>`<option value="${esc(f.key)}">${esc(f.library)} · ${esc(f.relpath)} · ${fmtBytes(f.size)}</option>`).join("")}
          <option value="">Download from Arisen Studio</option>
        </select>
      </label>` : "").join("");
    const modal = el(`<div class="modal-bg"><div class="modal" style="height:auto;max-height:90vh"><header>${esc(item.game || item.category_title)} · ${esc(item.name)}</header><div class="body" style="padding-top:14px">
      <label class="field">Console<select id="in-c">${consoles.map((c) => `<option value="${c.id}">${esc(c.name)}</option>`).join("")}</select></label>
      ${sources}
      <div id="in-plan" style="margin-top:12px" class="muted">Working out where the files go…</div></div>
      <footer><button class="btn" id="in-no">Close</button><button class="btn primary" id="in-go" disabled>Install</button></footer></div></div>`);
    document.body.append(modal);
    const m = (s) => modal.querySelector(s);
    if (consoleId) m("#in-c").value = consoleId;

    const body = () => ({
      console_id: +m("#in-c").value, id,
      copies: sources ? item.files.map((_,n)=>m(`[data-file="${n}"]`)?.value || null) : undefined
    });
    let review = 0;
    async function plan() {
      const current = ++review;
      m("#in-go").disabled = true; m("#in-plan").innerHTML = `<span class="muted">Working out where the files go…</span>`;
      try {
        const r = await api("/api/content/install/plan", { body: body() });
        if (current !== review) return;
        const p = r.plan;
        const currentXbox = m("#in-c").value === consoleId ? item.xbox : null;
        const targets = p.files.flatMap(f => f.targets).map(t => t.toLowerCase());
        const otherPath = currentXbox?.paths.some(path => !targets.includes(path.toLowerCase()));
        m("#in-plan").innerHTML = `<b>${esc(p.title)}</b>
          ${currentXbox?.paths.length ? `<div class="notice">${otherPath ? "The existing copy is in another location. Installing here can create a second copy." : "Installing will replace files at the listed destinations."}
            ${currentXbox.paths.map(path => `<div class="mono" style="overflow-wrap:anywhere">${esc(path)}</div>`).join("")}</div>` : ""}${p.problems.map((x) => `<div class="notice err" style="margin-top:8px">${esc(x)}</div>`).join("")}
          <table style="margin-top:8px"><tbody>${p.files.map((f) => `<tr><td>${esc(f.name)}<div class="muted" style="font-size:12.5px">from ${esc(f.from)}</div></td><td class="mono" style="word-break:break-all">${f.targets.map(esc).join("<br>")}</td></tr>`).join("")}</tbody></table>
          ${p.warnings.map((x) => `<div style="color:var(--warn);margin-top:6px">⚠ ${esc(x)}</div>`).join("")}`;
        m("#in-go").disabled = !p.ok;
      } catch (e) { if (current !== review) return; m("#in-plan").innerHTML = `<div class="notice err">${esc(e.message).replace(/\n/g, "<br>")}</div>`; }
    }
    modal.querySelectorAll("[data-file]").forEach(s=>s.onchange = plan);
    m("#in-c").onchange = plan; m("#in-no").onclick = () => modal.remove();
    m("#in-go").onclick = async () => { try { const { job } = await api("/api/content/install/start", { body: body() }); modal.remove(); ctx.openJob(job); } catch (e) { toast(e.message, "err"); } };
    plan().catch(reportError);
  }

  function keepDialog(id) {
    const kindLibs = libs.filter((l) => l.kind === kind || l.kind === "custom");
    const choices = kindLibs.flatMap((l) => l.paths.filter((p) => p.writable && !p.remote_url).map((p) => ({ l, p })));
    if (!choices.length) { toast(`Create a ${kind} library with a writable folder first (Libraries)`, "err"); return; }
    const modal = el(`<div class="modal-bg"><div class="modal"><header>Keep a copy in a library</header><div class="body" style="padding-top:14px">
      <label class="field">Library folder<select id="kp">${choices.map((c, i) => `<option value="${i}">${esc(c.l.name)} / ${esc(c.p.label || c.p.path)}</option>`).join("")}</select></label>
      <p class="muted">The files are downloaded as they are (zips stay zipped) into <span class="mono">TitleID / Name /</span>. You can install them from the library later.</p></div>
      <footer><button class="btn" id="kp-no">Cancel</button><button class="btn primary" id="kp-go">Download</button></footer></div></div>`);
    document.body.append(modal);
    modal.querySelector("#kp-no").onclick = () => modal.remove();
    modal.querySelector("#kp-go").onclick = async () => {
      const c = choices[+modal.querySelector("#kp").value];
      try { const { job } = await api("/api/content/download", { body: { id, library_id: c.l.id, path_id: c.p.id } }); modal.remove(); ctx.openJob(job); } catch (e) { toast(e.message, "err"); }
    };
  }

  load().catch(reportError);
  if (indexed) check(true).catch(reportError);
  if (hasXbox) check(false).catch(reportError);
}
