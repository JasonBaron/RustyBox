// The Xbox 360 itself, over Aurora's FTP: set it up, see what is on it, compare with a library,
// send games, and browse its files.
import { api, el, esc, fmtBytes, fmtTime, toast, reportError } from "../util.js";
import { healthCandidates, healthSelection, catalogTitles, inventoryScope, mountSummary, groupInventory, sourceKey, sendSelection, chooseSource, selectionState } from "../console-inventory.js";
import { transferOptions, transferValues } from "../jobs.js";
import { pickFolder } from "../picker.js";

export const title = "Console";

const GAME_KINDS = ["iso", "god", "archive"];

export async function render(root, ctx) {
  let consoles = await api("/api/consoles");
  const libs = (await api("/api/libraries")).filter((l) => GAME_KINDS.includes(l.kind));
  if (!consoles.length) return setup(root, ctx);

  let cur = consoles.find((c) => String(c.id) === sessionStorage.getItem("console")) || consoles[0];
  const titleQuery = ctx.params?.get("title");
  const libraryQuery = ctx.params?.get("library");
  let tab = titleQuery || libraryQuery ? "games" : sessionStorage.getItem("console-tab") || "games";
  const destinations = libs.filter((l) => l.kind === "god").flatMap((library) =>
    library.paths.filter((p) => p.writable && p.health?.online && !p.remote_url)
      .map((path) => ({library, path})));
  let scope = libraryQuery || (titleQuery ? "0" : sessionStorage.getItem("console-scope") || "auto");
  if (!["0", "romm", "auto"].includes(scope) && !libs.some((l) => String(l.id) === scope)) scope = "auto";
  const selected = new Set();
  function resetSelection() {
    selected.clear();
    sourceChoices.clear();
  }
  const sourceChoices = new Map();
  const $ = (s) => root.querySelector(s);

  let online = false, timer, checking = 0, updateSelection = () => {};
  const liveActions = "#c-refresh-index,#c-test,#c-folder,[data-tab=browse],#g-scan,[data-fetch],[data-delete]";
  function gate() {
    root.querySelectorAll(liveActions).forEach(b => { b.disabled = !online; });
    document.querySelectorAll("[data-console-start]").forEach(b => {
      b.disabled = !online || b.dataset.consoleStart !== String(cur.id) || b.dataset.ready !== "yes";
    });
    updateSelection();
  }
  async function checkConnection() {
    const label = $("#c-state"), retry = $("#c-check");
    if (!label?.isConnected) return;
    const seq = ++checking;
    clearTimeout(timer);
    retry.disabled = true;
    let state;
    try { state = (await api(`/api/consoles/${cur.id}/status`)).state; }
    catch { state = "unknown"; }
    if (seq !== checking || !label.isConnected) return;
    online = state === "online";
    const messages = {
      online: "Online · FTP connected",
      offline: "Offline · FTP did not respond",
      login_failed: "FTP login failed · Check console credentials",
      unavailable: "FTP unavailable · Check Aurora",
      busy: "Console busy · Waiting for the current job",
      unknown: "Unable to check connection"
    };
    label.textContent = (messages[state] || messages.unknown) + " · " + new Date().toLocaleTimeString();
    label.className = "badge " + (online ? "done" : "warn");
    $("#c-cached").hidden = online;
    retry.disabled = false;
    if (tab === "browse") {
      if (online) {
        if (!$("#c-body").childElementCount) browse($("#c-body")).catch(reportError);
      } else {
        tab = "games";
        root.querySelectorAll("[data-tab]").forEach(b => b.classList.toggle("primary", b.dataset.tab === tab));
        const body = document.createElement("div");
        body.id = "c-body";
        $("#c-body").replaceWith(body);
        games(body).catch(reportError);
      }
    }
    gate();
    function tick() {
      if (!label.isConnected || seq !== checking) return;
      if (document.hidden) timer = setTimeout(tick, 30000);
      else checkConnection().catch(reportError);
    }
    timer = setTimeout(tick, 30000);
  }
  ctx.leave?.push(() => { ++checking; clearTimeout(timer); });
  function head() {
    online = false;
    updateSelection = () => {};
    root.innerHTML = `
      <div class="page-head row console-head"><div class="grow"><h1>🕹️ ${esc(cur.name)}</h1><div class="muted mono">ftp://${esc(cur.host)}:${cur.port} · ${cur.game_paths.map(esc).join(", ")}</div></div>
        ${consoles.length > 1 ? `<select id="c-pick">${consoles.map((c) => `<option value="${c.id}" ${c === cur ? "selected" : ""}>${esc(c.name)}</option>`).join("")}</select>` : ""}
        <button class="btn" id="c-refresh-index">Refresh evidence</button><button class="btn" id="c-history">Deployment history</button><button class="btn" id="c-test" title="Checks every operation RustyBox needs, in a temporary folder it removes">Self-test</button><button class="btn" id="c-folder" title="Games on a USB stick or in a download folder">Send from a folder…</button><button class="btn" id="c-edit">Edit</button><button class="btn" id="c-add">Add another</button></div>
      <div class="row" style="flex-wrap:wrap;margin-bottom:12px">
        <span class="badge" id="c-state" role="status">Checking FTP…</span>
        <button class="btn small" id="c-check">Check again</button>
        <small class="muted" id="c-cached">Showing saved inventory. Console actions require a connection.</small>
      </div>
      <div class="row tabs" style="margin-bottom:12px"><button class="btn ${tab === "games" ? "primary" : ""}" data-tab="games">Games</button><button class="btn ${tab === "browse" ? "primary" : ""}" data-tab="browse">Browse files</button></div>
      <div id="c-body"></div>`;
    $("#c-pick")?.addEventListener("change", (e) => { resetSelection(); sessionStorage.setItem("console", e.target.value); cur = consoles.find((c) => String(c.id) === e.target.value); head(); show(); });
    $("#c-folder").onclick = () => sendFromFolder().catch(reportError);
    $("#c-refresh-index").onclick = async () => {
      try { const {job} = await api(`/api/consoles/${cur.id}/index/refresh`, {method:"POST"}); ctx.openJob(job); }
      catch (e) { toast(e.message,"err"); }
    };
    $("#c-history").onclick = async () => {
      try {
        const [{ manifests }, {index}] = await Promise.all([api(`/api/consoles/${cur.id}/deployments`),api(`/api/consoles/${cur.id}/index`)]);
        const modal = el(`<div class="modal-bg"><div class="modal wide"><header>Deployment evidence</header><div class="body">
          ${index ? `<p>Evidence refreshed ${fmtTime(index.updated)}. REST: ${index.rest_supported == null ? "unknown" : index.rest_supported ? "supported" : "unsupported (optional)"}. Last full self-test: ${fmtTime(index.selftest_at) || "never"}.</p>
            <p>${index.space.map((s) => `${esc(s.drive)}: ${s.free_bytes == null ? "free space unknown" : fmtBytes(s.free_bytes) + " free"} (measured ${fmtTime(s.measured)})`).join(" · ")}</p>
            <p>${index.confirmations.filter((c) => c.state === "size_confirmed").length} recorded files confirmed by size; ${index.confirmations.filter((c) => c.state !== "size_confirmed").length} missing, mismatched or outside configured paths.</p>` : `<p>No cached console index. Run Self-test or Refresh evidence.</p>`}
          <p>Completion covers the expected source files. Size checks do not establish matching content or prove a game is playable.</p>
          <a class="btn" href="/api/consoles/${cur.id}/deployments" download="rustybox-deployments.json">Export local manifests</a>
          <a class="btn" href="/api/consoles/${cur.id}/index" download="rustybox-console-index.json">Export console index</a>
          ${(manifests.length ? manifests : index?.deployments || []).length ? (manifests.length ? manifests : index.deployments).map((m) => `<h3>${esc(m.destination)}: ${esc(m.state)}</h3><p>${m.files.length} files · ${m.files.filter((f) => f.verification === "checksum_verified" && f.verification_method !== "saved_index").length} checksum verified · ${m.files.filter((f) => f.verification_method === "saved_index").length} reused from index · ${m.files.filter((f) => f.verification === "size_checked").length} size checked</p>${m.files.filter((f) => f.error).map((f) => `<div class="notice err">${esc(f.destination)}: ${esc(f.error)}</div>`).join("")}`).join("") : `<p>No recorded deployments yet.</p>`}
          </div><footer><button class="btn">Close</button></footer></div></div>`);
        document.body.append(modal);
        modal.querySelector("footer button").onclick = () => modal.remove();
      } catch (e) { toast(e.message, "err"); }
    };
    $("#c-test").onclick = async () => {
      if (!confirm(`Test ${cur.name}? RustyBox will make a small temporary folder with a unique RustyBoxTest name on the console, send, read, rename and delete a few files in it, and remove it again. It also updates the persistent RustyBox capability and deployment index on the games drive.`)) return;
      try { const { job } = await api(`/api/consoles/${cur.id}/selftest`, { method: "POST" }); ctx.openJob(job); } catch (e) { toast(e.message, "err"); }
    };
    $("#c-edit").onclick = () => editDialog(cur, async () => { resetSelection(); consoles = await api("/api/consoles"); cur = consoles.find((c) => c.id === cur.id) || consoles[0]; head(); show(); }, ctx);
    $("#c-add").onclick = () => editDialog(null, async (saved) => { resetSelection(); consoles = await api("/api/consoles"); cur = consoles.find((c) => c.id === saved.id) || cur; head(); show(); }, ctx);
    root.querySelectorAll("[data-tab]").forEach((b) => (b.onclick = () => { tab = b.dataset.tab; sessionStorage.setItem("console-tab", tab); head(); show(); }));
  }

  function show() {
    $("#c-check").onclick = () => checkConnection().catch(reportError);
    gate();
    if (tab !== "browse") games($("#c-body")).catch(reportError);
    checkConnection().catch(reportError);
  }

  // ── Games ──
  async function games(out) {
    out.innerHTML = '<p class="muted">Loading games and disc locations…</p>';
    let data;
    try {
      data = await api(`/api/consoles/${cur.id}/inventory?library=${encodeURIComponent(["auto","romm"].includes(scope) ? "0" : scope)}`);
    } catch (e) {
      out.innerHTML = `<div class="notice err">${esc(e.message)} <button class="btn small">Retry</button></div>`;
      out.querySelector("button").onclick = () => games(out).catch(reportError);
      return;
    }
    if (out !== $("#c-body")) return;
    const scanned = Boolean(data.scanned);
    const wasCatalog = scope === "romm";
    scope = inventoryScope(scope, data);
    if (wasCatalog && scope !== "romm") resetSelection();
    const emptyCatalog = scope === "0" && data.romm && inventoryScope("romm", data) === "0";
    const catalog = scope === "romm";
    const visibleItems = catalog ? catalogTitles(data.items) : data.items;
    const groups = groupInventory(visibleItems, data.console_games, scanned);
    const byTitle = new Map(groups.map((g) => [g.id, g]));
    const bySlot = new Map();
    for (const game of groups) {
      for (const slot of game.slots) {
        bySlot.set(slot.key, {game, slot});
        const preferred = slot.sources.find((s) => sourceKey(s) === sourceChoices.get(slot.key));
        if (preferred) chooseSource(game, slot, preferred, scanned);
        if (!preferred || !slot.selectable) selected.delete(slot.key);
      }
    }
    for (const key of selected) if (!bySlot.has(key)) selected.delete(key);
    let search=titleQuery || (libraryQuery ? "" : sessionStorage.getItem("console-search") || "");
    let filter=titleQuery || libraryQuery ? "all" : sessionStorage.getItem("console-filter") || "all";
    out.innerHTML=`<div class="card"><div class="row" style="flex-wrap:wrap"><div class="grow"><b>${groups.length} games · ${visibleItems.length} source entries · ${data.console_games.length} console folders</b><div class="muted">${data.scanned ? `Last successful scan ${fmtTime(data.scanned)}${data.stale ? " · Stale inventory. Rescan before repair." : ""}` : "Console not scanned yet"}</div>
      ${data.romm && (catalog || scope === "0") ? `<div class="muted">RomM · ${data.romm.matched} of ${data.romm.roms} catalog records matched · ${data.romm.archives_indexed ? `${data.romm.archives_matched} of ${data.romm.archives_indexed} archive files linked · ` : ""}${fmtTime(data.romm.synced)} · <a href="#settings">Refresh in Settings</a></div>
        ${data.romm.api ? (emptyCatalog || data.romm.indexed < data.romm.files ? `<div class="notice">${data.romm.indexed} of ${data.romm.files} RomM files indexed. ${data.romm.unavailable ? `${data.romm.unavailable} listed in RomM returned HTTP 404. Review unavailable paths in Settings and check storage in RomM. ` : ""}<a href="#settings">Open RomM settings</a>.</div>` : "") : emptyCatalog ? `<div class="notice"><b>Showing all local sources.</b> ${data.romm.indexed_root === false
          ? `No game library covers ${esc(data.romm.root)}.`
          : `No usable RomM sources. Check the library scan, paths and sizes under ${esc(data.romm.root)}.`}
          ${esc(mountSummary(data.romm.mount))}</div>`
          : data.romm.matched < data.romm.roms && (!data.romm.archives_indexed || data.romm.archives_matched < data.romm.archives_indexed) ? `<div class="notice">RomM links require matching paths and sizes on ${esc(data.romm.root)}.</div>` : ""}`
        : wasCatalog ? '<div class="notice">RomM unavailable. Showing all local sources.</div>' : ""}</div>
      <label class="field">Sources<select id="g-lib">${data.romm ? `<option value="romm" ${catalog ? "selected" : ""} ${emptyCatalog ? "disabled" : ""}>RomM · ${emptyCatalog ? "No usable matches" : "Xbox 360"}</option>` : ""}<option value="0" ${scope === "0" ? "selected" : ""}>All game libraries</option>${libs.map((l)=>`<option value="${l.id}" ${String(l.id)===scope?"selected":""}>${esc(l.name)}</option>`).join("")}</select></label>
      <button class="btn" id="g-scan">${data.scanned?"Rescan console":"Scan console"}</button></div></div>
      <div class="card"><div class="row" style="flex-wrap:wrap"><input id="g-search" class="grow console-search" placeholder="Search game, ID or path" value="${esc(search)}"><select id="g-filter"><option value="all">All games</option><option value="needs">Needs deployment</option><option value="review">Needs review</option><option value="console">On console</option><option value="only">Console only</option><option value="selected">Selected games</option></select><button class="btn" id="g-select-visible">Select visible missing discs</button></div>
      <p class="muted">Expand a game to choose discs and source files. Bulk selection skips games marked Review. RustyBox prefers a matching RomM ZAR. It stages the ISO and GOD temporarily and keeps the archive. Existing GOD packages can copy directly.</p>
      <div class="row" style="margin-bottom:12px;flex-wrap:wrap">
        <button class="btn small" id="g-incomplete" disabled>Repair all incomplete…</button>
        <button class="btn small" id="g-artwork" disabled>Sync artwork…</button>
        <small class="muted" id="g-eligible"></small></div>
      <div id="g-groups"></div></div>
      <div class="card row" style="position:sticky;bottom:8px;z-index:2;flex-wrap:wrap"><span class="grow" id="g-selected" aria-live="polite">No discs selected</span><button class="btn small" id="g-show" hidden>Show selected</button><button class="btn" id="g-clear">Clear</button><button class="btn" id="g-verify" disabled>Verify selected…</button><button class="btn" id="g-repair" disabled>Repair selected…</button><button class="btn primary" id="g-send">Review deployment…</button></div>`;
    out.querySelector("#g-filter").value=filter;
    const status = {
      missing: "Missing", size_confirmed: "Size checked only", verified_at_upload: "Checksum verified at upload", present_unverified: "Found, no complete checksum record", incomplete: "Incomplete",
      title_only: "Title found, disc unknown", not_scanned: "Not scanned",
      different_release: "Different Media ID", unverified_release: "Media ID unknown",
    };
    const visible = () => groups.filter((g) => {
      if (search.trim() && !g.searchText.includes(search.trim().toLowerCase())) return false;
      switch (filter) {
        case "review": return g.review;
        case "console": return g.consoles.length > 0;
        case "only": return !g.slots.length;
        case "needs": return g.slots.some((s) => ["missing", "incomplete"].includes(s.status));
        case "selected": return g.slots.some((s) => selected.has(s.key));
        default: return true;
      }
    });
    const incomplete = healthCandidates(groups, cur.game_paths);
    const eligible = () => healthCandidates(groups, cur.game_paths, selected);
    out.querySelector("#g-incomplete").onclick = () => reviewChecks(incomplete, true);
    out.querySelector("#g-verify").onclick = () => reviewChecks(eligible(), false);
    out.querySelector("#g-repair").onclick = () => reviewChecks(eligible(), true);
    const artwork = out.querySelector("#g-artwork");
    artwork.onclick = () => reviewArtwork(new Set(picks().map(item => item.title_id.toUpperCase())));
    const picks = () => [...selected].map((key) => bySlot.get(key).slot.source);
    const select = (slot, checked) => {
      if (checked && slot.selectable) {
        sourceChoices.set(slot.key, sourceKey(slot.source));
        selected.add(slot.key);
      } else selected.delete(slot.key);
    };
    const missing = () => visible().filter((g) => !g.review).flatMap((g) => g.slots)
      .filter((s) => s.status === "missing" && s.selectable && !selected.has(s.key));
    const count = (n, noun) => `${n} ${noun}${n === 1 ? "" : "s"}`;
    const selectionLabel = (items) => `${count(new Set(items.map((s) => s.title_id)).size, "game")} · ${count(items.length, "disc")}`;
    const update = () => {
      let shown = 0;
      out.querySelectorAll("[data-parent]").forEach((c) => {
        const game = byTitle.get(c.dataset.parent);
        Object.assign(c, selectionState(game, selected));
        shown += game.slots.filter((s) => selected.has(s.key)).length;
      });
      const items = picks();
      const hidden = items.length - shown;
      out.querySelector("#g-selected").textContent = items.length
        ? `${selectionLabel(items)} · ${fmtBytes(items.reduce((n,s) => n + s.bytes, 0))} source data${hidden ? " · " + hidden + " hidden by filters" : ""}`
        : "No discs selected";
      out.querySelector("#g-show").hidden = !hidden;
      const artIssue = !online ? "Connect to the console first." : !data.romm ? "Refresh RomM in Settings first."
        : !scanned || data.stale ? "Rescan the console first." : !data.console_games.some(g => g.packages?.length) ? "No installed packages found." : "";
      artwork.disabled = !!artIssue;
      artwork.title = artIssue || "Review RomM covers for installed games. No game files will change.";
      out.querySelector("#g-send").disabled = !online || !items.length;
      const matched = eligible().length;
      const allowed = online && items.length > 0 && matched === items.length;
      out.querySelector("#g-verify").disabled = !allowed;
      out.querySelector("#g-repair").disabled = !allowed || data.stale;
      out.querySelector("#g-incomplete").disabled = !online || !incomplete.length || data.stale;
      out.querySelector("#g-eligible").textContent = matched < items.length
        ? "Verify and repair need a single installed match for each selected disc, Media ID and package path."
        : `${incomplete.length} eligible incomplete discs in this source library. Bulk repair ignores search filters and skips ambiguous copies.`;
      out.querySelector("#g-clear").disabled = !items.length;
      const bulk = out.querySelector("#g-select-visible");
      const n = missing().length;
      bulk.disabled = !n;
      bulk.textContent = n ? `Select ${n} missing disc${n === 1 ? "" : "s"}` : "Select missing discs";
    };
    function discRow(game, slot) {
      const source = slot.source;
      const label = slot.disc ? `Disc ${slot.disc}` : "Unknown disc";
      const options = slot.sources.map((o) => `<option value="${esc(sourceKey(o))}" ${o === source ? "selected" : ""}>
        ${esc(o.kind.toUpperCase())} · ${esc(o.library_name || "Source")} · ${esc(o.media_id || "Media ID unknown")}${!o.available ? " · offline" : o.health ? " · damaged" : ""}
      </option>`).join("");
      return `<tr>
        <td><input type="checkbox" aria-label="Select ${esc(game.name)} ${label}" data-disc="${esc(slot.key)}" ${selected.has(slot.key) ? "checked" : ""} ${!slot.selectable ? "disabled" : ""}></td>
        <td><b>${label}</b><div><select aria-label="Source for ${esc(game.name)} ${label}" data-source="${esc(slot.key)}">${options}</select></div>
          <span class="badge">${{iso:"ISO → GOD", god:"Use GOD", zar:"ZAR → ISO → GOD", zip:"ZIP → ISO → GOD"}[source.kind]}</span></td>
        <td class="mono console-location">${esc(source.relpath.replace(/\.zip\/@\d+$/i, ".zip"))}${source.kind==="zip" ? `<div>${esc(source.member || "")}</div>` : ""}${source.package ? `<div>${esc(source.package)}</div>` : ""}
          <div class="muted">${fmtBytes(source.bytes)}</div>${source.library_id === -1 ? `<small>RomM ${esc(source.catalog_source.item_id)} · File ${esc(source.catalog_source.file_id)}</small>` : ""}${source.health ? `<div class="notice err">${esc(source.health)}</div>` : ""}</td>
        <td>${status[slot.status]}${slot.locations.map((p) => `<div class="mono muted console-location">${esc(p.location)}</div>
          ${p.media_id ? `<small>Media ID ${esc(p.media_id)}</small>` : ""}${p.health ? `<div class="notice err">${esc(p.health)}</div>` : ""}`).join("")}</td>
      </tr>`;
    }
    function consoleFolder(copy) {
      const discs = (copy.packages || []).map((p) => `${p.disc ? "Disc " + esc(p.disc) : "Package"} · ${esc(p.media_id)}${p.health ? " (incomplete)" : ""}`);
      return `<div class="row console-folder">
        <div class="grow console-location"><b>${esc(copy.path)}</b> · ${fmtBytes(copy.size)}
          <div class="muted">${discs.join(" / ") || "Disc details unavailable"}</div></div>
        ${destinations.length ? `<button class="btn small" data-fetch="${esc(copy.path)}">Copy folder to library…</button>` : '<small>No writable local GOD library</small>'}
        <button class="btn small danger" data-delete="${esc(copy.path)}">Remove this folder…</button>
      </div>`;
    }
    function gameRow(g) {
      const absent = g.slots.filter((s) => s.status === "missing").length;
      return `<details class="console-game" ${titleQuery === g.id || sessionStorage.getItem("console-open:"+g.id)==="1" ? "open" : ""} data-game="${esc(g.id)}">
        <summary><input type="checkbox" data-parent="${esc(g.id)}" aria-label="Select available discs for ${esc(g.name)}">
          <b>${esc(g.name)}</b><span class="mono muted">${esc(g.title_id || "Unknown Title ID")}</span>
          <span class="badge">${g.slots.length ? count(g.slots.length, "disc") : "Console only"}</span>
          ${absent ? `<span class="badge accent">${absent} missing</span>` : ""}
          ${g.review ? '<span class="badge accent">Review</span>' : ""}
        </summary>
        <div class="game-content"></div>
      </details>`;
    }
    const groupBox = out.querySelector("#g-groups");
    function populate(details) {
      const content = details.querySelector(".game-content");
      if (!details.open) { content.replaceChildren(); return; }
      if (content.childElementCount) return;
      const g = byTitle.get(details.dataset.game);
      content.innerHTML = `        ${g.conflicting_variants ? '<div class="notice">Multiple Media IDs exist for at least one disc. Select the intended release before deployment.</div>' : ""}
        ${g.missing_discs.length ? `<div class="notice">No source identified for disc ${g.missing_discs.join(", ")} of ${g.expected}. Check disc roles and region.</div>` : ""}
        ${g.slots.length ? `<div class="table-scroll"><table><thead><tr><th>Select</th><th>Disc / source</th><th>Source location</th><th>Console</th></tr></thead>
          <tbody>${g.slots.map((slot) => discRow(g, slot)).join("")}</tbody></table></div>` : "<p>No source in the selected libraries.</p>"}
        ${g.consoles.map(consoleFolder).join("")}
`;
      content.querySelectorAll("[data-fetch],[data-delete]").forEach(b => { b.disabled = !online; });
    }
    groupBox.addEventListener("toggle", (event) => {
      const d = event.target;
      if (!d.matches("details[data-game]")) return;
      sessionStorage.setItem("console-open:"+d.dataset.game,d.open ? "1" : "0");
      populate(d);
    }, true);
    groupBox.onchange = ({target:c}) => {
      if (c.dataset.parent) {
        for (const slot of byTitle.get(c.dataset.parent).slots) select(slot, c.checked);
        draw();
      } else if (c.dataset.disc) {
        select(bySlot.get(c.dataset.disc).slot, c.checked);
        if (filter === "selected") draw();
        else update();
      } else if (c.dataset.source) {
        const {game, slot} = bySlot.get(c.dataset.source);
        sourceChoices.set(slot.key, c.value);
        selected.delete(slot.key);
        chooseSource(game, slot, slot.sources.find((s) => sourceKey(s) === c.value), scanned);
        draw();
      }
    };
    groupBox.onclick = ({target}) => {
      if (target.dataset.delete) deleteDialog(target.dataset.delete).catch(reportError);
      if (target.dataset.fetch) fetchDialog(target.dataset.fetch);
    };
    function draw() {
      groupBox.innerHTML = visible().map(gameRow).join("") || "<p>No games match these filters.</p>";
      groupBox.querySelectorAll("details[open]").forEach(populate);
      update();
    }
    out.querySelector("#g-search").oninput=(e)=>{search=e.target.value;sessionStorage.setItem("console-search",search);draw();};
    out.querySelector("#g-filter").onchange=(e)=>{filter=e.target.value;if(filter === "selected") sessionStorage.removeItem("console-filter"); else sessionStorage.setItem("console-filter",filter);draw();};
    out.querySelector("#g-select-visible").onclick = () => {
      for (const slot of missing()) select(slot, true);
      draw();
    };
    out.querySelector("#g-show").onclick = () => {
      out.querySelector("#g-search").value = search = "";
      out.querySelector("#g-filter").value = filter = "selected";
      sessionStorage.removeItem("console-search");
      sessionStorage.removeItem("console-filter");
      draw();
    };
    out.querySelector("#g-clear").onclick = () => { selected.clear(); draw(); };
    out.querySelector("#g-send").onclick = () => {
      const items = picks();
      sendDialog(sendSelection(items), `Deploy to ${cur.name} · ${selectionLabel(items)}`, false).catch(reportError);
    };
    out.querySelector("#g-lib").onchange=(e)=>{scope=e.target.value;sessionStorage.setItem("console-scope",scope);resetSelection();games(out).catch(reportError);};
    out.querySelector("#g-scan").onclick=async()=>{try{const {job}=await api(`/api/consoles/${cur.id}/scan`,{method:"POST"});ctx.openJob(job);}catch(e){toast(e.message,"err");}};
    updateSelection = update;
    draw();
    gate();
  }

  async function reviewArtwork(selectedTitles) {
    const id = cur.id;
    const url = `/api/consoles/${id}/artwork`;
    const modal = el(`<div class="modal-bg"><div class="modal" role="dialog" aria-modal="true" aria-labelledby="art-header">
      <header id="art-header">Sync RomM artwork · ${esc(cur.name)}</header>
      <div class="body"><div class="art-review">Matching installed games with RomM…</div></div>
      <footer><span class="muted grow" role="status"></span><button class="btn">Close</button>
      <button class="btn primary" data-console-start="${id}" disabled>Sync covers</button></footer></div></div>`);
    document.body.append(modal);
    const q = s => modal.querySelector(s);
    const review = q(".art-review"), start = q(".primary"), close = q("footer button");
    close.onclick = () => modal.remove();
    ctx.leave?.push(() => modal.remove());
    close.focus();
    try {
      const {games, revision} = await api(url);
      if (!modal.isConnected) return;
      const matches = games.filter(g => !g.skip), skipped = games.filter(g => g.skip);
      review.innerHTML = `<p>${matches.length} of ${games.length} installed games matched. Each title gets one Aurora cover. Game files and saves stay untouched.</p>
        ${matches.length ? `<label class="field">Existing covers<select>
          <option value="missing">Keep existing covers and add missing ones</option>
          <option value="replace">Back up and replace different covers</option>
        </select></label>
        <p class="muted">${selectedTitles.size ? "Your selected games are checked below." : "All matched games are checked, regardless of the Console filters."} Aurora needs a content scan for newly installed games.</p>
        <div class="row"><button class="btn small" data-all>Select all matched</button><button class="btn small" data-clear>Clear</button></div>
        <div class="art-list">${matches.map(g => `<label class="check"><input type="checkbox" value="${esc(g.title_id)}" ${!selectedTitles.size || selectedTitles.has(g.title_id) ? "checked" : ""}>
          <span class="grow">${esc(g.name)}</span><span class="mono muted">${esc(g.title_id)}</span></label>`).join("")}</div>` : ""}
        ${skipped.length ? `<details ${matches.length ? "" : "open"}><summary>Skipped games (${skipped.length})</summary>
          <p>Refresh the RomM catalog and index its files in Settings to update matches.</p>
          ${skipped.map(g => `<p>${esc(g.name)} · ${esc(g.title_id)}<br><small class="muted">${esc(g.skip)}</small></p>`).join("")}</details>` : ""}`;
      if (!matches.length) return;
      const boxes = [...review.querySelectorAll("input")];
      const titles = () => boxes.filter(b => b.checked).map(b => b.value);
      function update() {
        const n = titles().length;
        q('[role="status"]').textContent = `${n} selected`;
        start.dataset.ready = n && !close.disabled ? "yes" : "no";
        start.disabled = !online || cur.id !== id || start.dataset.ready !== "yes";
      }
      for (const action of ["all","clear"]) q(`[data-${action}]`).onclick = () => {
        boxes.forEach(b => b.checked = action === "all");
        update();
      };
      review.onchange = update;
      update();
      start.onclick = async () => {
        const body = {revision, titles:titles(), mode:q("select").value};
        if (body.mode === "replace" && !confirm(`Sync ${body.titles.length} games? Changed covers will be backed up in Aurora before replacement.`)) return;
        close.disabled = true;
        update();
        try {
          const {job} = await api(url,{body});
          modal.remove();
          ctx.openJob(job);
        } catch(e) {
          toast(e.message,"err");
          close.disabled = false;
          update();
        }
      };
    } catch(e) { review.textContent = e.message; }
  }

  function reviewChecks(candidates, repair) {
    const id = cur.id;
    const batches = new Map();
    for (const row of candidates) {
      const key = row.dest + " · " + row.layout;
      if (!batches.has(key)) batches.set(key, []);
      batches.get(key).push(row);
    }
    const modal = el(`<div class="modal-bg"><div class="modal wide"><header>${repair ? "Review repair" : "Verify selected"} · ${esc(cur.name)}</header>
      <div class="body"><p>Read every existing file and compare its SHA-256 with the selected GOD source. Missing and different files appear in Jobs. ${repair ? "Review that report before starting the repair." : "No game files will change."}</p>
      <label class="field" ${batches.size === 1 ? "hidden" : ""}>Check one folder and layout per job<select>${[...batches].map(([key,rows]) => `<option value="${esc(key)}">${esc(key)} (${rows.length} discs)</option>`).join("")}</select></label>
      <div class="checks"></div>
      <label class="check"><input type="checkbox"><span>Update RustyBox.json in each title folder<small>Save fresh matches and clear missing or differing entries for these packages. Leave unchecked for a read-only report.</small></span></label>
      <div class="error" role="alert"></div></div>
      <footer><button class="btn">Close</button><button class="btn primary" disabled>${repair ? "Verify before repair" : "Start verification"}</button></footer></div></div>`);
    document.body.append(modal);
    const q = s => modal.querySelector(s);
    const start = q(".primary");
    start.dataset.consoleStart = String(id);
    let selection, sequence = 0;
    async function preview() {
      const n = ++sequence;
      const rows = batches.get(q("select").value);
      selection = healthSelection(rows);
      start.dataset.ready = "no";
      start.disabled = true;
      q(".error").textContent = "";
      q(".checks").innerHTML = rows.map(r => `<p><b>${esc(r.name)} · Disc ${r.source.disc} · ${esc(r.source.kind.toUpperCase())}</b><br><span class="mono">${esc(r.source.relpath)} → ${esc(r.path)}</span></p>`).join("");
      try {
        const plan = await api(`/api/consoles/${id}/send/plan`, {body:selection});
        if (sequence !== n) return;
        const cap = plan.capacity;
        const bytes = plan.entries.reduce((sum,e) => sum + e.bytes, 0);
        const issues = [...plan.problems.filter(x=>x!==cap.problem), ...plan.entries.flatMap(e => e.problems)];
        const warnings = plan.entries.flatMap(e=>e.warnings).filter(w=>/temporar|scratch/i.test(w));
        q(".checks").insertAdjacentHTML("beforeend", `<div class="notice">Up to ${fmtBytes(bytes)} to compare or replace · about ${Math.ceil(bytes / 4194304 / 60)} min at 4 MiB/s for full readback. Conversion and hashing add time.<br>${fmtBytes(cap.reserve_bytes)} console reserve · ${cap.available_bytes == null ? "free space unknown" : fmtBytes(cap.available_bytes) + " free"}${[...new Set(warnings)].map(w=>`<div>${esc(w)}</div>`).join("")}</div>`);
        if (issues.length) throw new Error(issues.join(" "));
        start.dataset.ready = "yes";
        start.disabled = !online;
      } catch (e) { if (sequence === n) q(".error").textContent = e.message; }
    }
    q("select").onchange = () => preview().catch(reportError);
    q("footer button").onclick = () => modal.remove();
    start.onclick = async () => {
      start.dataset.ready = "no";
      start.disabled = q("select").disabled = true;
      try {
        if (!online || id !== cur.id) throw new Error("Check the console connection and try again.");
        const {job} = await api(`/api/consoles/${id}/verify`, {body:{selection,save_index:q("input").checked}});
        modal.remove();
        ctx.openJob(job);
      } catch (e) { q(".error").textContent = e.message; start.dataset.ready = "yes"; start.disabled = !online; q("select").disabled = false; }
    };
    preview().catch(reportError);
  }

  // Games in a folder on the server (a mounted USB stick, a download folder), without importing first.
  async function sendFromFolder() {
    const target = cur;
    const path = await pickFolder();
    if (!path || target !== cur || !root.isConnected) return;
    let r;
    try { r = await api("/api/import/scan", { body: { source: { kind: "folder", path } } }); } catch (e) { return toast(e.message, "err"); }
    if (target !== cur || !root.isConnected) return;
    const games = r.candidates.filter((c) => c.content_kind === "game" && c.kind !== "file");
    if (!games.length) return toast("No ISOs or Games on Demand folders found there", "err");
    const modal = el(`<div class="modal-bg"><div class="modal wide" style="height:auto;max-height:90vh"><header>Send from ${esc(path)}</header><div class="body" style="padding-top:14px">
      <table><thead><tr><th style="width:28px"><input type="checkbox" id="ff-all"></th><th>Game</th><th>Type</th><th class="num">Size</th></tr></thead><tbody>${games.map((g, i) => `<tr><td><input type="checkbox" class="ff" data-i="${i}"></td><td>${esc(g.name)}${g.health ? ` <span class="badge err">damaged</span>` : ""}<div class="mono muted">${esc(g.id)}</div></td><td><span class="badge">${g.kind.toUpperCase()}</span></td><td class="num">${fmtBytes(g.size)}</td></tr>`).join("")}</tbody></table></div>
      <footer><button class="btn" id="ff-no">Cancel</button><button class="btn primary" id="ff-go">Choose where and how…</button></footer></div></div>`);
    document.body.append(modal);
    modal.querySelector("#ff-all").onchange = (e) => modal.querySelectorAll(".ff").forEach((c) => (c.checked = e.target.checked));
    modal.querySelector("#ff-no").onclick = () => modal.remove();
    modal.querySelector("#ff-go").onclick = () => {
      const sel = [...modal.querySelectorAll(".ff:checked")].map((c) => games[+c.dataset.i].id);
      if (!sel.length) return toast("Tick the games first", "err");
      modal.remove();
      if (target !== cur || !root.isConnected) return;
      sendDialog({ folder: { path, select: sel } }, `Send ${sel.length} game${sel.length === 1 ? "" : "s"} to ${cur.name}`, false).catch(reportError);
    };
  }

  // ── Sending ──
  async function sendDialog(src, heading, replace) {
    const target = cur;
    const modal = el(`<div class="modal-bg"><div class="modal wide" style="height:auto;max-height:92vh"><header>${esc(heading)}</header><div class="body" id="sd" style="padding-top:14px">
      <div class="card"><div class="row" style="align-items:flex-end;flex-wrap:wrap">
        <label class="field grow">Games folder on the console<select id="sd-dest">${cur.game_paths.map((p) => `<option>${esc(p)}</option>`).join("")}</select></label>
        <label class="field">Folder layout<select id="sd-layout"><option value="name_titleid">Game Name / TitleID</option><option value="titleid" selected>TitleID (recommended)</option></select></label></div>
        <label class="field">Verification<select id="sd-verify"><option value="size">Server checksum when available; size fallback after upload</option><option value="index">Reuse saved checksums for matching files</option><option value="checksum">Full checksum readback (checks every file again)</option></select><small id="sd-index-help" hidden>Compares the source with both saved indexes and the current console file size. Same-size changes on the console can go undetected. Choose full readback if files changed outside RustyBox.</small></label>
        <div id="sd-options"></div>
        <label class="field">After successful deployment<select id="sd-after">
          <option value="none">None</option><option value="restart_aurora" disabled>Restart Aurora</option><option value="reboot" disabled>Reboot console</option>
        </select><small id="sd-help">Checking Aurora and FTP support…</small></label>
        <label class="check" style="margin-top:10px"><input type="checkbox" id="sd-repair"><span>Repair files in this folder<small>Use the selected source to replace differing game files after verification. Keep other discs and folders.</small></span></label>
        <label class="check" style="margin-top:10px"><input type="checkbox" id="sd-rep" ${replace ? "checked" : ""}><span>Replace the game if it is already on the console<small>Verifies new files before replacement. An old copy at another path is removed after the new deployment succeeds. Saved games, add-ons and updates are kept. The plan lists exactly what is removed.</small></span></label></div>
      <div class="card"><h2>Plan</h2><div id="sd-plan" class="muted">Checking the console…</div></div></div>
      <footer><span class="muted grow" id="sd-sum"></span><button class="btn" id="sd-no">Close</button><button class="btn primary" id="sd-go" data-console-start="${cur.id}" disabled>Start</button></footer></div></div>`);
    document.body.append(modal);
    const q = (s) => modal.querySelector(s);

    q("#sd-verify").value = cur.transfer?.checksum_readback ? "checksum" : "size";
    const body = () => ({ ...src, ...transferValues(modal), after_copy: q("#sd-after").value, dest: q("#sd-dest").value, layout: q("#sd-layout").value, repair: q("#sd-repair").checked, replace: q("#sd-rep").checked, reuse_checksums: q("#sd-verify").value === "index", checksum_readback: q("#sd-verify").value === "checksum" });
    let seq = 0;
    async function refresh() {
      const my = ++seq; q("#sd-go").dataset.ready = "no"; q("#sd-go").disabled = true; q("#sd-sum").textContent = ""; q("#sd-plan").innerHTML = `<span class="muted">Checking the console…</span>`;
      try {
        const p = await api(`/api/consoles/${cur.id}/send/plan`, { body: body() });
        if (my !== seq || target !== cur || !modal.isConnected) return;
        q("#sd-plan").innerHTML = (p.problems || []).map((x) => `<div class="notice err" style="margin-bottom:8px">${esc(x)}</div>`).join("") +
          `<table><thead><tr><th>Game</th><th>What will happen</th><th class="num">Size</th></tr></thead><tbody>${p.entries.map((e) => `<tr><td>${esc(e.name)}${e.disc?` <span class="badge">Disc ${e.disc}</span>`:""}${e.package_count>1?` <span class="badge">${e.selected_discs?.length === e.package_count ? "Discs " + esc(e.selected_discs.join(", ")) : e.package_count + " packages"}</span>`:""}<div class="mono muted">${esc(e.title_id || "")}</div>
              <div class="mono muted console-location">${esc(e.source_path)}${(e.package_paths || []).map((path) => `<div>${esc(path)}</div>`).join("")}</div></td>
            <td>${e.steps.map((s, i) => `<div${/^Remove /.test(s) ? ` style="color:var(--err)"` : ""}>${i + 1}. ${esc(s)}</div>`).join("")}<div class="mono muted" style="word-break:break-all">→ ${esc(e.output)}</div>
            ${e.problems.map((x) => `<div style="color:var(--err)">⛔ ${esc(x)}</div>`).join("")}${e.warnings.map((x) => `<div style="color:var(--warn)">⚠ ${esc(x)}</div>`).join("")}</td><td class="num">${fmtBytes(e.bytes)}</td></tr>`).join("")}</tbody></table>`;
        const cap=p.capacity;
        const balance = cap.available_bytes == null ? null : cap.available_bytes - cap.upload_bytes - cap.reserve_bytes;
        const space = balance == null ? "Free space unknown" : `${fmtBytes(cap.available_bytes)} free${cap.method === "manual" ? " (manual)" : ""} · ${fmtBytes(Math.abs(balance))} ${balance < 0 ? "short" : "above reserve after upload"}`;
        q("#sd-sum").textContent = `${cap.drive || "Console"} · ${p.entries.some((e) => e.converts_iso) ? "Estimated " : ""}${fmtBytes(cap.upload_bytes)} ${q("#sd-repair").checked ? "repair space including staging" : "upload"} + ${fmtBytes(cap.reserve_bytes)} reserve · ${space}`;
        if(cap.warning) q("#sd-plan").insertAdjacentHTML("beforeend",`<div class="notice">${esc(cap.warning)}</div>`);
        q("#sd-options").innerHTML = transferOptions(p, transferValues(modal));
        const after = q("#sd-after");
        for (const option of after.options) option.disabled = option.value !== "none" && !p.actions?.[option.value];
        if (after.selectedOptions[0]?.disabled) after.value = "none";
        q("#sd-help").textContent = "Runs once after all items succeed and the console list refreshes. Skipped if nothing changed." +
          (!p.actions?.restart_aurora ? " Restart requires Aurora.xex in the configured Aurora folder and FTP restart support." : "") +
          (!p.actions?.reboot ? " FTP reboot unavailable." : "");
        q("#sd-go").dataset.ready = p.ok ? "yes" : "no";
        q("#sd-go").disabled = !p.ok || !online;
      } catch (e) { if (my === seq) q("#sd-plan").innerHTML = `<div class="notice err">${esc(e.message)}</div>`; }
    }
    ["#sd-dest", "#sd-layout", "#sd-rep", "#sd-repair", "#sd-verify"].forEach((s) => (q(s).onchange = () => {
      if (s === "#sd-repair" && q(s).checked) q("#sd-rep").checked = false;
      if (s === "#sd-rep" && q(s).checked) q("#sd-repair").checked = false;
      q("#sd-index-help").hidden = q("#sd-verify").value !== "index";
      refresh().catch(reportError);
    }));
    q("#sd-no").onclick = () => modal.remove();
    q("#sd-go").onclick = async () => {
      if (target !== cur || !root.isConnected || !online || q("#sd-go").disabled) return;
      const after = q("#sd-after");
      if (after.value !== "none" && !confirm(`${after.selectedOptions[0].textContent} on ${cur.name} after this batch? This can interrupt a game or another transfer.`)) return;
      const controls = modal.querySelectorAll("select:enabled, input:enabled, button:enabled");
      q("#sd-go").dataset.ready = "no";
      controls.forEach((control) => control.disabled = true);
      try { const { job } = await api(`/api/consoles/${cur.id}/send/start`, { body: body() }); modal.remove(); toast("Started", "ok"); ctx.openJob(job); }
      catch (e) { q("#sd-plan").insertAdjacentHTML("afterbegin", `<div class="notice err" style="margin-bottom:8px">${esc(e.message).replace(/\n/g, "<br>")}</div>`); controls.forEach((control) => control.disabled = false); q("#sd-go").dataset.ready = "yes"; q("#sd-go").disabled = !online; }
    };
    await refresh();
  }

  async function deleteDialog(path) {
    const target = cur;
    let preview;
    try { preview = await api(`/api/consoles/${target.id}/delete`, {body: {path}}); }
    catch (e) { return toast(e.message, "err"); }
    if (target !== cur || !root.isConnected) return;
    const modal = el(`<div class="modal-bg"><div class="modal"><header>Delete from ${esc(target.name)}?</header><div class="body">
      <p class="mono console-location">${esc(preview.path)}</p>
      <div class="notice err">This permanently deletes ${preview.is_dir ? "the entire folder, including any saves, updates and add-ons inside it" : "this file"} (${fmtBytes(preview.bytes)}, ${preview.files} files).</div></div>
      <footer><button class="btn" id="dl-no">Cancel</button><button class="btn danger" id="dl-yes">Delete</button></footer></div></div>`);
    document.body.append(modal);
    const [cancel, remove] = modal.querySelectorAll("button");
    cancel.onclick = () => modal.remove();
    remove.onclick = async () => {
      cancel.disabled = remove.disabled = true;
      try {
        const {job} = await api(`/api/consoles/${target.id}/delete`, {body: {path: preview.path, confirm: true}});
        modal.remove();
        ctx.openJob(job);
      } catch (e) {
        cancel.disabled = remove.disabled = false;
        toast(e.message, "err");
      }
    };
  }

  function fetchDialog(path) {
    const modal = el(`<div class="modal-bg"><div class="modal"><header>Copy console folder</header>
      <div class="body"><p class="mono console-location">${esc(path)}</p>
      <label class="field">Destination GOD library<select>${destinations.map(({library, path}, i) =>
        `<option value="${i}">${esc(library.name)} · ${esc(path.path)}</option>`).join("")}</select></label></div>
      <footer><button class="btn">Cancel</button><button class="btn primary">Copy folder</button></footer></div></div>`);
    document.body.append(modal);
    const [cancel, copy] = modal.querySelectorAll("button");
    cancel.onclick = () => modal.remove();
    copy.onclick = async () => {
      const select = modal.querySelector("select");
      const {library, path: dest} = destinations[Number(select.value)];
      copy.disabled = cancel.disabled = select.disabled = true;
      try {
        const {job} = await api(`/api/consoles/${cur.id}/fetch`, {body: {
          path, library_id: library.id, path_id: dest.id, rel: path.split("/").slice(-2).join("/"),
        }});
        modal.remove();
        ctx.openJob(job);
      } catch (e) {
        copy.disabled = cancel.disabled = select.disabled = false;
        toast(e.message, "err");
      }
    };
  }

  // ── Browse ──
  async function browse(out, path = sessionStorage.getItem("console-path") || "/") {
    if (!out.isConnected || !online) return;
    out.innerHTML = `<span class="muted">Connecting…</span>`;
    let d;
    try { d = await api(`/api/consoles/${cur.id}/ls?path=${encodeURIComponent(path)}`); } catch (e) { out.innerHTML = `<div class="notice err">${esc(e.message)}</div>`; return; }
    if (!out.isConnected || !online) return;
    sessionStorage.setItem("console-path", d.path);
    const inDrive = d.path.split("/").filter(Boolean).length >= 1;
    out.innerHTML = `<div class="card"><div class="row"><div class="grow mono" style="word-break:break-all">${esc(d.path)}</div>
      ${d.parent !== null ? `<button class="btn small" data-go="${esc(d.parent)}">⬆️ Up</button>` : ""}<button class="btn small" id="b-new" ${inDrive ? "" : "disabled"}>New folder…</button></div>
      <table style="margin-top:8px"><tbody>${d.entries.map((e) => `<tr><td>${e.is_dir ? `📁 <a href="#" data-go="${esc(d.path.replace(/\/$/, ""))}/${esc(e.name)}">${esc(e.name)}</a>` : `📄 ${esc(e.name)}`}</td><td class="num">${e.is_dir ? "" : fmtBytes(e.size)}</td>
        <td class="num">${inDrive ? `<button class="btn small" data-ren="${esc(e.name)}">Rename</button> <button class="btn small danger" data-del="${esc(e.name)}">Delete</button>` : ""}</td></tr>`).join("") || `<tr><td class="muted">Empty.</td></tr>`}</tbody></table></div>`;
    out.querySelectorAll("[data-go]").forEach((a) => (a.onclick = (ev) => { ev.preventDefault(); browse(out, a.dataset.go).catch(reportError); }));
    const full = (n) => `${d.path.replace(/\/$/, "")}/${n}`;
    out.querySelector("#b-new")?.addEventListener("click", async () => {
      const n = prompt("Name of the new folder"); if (!n) return;
      try { await api(`/api/consoles/${cur.id}/mkdir`, { body: { path: full(n) } }); if (out.isConnected) await browse(out, d.path); } catch (e) { toast(e.message, "err"); }
    });
    out.querySelectorAll("[data-ren]").forEach((b) => (b.onclick = async () => {
      const n = prompt("New name", b.dataset.ren); if (!n || n === b.dataset.ren) return;
      try { await api(`/api/consoles/${cur.id}/rename`, { body: { from: full(b.dataset.ren), to: full(n) } }); if (out.isConnected) await browse(out, d.path); } catch (e) { toast(e.message, "err"); }
    }));
    out.querySelectorAll("[data-del]").forEach((b) => (b.onclick = () => deleteDialog(full(b.dataset.del)).catch(reportError)));
  }

  head(); show();
}

