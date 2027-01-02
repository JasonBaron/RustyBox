import { api, esc, fmtBytes, reportError } from "../util.js";
import { pickFolder } from "../picker.js";
import { openConvert } from "../convert.js";

export const title = "Tools";

export async function render(root, ctx) {
  const [devices, libraries, romm] = await Promise.all([api("/api/consoles"), api("/api/libraries"), api("/api/romm").catch(() => ({configured:false}))]);
  const destinations = libraries.filter(l => ["god","iso"].includes(l.kind))
    .flatMap(l => l.paths.filter(p => p.writable && !p.remote_url && !p.role)
      .map(p => `<option value="${p.id}">${l.kind.toUpperCase()} · ${esc(l.name)} · ${esc(p.label || p.path)}</option>`));
  root.innerHTML = `
    <div class="page-head"><h1>Tools</h1><div class="muted">One-off jobs on files and folders. Everything shows a plan first.</div></div>
    <div class="card" style="max-width:720px">
      <h2>Create an ISO from a game folder</h2>
      <p class="muted">Pack a folder containing a game (with its <span class="mono">default.xex</span>) into a disc image, saved into one of your ISO libraries.</p>
      <div class="row"><button class="btn primary" id="mk">Choose a folder…</button><span class="mono muted" id="mk-path"></span></div>
    </div>
    <form id="xex-import" class="card" style="max-width:720px">
      <h2>Import an extracted Xbox 360 game</h2>
      <p class="muted">Choose the folder containing default.xex. RustyBox pulls one disc over FTP and leaves the original on the Xbox. To reinstall, choose a GOD library here and send the indexed game from Console after the job completes.</p>
      <div class="row">
        <label>Xbox <select required name="device">${devices.map(c => `<option value="${c.id}">${esc(c.name)}</option>`).join("")}</select></label>
        <label class="grow">Game folder <input required name="source" placeholder="/Hdd1/Games/My Game"></label>
      </div>
      <label>Save to <select name="dest">${destinations.join("")}${romm.configured ? '<option value="">RomM only (ISO)</option>' : ""}</select></label>
      ${romm.configured ? '<label><input type="checkbox" name="romm"> Also store the rebuilt ISO in RomM</label><p class="muted">Refresh the RomM catalog first. Uploads need ROM write access. If RomM already lists this title, choose local storage only. Scan RomM after uploading.</p>' : ""}
      <p class="muted">Rebuilt images contain the files installed on your Xbox. Missing or modified game files can affect playability.</p>
      <p role="status" class="mono" style="white-space:pre-wrap;overflow-wrap:anywhere"></p>
      <button class="btn primary" type="submit">Review import</button>
    </form>`;
  setupImport(root.querySelector("#xex-import"), ctx, devices.length, destinations.length || romm.configured);
  root.querySelector("#mk").onclick = async () => {
    const folder = await pickFolder();
    if (!folder) return;
    root.querySelector("#mk-path").textContent = folder;
    openConvert({ op: "create", sourceFolder: folder, title: "Create ISO", onStarted: (job) => ctx.openJob(job) }).catch(reportError);
  };
}

function setupImport(form, ctx, hasConsole, hasStorage) {
  const button = form.querySelector("button");
  const status = form.querySelector('[role="status"]');
  const fields = form.elements;
  if (!hasConsole || !hasStorage) {
    status.textContent = !hasConsole ? "Add a console first." : "Add a writable GOD or ISO library, or configure RomM.";
    button.disabled = true;
    return;
  }
  let reviewed;
  function reset() {
    reviewed = null;
    status.textContent = "";
    button.textContent = "Review import";
    if (fields.romm) fields.romm.disabled = !fields.dest.value;
  }
  reset();
  form.addEventListener("input", reset);
  async function submit() {
    if (button.disabled) return;
    const path = "/api/consoles/" + fields.device.value + "/xex/";
    const body = {
      source: fields.source.value.trim(),
      path_id: Number(fields.dest.value) || null,
      romm: !fields.dest.value || Boolean(fields.romm?.checked)
    };
    const controls = Array.from(fields).filter(f => !f.disabled);
    controls.forEach(f => { f.disabled = true; });
    try {
      if (reviewed) {
        const { job } = await api(path + "start", { body: { ...body, reviewed } });
        reset();
        await ctx.openJob(job);
      } else {
        status.textContent = "Checking the game folder and storage…";
        reviewed = await api(path + "plan", { body });
        status.textContent = [
          reviewed.title_id + " · Media " + reviewed.media_id + " · Disc " + reviewed.disc + " · " + reviewed.files + " files · " + fmtBytes(reviewed.bytes),
          "Temporary and output space required " + fmtBytes(reviewed.required),
          reviewed.output && "Local output " + reviewed.output,
          reviewed.romm_iso && "RomM upload " + reviewed.romm_iso
        ].filter(Boolean).join("\n");
        button.textContent = "Start import";
      }
    } catch (error) {
      reset();
      status.textContent = error.message;
    } finally {
      controls.forEach(f => { f.disabled = false; });
    }
  }
  form.addEventListener("submit", event => {
    event.preventDefault();
    submit().catch(reportError);
  });
}
