import { mountSummary } from "../console-inventory.js";
import { trimSlashes, api, esc, fmtTime, toast, reportError } from "../util.js";

export const title = "Settings";

export async function render(root, ctx) {
  const auth = await api("/api/auth/status");
  const st = await api("/api/settings");
  root.innerHTML = `
    <div class="page-head"><h1>Settings</h1><div class="muted">Each section saves on its own.</div></div>
    <div class="masonry">
    <div class="card">
      <h2>Conversion</h2>
      <div class="row" style="flex-direction:column;align-items:stretch;gap:10px">
        <label class="field">Worker threads for ISO to GOD (more is faster on an SSD; use 1 for a spinning disk)<input type="number" id="cv-threads" min="1" max="16" value="${st.convert_threads}"></label>
        <label class="field">Default GOD layout<select id="cv-layout"><option value="name_titleid">Game Name / TitleID</option><option value="titleid">TitleID only</option></select></label>
        <div><button class="btn primary" id="cv-save">Save</button></div>
      </div>
    </div>
    <div class="card" id="setup-romm" tabindex="-1">
      <h2>RomM library</h2>
      <p>Read Xbox 360 games from RomM. API mode uses RomM file details, titles, descriptions and covers without a shared drive.</p>
      <p class="muted" id="rm-status" role="status">Checking configuration…</p>
      <details id="rm-unavailable" hidden>
        <summary></summary>
        <p>RomM lists these files but returned HTTP 404. Check that the files are mounted in RomM and rescan Xbox 360 there. Index again here after restoring files or correcting the catalog.</p>
        <ul class="mono" style="overflow-wrap:anywhere"></ul>
      </details>
      <button class="btn" id="rm-refresh" hidden>Refresh RomM catalog</button>
      <button class="btn primary" id="rm-quick" hidden>Index ZAR and ISO</button>
      <button class="btn primary" id="rm-archives" hidden>Scan archives</button>
      <p class="muted" id="rm-hint" hidden>Scan archives creates or refreshes a read-only library of ZAR games and ZIP disc images. Choose a source per disc on <a href="#console">Console</a>. Extraction and conversion happen during deployment.</p>
      <details><summary>Walkthroughs in RomM</summary>
        <p>Set the RomM address this browser can reach. Games will link to the matching Walkthrough tab. This setting stays in this browser.</p>
        <label class="field">RomM web address<input type="url" id="rm-public" placeholder="https://romm.example.com"></label>
        <button class="btn small" id="rm-public-save">Save address</button>
      </details>
      <details id="rm-docker"><summary>Docker settings</summary>
        <p>Set <code>RUSTYBOX_ROMM_URL</code> to your RomM base URL and <code>RUSTYBOX_ROMM_TOKEN</code> to a token with platform and ROM read access. Set <code>RUSTYBOX_ROMM_MODE=api</code> for direct downloads. Mount mode remains the default and uses <code>RUSTYBOX_ROMM_ROOT</code> (default <code>/data/library</code>).</p>
        <p>Recreate RustyBox after changing the environment. For API mode, index games after file changes. For mounted libraries, scan the library and refresh the catalog.</p>
      </details>
    </div>
    <div class="card">
      <h2>Transfers and storage</h2>
      <p>Temporary ISO conversions use <span class="mono" style="overflow-wrap:anywhere">${esc(st.maintenance.scratch)}</span>. Set <code>RUSTYBOX_TEMP_DIR</code> in Docker to change it.</p>
      <p class="muted">RustyBox removes working files after each send. It checks for abandoned conversions older than ${st.maintenance.cleanup_hours} hours on startup and every six hours.</p>
      <p>History keeps up to ${st.maintenance.history} recent jobs and ${st.maintenance.events} events per job. Removing a job also removes its retry details.</p>
      <div class="row"><a class="btn small" href="#jobs">Manage history</a><a class="btn small" href="#console">Console settings</a></div>
      <p class="muted">Under Console, choose Edit to adjust FTP retries, verification and free space reserve.</p>
    </div>
    <div class="card">
      <h2>Game information (IGDB)</h2>
      <p class="muted">Cover art and details come from <a href="https://www.igdb.com" target="_blank" rel="noopener">IGDB</a>, through a free Twitch application.
        Create one at <a href="https://dev.twitch.tv/console/apps/create" target="_blank" rel="noopener">dev.twitch.tv/console</a>: set the OAuth redirect URL to <span class="mono">https://localhost</span> (it isn't used) and the client type to <b>Confidential</b>.</p>
      ${st.igdb.mock ? `<p class="notice">Mock mode: sample details are used, and nothing is sent to IGDB.</p>` : st.igdb.source === "environment"
        ? `<p class="notice">The credentials are set by environment variables (Client ID ${esc(st.igdb.client_id_hint)}). Change them there.</p>
           <div><button class="btn" id="ig-test">Test connection</button> <span id="ig-result" class="muted"></span></div>`
        : `<div class="row" style="flex-direction:column;align-items:stretch;gap:10px">
            <label class="field">Client ID<input type="text" id="ig-id" value="${esc(st.igdb_client_id)}" autocomplete="off" spellcheck="false"></label>
            <label class="field">Client Secret<input type="password" id="ig-secret" autocomplete="new-password" placeholder="${st.igdb_client_secret_set ? esc(st.igdb_client_secret_hint) + " saved. Leave blank to keep it" : ""}"></label>
            <label class="check"><input type="checkbox" id="ig-auto" ${st.igdb_auto ? "checked" : ""}><span>Look up new games automatically<small>After a scan or conversion, fetch cover art and details for games that don't have them.</small></span></label>
            <div class="row"><button class="btn" id="ig-test">Test connection</button><button class="btn primary" id="ig-save">Save</button>
              ${st.igdb_client_secret_set ? `<button class="btn danger" id="ig-remove">Remove</button>` : ""}<span id="ig-result" class="muted"></span></div>
          </div>`}
    </div>
    <div class="card">
      <h2>Sidebar shortcuts</h2>
      <p class="muted">Choose which optional tools appear in the sidebar and on the dashboard for everyone using this server. Hidden pages still work through Quick find and bookmarks.</p>
      <p class="muted">Dashboard, Games, Libraries, Console, Jobs, Settings and Help stay visible.</p>
      <form id="shortcuts">
        ${ctx.groups.map((group) => {
          const pages = group.pages.filter((p) => st.optional_pages.includes(p.id));
          if (!pages.length) return "";
          return `<div style="margin-bottom:12px"><b>${esc(group.label)}</b><div class="row" style="flex-wrap:wrap;margin-top:6px">
            ${pages.map((p) => `<label class="check"><input name="shortcut" type="checkbox" value="${p.id}" ${st.hidden_pages.includes(p.id) ? "" : "checked"}><span>${esc(p.label)}</span></label>`).join("")}
          </div></div>`;
        }).join("")}
        <div class="row"><button class="btn primary" type="submit">Save shortcuts</button><button class="btn" type="button" id="show-all">Show all</button></div>
      </form>
    </div>
    <div class="card">
      <h2>Downloads (Usenet and torrents)</h2>
      <p class="muted">Your indexers (or Prowlarr), SABnzbd, qBittorrent, the quality profile and where finished games go are set up in one place, on the Wanted page.</p>
      <div><a class="btn primary" href="#wanted" id="go-usenet">Open the download setup</a></div>
    </div>
    <div class="card">
      <h2>Automation</h2>
      <div class="row" style="flex-direction:column;align-items:stretch;gap:10px">
        <label class="field">Rescan all libraries every (minutes, 5 to 10080; 0 = never)<input type="number" id="au-scan" min="0" max="10080" value="${st.scan_interval_minutes}"></label>
        <label class="field">Tell me when jobs finish<select id="au-on"><option value="failures">Only when something fails</option><option value="all">When any job finishes</option><option value="off">Never</option></select></label>
        <label class="field">Where to send the message (ntfy, Discord, Slack or any web address that takes JSON)<input type="password" id="au-url" autocomplete="off" placeholder="${st.notify_url_set ? esc(st.notify_url_host) + " saved. Leave blank to keep it" : "https://ntfy.sh/my-topic"}"></label>
        <div class="row"><button class="btn primary" id="au-save">Save</button><button class="btn" id="au-test">Send a test message</button>${st.notify_url_set ? `<button class="btn danger" id="au-remove">Remove address</button>` : ""}<span class="muted" id="au-result"></span></div>
      </div>
    </div>
    <div class="card" id="setup-security" tabindex="-1">
      <h2>Security</h2>
      ${auth.from_environment
        ? `<p class="notice">The login is set by environment variables (user <b>${esc(auth.user)}</b>). Change it there.</p>`
        : `<p class="muted">By default anyone on your network can use RustyBox. Turn on a login to require a user name and password.</p>
          <div class="row" style="flex-direction:column;align-items:stretch;gap:10px">
            <label class="check"><input type="checkbox" id="auth-on" ${auth.enabled ? "checked" : ""}><span>Require a login</span></label>
            <label class="field">User name<input type="text" id="auth-user" value="${esc(auth.user || "")}" autocomplete="username"></label>
            <label class="field">Password (at least 8 characters)<input type="password" id="auth-pass" autocomplete="new-password" placeholder="${auth.enabled ? "leave blank to keep the current one" : ""}"></label>
            <div><button class="btn primary" id="auth-save">Save</button></div>
          </div>`}
    </div>
    </div>`;
  const section = ctx.params.get("section");
  if (section === "romm" || section === "security") {
    const target = root.querySelector("#setup-" + section);
    if (section === "romm") root.querySelector("#rm-docker").open = true;
    requestAnimationFrame(() => {
      if (target.isConnected) {
        target.focus({ preventScroll: true });
        target.scrollIntoView({ block: "center" });
      }
    });
  }
  const shortcuts = root.querySelector("#shortcuts");
  const boxes = [...shortcuts.querySelectorAll("input[name=shortcut]")];
  shortcuts.querySelector("#show-all").onclick = () => boxes.forEach((box) => { box.checked = true; });
  shortcuts.onsubmit = async (event) => {
    event.preventDefault();
    const hidden_pages = boxes.filter((box) => !box.checked).map((box) => box.value);
    const submit = shortcuts.querySelector("[type=submit]");
    submit.disabled = true;
    try {
      const saved = await api("/api/settings", { method: "PUT", body: { hidden_pages } });
      ctx.applyShortcuts(saved.hidden_pages);
      toast("Shortcuts saved", "ok");
    } catch (error) { toast(error.message, "err"); }
    finally { submit.disabled = false; }
  };
  const address = root.querySelector("#rm-public");
  address.value = localStorage.getItem("romm-web") || "";
  root.querySelector("#rm-public-save").onclick = () => {
    if (!address.value.trim()) { localStorage.removeItem("romm-web"); toast("Address cleared"); return; }
    try {
      const url = new URL(address.value.trim());
      if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || url.hash || url.search) throw Error();
      localStorage.setItem("romm-web", trimSlashes(url.href));
      toast("RomM web address saved", "ok");
    } catch { toast("Enter the HTTP or HTTPS web address without credentials or query parameters.", "err"); }
  };
  const archives = root.querySelector("#rm-archives");
  const quick = root.querySelector("#rm-quick");
  quick.onclick = () => index(true);
  archives.onclick = () => index(false);
  async function index(fast) {
    quick.disabled = archives.disabled = true;
    try {
      const {job} = await api(fast ? "/api/romm/archives?quick=true" : "/api/romm/archives", {method:"POST"});
      ctx.openJob(job);
    } catch (e) { toast(e.message, "err"); }
    finally { quick.disabled = archives.disabled = false; }
  };
  const refresh = root.querySelector("#rm-refresh");
  const status = root.querySelector("#rm-status");
  async function catalog(sync) {
    refresh.disabled = true;
    if (sync) status.textContent = "Reading Xbox 360 catalog…";
    try {
      const info = await api(sync ? "/api/romm/refresh" : "/api/romm", sync ? {method:"POST"} : {});
      archives.hidden = root.querySelector("#rm-hint").hidden = refresh.hidden = !info.configured;
      const missing = root.querySelector("#rm-unavailable");
      const paths = info.unavailable_paths || [];
      missing.hidden = !paths.length;
      missing.querySelector("summary").textContent = `Unavailable files (${paths.length})`;
      missing.querySelector("ul").innerHTML = paths.map(path => `<li>${esc(path)}</li>`).join("");
      if (info.api) {
        quick.hidden = false;
        archives.classList.remove("primary");
        archives.textContent = "Index all including ZIP";
        root.querySelector("#rm-hint").textContent = "Indexing refreshes RomM and reads Xbox headers using HTTP ranges. ZIP indexing may read most of each compressed file. Deploy, verify and repair download one selected file at a time to temporary storage.";
      }
      status.textContent = !info.configured ? "Not configured. Local libraries are available."
        : info.api ? (info.synced ? `RomM API · ${info.roms} ROMs · ${info.indexed} of ${info.files} catalog files indexed · ${info.unavailable} unavailable (404) · ${info.ambiguous} ambiguous paths excluded · ${fmtTime(info.synced)}` : "API mode · Start with Index ZAR and ISO. Include ZIP when needed.")
        : info.synced ? `${info.roms} ROMs · ${info.root} · Last refresh ${fmtTime(info.synced)} · ${info.ambiguous} ambiguous paths excluded. ${mountSummary(info.mount)}`
        : "Configured. Refresh to test the connection and load the catalog.";
    } catch (e) { status.textContent = e.message; }
    finally { refresh.disabled = false; }
  }
  refresh.onclick = () => catalog(true);
  catalog(false).catch(reportError);
  root.querySelector("#cv-layout").value = st.god_layout;
  root.querySelector("#cv-save").addEventListener("click", async () => {
    try {
      await api("/api/settings", { method: "PUT", body: { convert_threads: +root.querySelector("#cv-threads").value, god_layout: root.querySelector("#cv-layout").value } });
      toast("Saved", "ok");
    } catch (e) { toast(e.message, "err"); }
  });
  const igResult = (t, ok) => { const r = root.querySelector("#ig-result"); r.textContent = t; r.style.color = ok ? "var(--ok)" : "var(--err)"; };
  root.querySelector("#ig-test")?.addEventListener("click", async () => {
    igResult("Testing…", true);
    try {
      const body = { client_id: root.querySelector("#ig-id")?.value, client_secret: root.querySelector("#ig-secret")?.value };
      const r = await api("/api/igdb/test", { body });
      igResult(`Connected. The access token lasts about ${r.token_days} days and renews itself.`, true);
    } catch (e) { igResult(e.message, false); }
  });
  root.querySelector("#ig-save")?.addEventListener("click", async () => {
    try {
      await api("/api/settings", { method: "PUT", body: { igdb_client_id: root.querySelector("#ig-id").value, igdb_client_secret: root.querySelector("#ig-secret").value, igdb_auto: root.querySelector("#ig-auto").checked } });
      toast("Saved", "ok");
      render(root, ctx).catch(reportError);
    } catch (e) { toast(e.message, "err"); }
  });
  root.querySelector("#ig-remove")?.addEventListener("click", async () => {
    if (!confirm("Remove the saved IGDB credentials? Game details already fetched are kept.")) return;
    await api("/api/settings", { method: "PUT", body: { igdb_remove: true } });
    render(root, ctx).catch(reportError);
  });
  root.querySelector("#go-usenet").onclick = () => sessionStorage.setItem("wanted-open-setup", "1");
  root.querySelector("#au-on").value = st.notify_on;
  const note = (id, t, ok) => { const r = root.querySelector(id); r.textContent = t; r.style.color = ok ? "var(--ok)" : "var(--err)"; };
  root.querySelector("#au-save").onclick = async () => {
    try { await api("/api/settings", { method: "PUT", body: { scan_interval_minutes: +root.querySelector("#au-scan").value, notify_on: root.querySelector("#au-on").value, notify_url: root.querySelector("#au-url").value } }); toast("Saved", "ok"); render(root, ctx).catch(reportError); }
    catch (e) { toast(e.message, "err"); }
  };
  root.querySelector("#au-test").onclick = async () => {
    note("#au-result", "Sending…", true);
    try { await api("/api/notify/test", { body: { notify_url: root.querySelector("#au-url").value } }); note("#au-result", "Sent. Check your phone or channel.", true); } catch (e) { note("#au-result", e.message, false); }
  };
  root.querySelector("#au-remove")?.addEventListener("click", async () => { await api("/api/settings", { method: "PUT", body: { notify_remove: true } }); render(root, ctx).catch(reportError); });
  root.querySelector("#auth-save")?.addEventListener("click", async () => {
    try {
      const enabled = root.querySelector("#auth-on").checked;
      await api("/api/auth/config", { body: { enabled, username: root.querySelector("#auth-user").value, password: root.querySelector("#auth-pass").value || undefined } });
      ctx.loginEnabled = enabled;
      toast(enabled ? "Login saved" : "Login turned off", "ok");
      root.querySelector("#auth-pass").value = "";
    } catch (e) { toast(e.message, "err"); }
  });
}