// ── Set up or edit a console ──
function form(c) {
  const v = c || { name: "My Xbox 360", host: "", port: 21, user: "xbox", password: "", game_paths: ["Hdd1/Games"], aurora_path: "Hdd1/Aurora", scan_depth: 4 };
  const t = v.transfer || {};
  return `<label class="field">Name<input type="text" id="k-name" value="${esc(v.name)}"></label>
    <div class="row"><label class="field grow">Console IP address<input type="text" id="k-host" value="${esc(v.host)}" placeholder="192.168.1.50" spellcheck="false"></label>
      <label class="field" style="width:90px">Port<input type="number" id="k-port" value="${v.port}"></label></div>
    <div class="row"><label class="field grow">FTP user<input type="text" id="k-user" value="${esc(v.user)}"></label>
      <label class="field grow">FTP password<input type="password" id="k-pass" autocomplete="new-password" placeholder="${c ? (c.password_set ? "(unchanged)" : "") : "xbox"}"></label></div>
    <label class="field">Games folders on the console (one per line)<textarea id="k-paths" rows="2" spellcheck="false">${esc(v.game_paths.join("\n"))}</textarea><small class="muted">What Aurora scans for games, such as <b>Hdd1/Games</b> or <b>Usb0/Games</b>.</small></label>
    <label class="field">Aurora's folder<input type="text" id="k-aurora" value="${esc(v.aurora_path)}"></label>
    <details><summary>FTP reliability</summary>
      ${[["connect_timeout_secs", "Connection timeout (seconds)", 8, 1, 3600], ["operation_timeout_secs", "Command timeout (seconds)", 30, 1, 3600], ["transfer_timeout_secs", "Data inactivity timeout (seconds)", 60, 1, 3600], ["retries", "Retries per file", 2, 0, 10], ["retry_delay_ms", "Retry delay (milliseconds)", 1000, 0, 60000]].map(([key, label, fallback, min, max]) => `<label class="field">${label}<input type="number" data-ftp="${key}" min="${min}" max="${max}" value="${t[key] ?? fallback}"></label>`).join("")}
      <label class="field">Minimum free-space reserve (GiB)<input type="number" min="0" step="0.1" id="k-reserve" value="${(t.minimum_free_bytes ?? 1073741824) / 1073741824}"></label>
      <label class="field">Manual free space (bytes, leave empty for automatic)<input type="number" min="0" id="k-manual-space" value="${t.manual_free_bytes ?? ""}"></label>
      <label class="field">Drive for manual free space<input id="k-manual-drive" value="${esc(t.manual_free_drive || "Hdd1")}"></label>
      <label class="check"><input type="checkbox" id="k-unknown-space" ${t.allow_unknown_space ? "checked" : ""}>Allow transfers when free space is unknown</label>
      <label class="check"><input type="checkbox" id="k-checksum" ${t.checksum_readback ? "checked" : ""}>Full checksum readback by default</label>
    </details>`;
}

