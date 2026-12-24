import { api, esc, fmtBytes, fmtTime, toast } from "../util.js";

export const title = "Library audit";
const endpoint = "/api/library-audit";
const labels = {
  candidate: "Exact recovery", content_only: "Same game files, different disc image",
  different: "Game files differ", variant: "Different release", protected: "Exact, protected or linked",
  busy: "In use", no_archive: "No matching archive", pending: "Not checked",
  unknown: "Incomplete disc identity", error: "Check failed", unverified: "Archive not verified",
  verified: "Verified", exact: "Identical image",
};

function source(r) {
  return esc(r.path) + (r.member == null ? "" : ` · ZIP #${r.member} · ${esc(r.name)}`);
}

function evidence(r) {
  const p = r.proof;
  if (!p) return "";
  return `<details><summary>Checksums · ${fmtTime(r.checked)}</summary>
    <div>${p.files} files · ${fmtBytes(p.image_bytes)} · Partition offset ${p.partition_offset} bytes</div>
    <div>Image SHA-256 <code>${esc(p.image_sha256)}</code></div>
    <div>File tree SHA-256 <code>${esc(p.tree_sha256)}</code></div></details>`;
}

export async function render(root, ctx) {
  const report = await api(endpoint);
  const { archives, isos, running } = report;
  const pairs = isos.filter(r => r.zar_pair != null);
  const pairBytes = pairs.reduce((n, r) => n + r.bytes, 0);
  const verified = archives.filter(a => a.proof).length;
  const byId = new Map(archives.map(a => [a.id, a]));
  const errors = archives.filter(a => a.problem).length;
  root.innerHTML = `
    <div class="page-head row"><div class="grow"><h1>Library audit</h1>
      <div class="muted">Read-only comparison of indexed local sources. Nothing is moved or deleted.</div></div>
      ${running ? `<a class="btn" href="#jobs/${running}">View audit #${running}</a>` :
        `<button class="btn primary" id="check" ${isos.length + archives.length ? "" : "disabled"}>Run full comparison</button>`}
    </div>
    <section class="card">
      <h2>${pairs.length} possible ZAR rebuilds · ${fmtBytes(pairBytes)}</h2>
      <p>Quick matches use filenames and indexed game details. Use this list when you know you created the ISOs from ZARs. A rebuild can change the disc layout or omit extra partitions.</p>
      <h2>${report.candidates} byte-for-byte matches · ${fmtBytes(report.candidate_bytes)}</h2>
      <p>Full comparison is optional. It checks the recovered image and game files. Exact matches appear only in this count.</p>
      <div class="muted">${verified} of ${archives.length} archive images verified · ${errors} failed · ${isos.length} ISOs indexed · ${fmtTime(report.generated)}</div>
      ${running ? '<p class="notice">Validation is in progress. Sources in use are excluded until the job finishes.</p>' :
        '<p class="muted">Scan <a href="#libraries">Libraries</a> after adding files. Validation uses temporary space for one archive at a time and reuses checks for unchanged files.</p><label><input type="checkbox" id="force"> Recheck all files, including verified copies</label>'}
    </section>
    <section class="card">
      <div class="row" style="flex-wrap:wrap">
        <select aria-label="Show sources" id="filter">
          <option value="all">All ISOs (${isos.length})</option>
          <option value="pairs">Possible ZAR rebuilds (${pairs.length})</option>
          <option value="candidate">Byte-for-byte matches (${report.candidates})</option>
          <option value="keep">Other ISOs (${isos.length - report.candidates - pairs.length})</option>
          <option value="archives">Archive images (${archives.length})</option>
          <option value="problems">Archive errors (${errors})</option>
        </select>
        <input type="search" class="grow" aria-label="Search sources" placeholder="Game, path, title ID or media ID">
        <button class="btn" id="refresh">Refresh</button>
        <button class="btn" id="export">Save full report</button>
      </div>
      <div id="rows" style="overflow-wrap:anywhere"></div>
    </section>`;
  const find = sel => root.querySelector(sel);
  const filter = find("#filter"), search = find("input[type=search]");
  function draw() {
    const tab = filter.value, query = search.value.trim().toLowerCase();
    const items = tab === "archives" || tab === "problems" ? archives : isos;
    find("#rows").innerHTML = items.filter(r => {
      if (tab === "candidate" && r.status !== "candidate") return false;
      if (tab === "pairs" && r.zar_pair == null) return false;
      if (tab === "keep" && (r.status === "candidate" || r.zar_pair != null)) return false;
      if (tab === "problems" && !r.problem) return false;
      return [r.game, r.name, r.path, r.title_id, r.media_id].join(" ").toLowerCase().includes(query);
    }).map(r => {
      const state = r.status || (r.problem ? "error" : r.proof ? "verified" : "pending");
      return `<article style="margin-top:16px;border-top:1px solid var(--line);padding-top:12px">
        <div class="row" style="flex-wrap:wrap"><b class="grow">${esc(r.game || r.name)} · Disc ${r.disc || "?"}</b>
        <span class="badge ${["verified","candidate"].includes(state) ? "ok" : state === "error" ? "err" : ""}">${labels[state]}</span>
        <span>${fmtBytes(r.bytes)}</span></div>
        <div class="mono muted">${esc(r.title_id || "?")} · ${esc(r.media_id || "?")} · ${source(r)}</div>
        ${r.zar_pair != null ? `<div>Possible ZAR rebuild · ${source(byId.get(r.zar_pair))}${!r.disc || !r.discs || !r.media_id ? " · Incomplete disc metadata" : ""}</div>` : ""}
        ${r.problem ? `<div class="notice err">${esc(r.problem)}</div>` : ""}
        ${evidence(r)}
        ${(r.matches || []).filter(m => m.id !== r.zar_pair || m.comparison !== "unverified").map(m => `<div>${m.comparison === "unverified" && byId.get(m.id)?.proof ? "ISO not checked" : labels[m.comparison]}${m.layout === "partition" ? " (partition offset differs)" : m.layout === "length" ? " (image length differs)" : m.layout === "layout_or_padding" ? " (layout or padding differs)" : ""} · ${source(m)}${byId.get(m.id)?.problem ? " · " + esc(byId.get(m.id).problem) : ""}</div>`).join("")}
        ${r.checked && r.missing_archive_discs?.length ? `<div class="muted">No verified archive for disc ${r.missing_archive_discs.join(", ")}</div>` : ""}
      </article>`;
    }).join("") || '<p class="muted">No matching sources in this view.</p>';
  }
  filter.onchange = search.oninput = draw;
  draw();
  find("#refresh").onclick = () => render(root, ctx).catch(e => toast(e.message, "err"));
  find("#export").onclick = () => {
    const a = document.createElement("a");
    a.href = URL.createObjectURL(new Blob([JSON.stringify(report, null, 2)], { type: "application/json" }));
    a.download = "rustybox-library-audit.json";
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  };
  if (!running) find("#check").onclick = async e => {
    const button = e.target;
    button.disabled = true;
    try {
      const { job } = await api(endpoint, { body: { force: find("#force").checked } });
      if (root.isConnected) ctx.openJob(job);
    } catch (error) { toast(error.message, "err"); button.disabled = false; }
  };
}