function read(root, id) {
  const q = (s) => root.querySelector(s);
  const o = { name: q("#k-name").value, host: q("#k-host").value, port: +q("#k-port").value || 21, user: q("#k-user").value || "xbox", password: q("#k-pass").value, game_paths: q("#k-paths").value.split("\n").map((s) => s.trim()).filter(Boolean), aurora_path: q("#k-aurora").value };
  o.transfer = Object.fromEntries([...root.querySelectorAll("[data-ftp]")].map((input) => [input.dataset.ftp, Number(input.value)]));
  o.transfer.minimum_free_bytes=Math.round(Number(q("#k-reserve").value)*1073741824);
  o.transfer.manual_free_bytes=q("#k-manual-space").value === "" ? null : Number(q("#k-manual-space").value);
  o.transfer.manual_free_drive=q("#k-manual-drive").value;
  o.transfer.allow_unknown_space=q("#k-unknown-space").checked;
  o.transfer.checksum_readback = q("#k-checksum").checked;
  if (id) o.id = id;
  return o;
}

async function testIt(root, id) {
  const out = root.querySelector("#k-info"), err = root.querySelector("#k-err");
  err.classList.add("hidden"); out.textContent = "Connecting…";
  try { const r = await api("/api/consoles/test", { body: { ...read(root, id), id } }); out.innerHTML = `<span style="color:var(--ok)">Connected.</span> Drives: ${r.drives.map(esc).join(", ")}`; return true; }
  catch (e) { out.textContent = ""; err.textContent = e.message; err.classList.remove("hidden"); return false; }
}

function setup(root, ctx) {
  root.innerHTML = `<div class="page-head"><h1>🕹️ Console</h1><div class="muted">Connect your Xbox 360 to see what is on it, compare it with your libraries and send games over your network.</div></div>
    <div class="card" style="max-width:640px"><h2>Connect your console</h2>
      <ol style="line-height:1.8;padding-left:20px"><li>On the console, start <b>Aurora</b> and switch on <b>FTP</b> in its settings (Settings → Network).</li><li>Note its IP address (shown in Aurora's network settings) and enter it below. The default login is <span class="mono">xbox</span> / <span class="mono">xbox</span>.</li></ol>
      <div style="display:flex;flex-direction:column;gap:10px;max-width:520px">${form(null)}
      <div class="row"><button class="btn" id="k-test">Test connection</button><button class="btn primary" id="k-save">Save</button><span class="muted" id="k-info"></span></div><div class="notice err hidden" id="k-err"></div></div></div>`;
  root.querySelector("#k-test").onclick = () => testIt(root, 0);
  root.querySelector("#k-save").onclick = async () => {
    try { await api("/api/consoles", { body: read(root, 0) }); location.reload(); } catch (e) { const er = root.querySelector("#k-err"); er.textContent = e.message; er.classList.remove("hidden"); }
  };
}

function editDialog(c, done, ctx) {
  const modal = el(`<div class="modal-bg"><div class="modal"><header>${c ? "Edit " + esc(c.name) : "Add a console"}</header><div class="body" style="padding-top:14px;display:flex;flex-direction:column;gap:10px">${form(c)}
    <div class="row"><button class="btn" id="k-test">Test connection</button><span class="muted" id="k-info"></span></div><div class="notice err hidden" id="k-err"></div></div>
    <footer>${c ? `<button class="btn danger" id="k-del">Remove console</button>` : ""}<span class="grow"></span><button class="btn" id="k-no">Cancel</button><button class="btn primary" id="k-save">Save</button></footer></div></div>`);
  document.body.append(modal);
  const q = (s) => modal.querySelector(s);
  q("#k-no").onclick = () => modal.remove();
  q("#k-test").onclick = () => testIt(modal, c?.id);
  q("#k-save").onclick = async () => {
    try { const saved = c ? await api(`/api/consoles/${c.id}`, { method: "PUT", body: read(modal, c.id) }) : await api("/api/consoles", { body: read(modal, 0) }); modal.remove(); done(saved); }
    catch (e) { q("#k-err").textContent = e.message; q("#k-err").classList.remove("hidden"); }
  };
  q("#k-del")?.addEventListener("click", async () => {
    if (!confirm(`Remove ${c.name} from RustyBox? Nothing on the console is touched.`)) return;
    await api(`/api/consoles/${c.id}`, { method: "DELETE" }); modal.remove(); location.reload();
  });
}
