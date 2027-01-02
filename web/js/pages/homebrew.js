import {applicationArt} from "../app-artwork.js";
import { api, el, esc, fmtBytes, fmtTime, toast, reportError } from "../util.js";

export const title = "Homebrew";
const options = values => values.map(v => `<option>${esc(v)}</option>`).join("");
export async function render(root, ctx) {
  const consoles = await api("/api/consoles");
  const q = s => root.querySelector(s);
  let catalog, online = false, busy = false, left = false, generation = 0;
  const dialogs = new Set();
  ctx.leave.push(() => { left = true; dialogs.forEach(m => m.remove()); });
  root.innerHTML = `
    <div class="page-head row"><div class="grow"><h1>Homebrew</h1>
      <div class="muted">Compare installed files with ConsoleMods, XboxUnity and your own packages.</div></div>
      <a class="btn" href="#content">Arisen trainers &amp; mods</a></div>
    <section class="card">
      <div class="row">
        <label class="field grow">Console<select id="hb-console">${consoles.map(c=>`<option value="${c.id}">${esc(c.name)}</option>`).join("")}</select></label>
        <span id="hb-online" class="badge">Checking…</span>
        <button class="btn small" id="hb-check">Check connection</button>
        <button class="btn primary" id="hb-scan" disabled>Scan existing files</button>
        <button class="btn" id="hb-refresh">Refresh catalogs</button>
        <button class="btn" id="hb-import">Import file…</button>
      </div>
      <div class="row" style="margin-top:12px">
        <button class="btn" id="hb-artwork" disabled>Application artwork…</button>
        <button class="btn" id="hb-emulator">Upload emulator…</button>
        <button class="btn" id="hb-roms" disabled>Copy from RomM…</button>
        <span id="hb-folders" class="muted"></span>
      </div>
      <details><summary>Skins, dashboards and utilities</summary>
        <p>Use the Skins filter to review Aurora themes. Filter by Dashboards to try Omni360 or Series360 alongside Aurora. In File Manager launch Omni360.xex for Omni360 or default.xex for Series360. Startup settings stay unchanged.</p>
        <p>For more options, browse <a href="https://github.com/catppuccin/aurora" target="_blank" rel="noopener noreferrer">Catppuccin for Aurora ↗</a> or
        <a href="https://github.com/Tupapa2712/AnyLink360" target="_blank" rel="noopener noreferrer">AnyLink360 ↗</a>.
        Find AnyLink360 Manager under Apps. If it says Staged, use Aurora’s File Manager to open the installer. Scanning alone does not install the plugin.</p>
      </details>
      <p class="muted" id="hb-date"></p>
      <div role="status" id="hb-progress" aria-live="polite"></div>
      <div id="hb-sources"></div>
      <details id="hb-other" hidden><summary></summary><p>Files and folders outside known package destinations. RustyBox leaves them alone.</p><div></div></details>
    </section>
    <section class="card">
      <div class="row">
        <input class="grow" type="search" id="hb-search" placeholder="Search package, path or description" aria-label="Search packages">
        <select id="hb-type" aria-label="Category"></select>
        <select id="hb-source" aria-label="Source"></select>
        <select id="hb-status" aria-label="State"><option value="">All states</option>${options(["Missing","Script differs","Script matches","Newer installed","Check files","Detected","Staged","Installed","Version changed","Check variant","Manual","Not scanned"])}</select>
      </div>
      <p class="muted" id="hb-summary"></p><div id="hb-table"></div>
    </section>`;
  const picker=q("#hb-console");
  if (consoles.some(c=>String(c.id)===sessionStorage.getItem("hb-console"))) picker.value=sessionStorage.getItem("hb-console");
  const cid=()=>Number(picker.value);
  function gate(){
    picker.disabled = busy || !consoles.length;
    q("#hb-scan").disabled = busy || !online;
    q("#hb-check").disabled = busy || !cid();
    q("#hb-refresh").disabled = q("#hb-import").disabled = q("#hb-emulator").disabled = busy;
    q("#hb-artwork").disabled = busy || !catalog;
    q("#hb-roms").disabled = busy || !online || !catalog?.emulators?.length;
    q("#hb-folders").textContent = !online ? "Connect to copy ROMs." : catalog?.emulators?.length ? "Choose an emulator folder and a RomM platform." : "Install an emulator or scan /Hdd1/Emulators first.";
    root.querySelectorAll("[data-review]").forEach(b=>b.disabled = busy || !online);
  }
  function draw(){
    if (!catalog) return;
    const query=q("#hb-search").value.trim().toLowerCase();
    const filter=(selector,key,i)=>!q(selector).value || i[key]===q(selector).value;
    const shown=catalog.items.filter(i=>filter("#hb-type","category",i)&&filter("#hb-source","source",i)&&filter("#hb-status","state",i)
      && [i.title,i.description,i.target,i.filename,i.source,i.version,i.category].join(" ").toLowerCase().includes(query));
    q("#hb-summary").textContent=`${shown.length} of ${catalog.items.length} packages · Detected means the path exists. Script status compares the main Lua file, ignoring line endings and outer whitespace. Review checks every package file.`;
    q("#hb-table").innerHTML = !shown.length ? `<p>${catalog.items.length ? "No packages match these filters." : "Refresh catalogs to load packages. You can scan the Xbox before downloading anything."}</p>` :
      `<div class="hb-scroll"><table class="pkg-table"><thead><tr><th>Package</th><th>Source</th><th>On console</th><th>Action</th></tr></thead>
      <tbody>${shown.map(i=>`<tr><td><strong>${esc(i.title)}</strong> ${i.version ? `<span class="mono muted">v${esc(i.version)}</span>` : ""}
        <div class="pkg-meta">${esc(i.category)}</div>
        <div class="pkg-desc">${esc(i.description?.trimEnd().replace(/source:\s*https?:\/\/\S+$/i,"").trimEnd() || "No description supplied")}</div>
        <details><summary>Files &amp; sources</summary><div class="mono">${esc(i.filename)}</div>
        ${i.description?.match(/source:\s*(https?:\/\/\S+)\s*$/i) ? `<a href="${esc(i.description.match(/source:\s*(https?:\/\/\S+)\s*$/i)[1])}" target="_blank" rel="noopener noreferrer">Project page ↗</a>` : ""}
        ${i.url?`<p><a href="${esc(i.url)}" target="_blank" rel="noopener noreferrer">Package source ↗</a></p>`:""}
        ${i.receipt?`<p>Last reviewed ${esc(i.receipt.version)} · ${fmtTime(i.receipt.when)} · ${esc(i.receipt.source)}</p>`:""}</details></td>
        <td data-label="Source">${esc(i.source)}${i.local && i.source!=="Local package"?"<br>Local file":""}</td>
        <td data-label="Xbox"><span class="badge">${esc(i.state)}</span> <small class="muted">${esc(i.evidence)}</small>
        <div class="mono muted">${esc(i.target)}</div>
        ${i.state==="Staged" && i.filename?.toLowerCase()==="anylink360_manager.xex" ? `<p>In Aurora, open File Manager and run</p>
          <div class="mono" style="overflow-wrap:anywhere">${esc(i.target)}/AnyLink360_Manager.xex</div>
          <p>Back up your loader configuration first. For Peer Pressure, back up pploader.ini. Install online, restart, then check for PLUGIN ACTIVE in the Manager.</p>` : ""}
        ${i.shared?"<small>Shared by multiple variants</small>":""}</td>
        <td class="pkg-actions">${i.state==="Newer installed"?"Keep newer version":i.problem?esc(i.problem):`<button class="btn small" data-review="${esc(i.id)}">Review…</button>`}</td></tr>`).join("")}</tbody></table></div>`;
    gate();
  }
  async function load(){
    const n=++generation;
    online=false; gate();
    q("#hb-online").textContent=cid()?"Checking…":"No console";
    const state=cid()?api(`/api/consoles/${cid()}/status`).catch(()=>({state:"offline"})):Promise.resolve({state:"No console"});
    const [data,connection]=await Promise.all([api("/api/homebrew"+(cid()?"?console_id="+cid():"")),state]);
    if (left || n!==generation) return;
    catalog=data;
    online=connection.state==="online";
    q("#hb-online").textContent=connection.state;
    q("#hb-date").textContent=`Last scan · ${fmtTime(data.scanned)||"Never"}   /   Catalog check · ${fmtTime(data.refreshed)||"Never"}`;
    q("#hb-sources").innerHTML=data.notices.length?`<details><summary>${data.notices.length} source notices</summary>
      ${data.notices.map(s=>`<div>${esc(s)}</div>`).join("")}
      <p>Omni360 mirrors menu information only. For blocked downloads, import the listed .7z file or a saved ConsoleMods menu.</p></details>`:"";
    const other=Object.entries(data.other);
    q("#hb-other").hidden=!other.length;
    q("#hb-other summary").textContent=`Other installed paths (${other.length})`;
    q("#hb-other div").innerHTML=other.map(([p,e])=>`<p class="mono">${esc(p)} · ${esc(e)}</p>`).join("");
    for(const [select,key,label] of [["#hb-type","category","categories"],["#hb-source","source","sources"]]){
      const s=q(select), prev=s.value;
      s.innerHTML=`<option value="">All ${label}</option>`+options([...new Set(data.items.map(i=>i[key]))].sort((a, b) => String(a).localeCompare(String(b))));
      s.value=prev; if(s.selectedIndex<0)s.selectedIndex=0;
    }
    draw();gate();
    if (online && !busy && (!data.scanned || Date.now()/1000 - data.scanned > 900)) {
      runJob({action:"scan",console_id:cid()}).catch(reportError);
    }
  }
  function dialog(title,body,button){
    const m=el(`<div class="modal-bg"><div class="modal" role="dialog" aria-modal="true" aria-label="${esc(title)}">
      <header>${esc(title)}</header><div class="body" style="padding-top:14px;overflow-wrap:anywhere">${body}</div>
      <footer><button class="btn">Close</button><button class="btn primary">${esc(button)}</button></footer></div></div>`);
    dialogs.add(m);document.body.append(m);
    m.querySelector("footer button").onclick=()=>{dialogs.delete(m);m.remove();};
    m.querySelector("footer button").focus();
    return m;
  }
  function review(item,plan){
    const adds=plan.changes.filter(r=>r.action==="Add").length;
    const writes=plan.replacements+adds;
    const m=dialog(`${item.title} · ${picker.selectedOptions[0].textContent}`,`
      <p class="mono">${esc(plan.destination)}</p><p>${esc(plan.source)} · SHA-256 <span class="mono">${esc(plan.digest)}</span></p>
      <p>${adds} new · ${plan.replacements} replacements · ${fmtBytes(plan.upload)} to upload</p>
      ${plan.directories?.length?`<p>Ensure these folders exist</p>${plan.directories.map(d=>`<div class="mono">${esc(d)}</div>`).join("")}`:""}
      ${item.roms?"<p>Preserve keeps a different ROM already at that path. Applying downloads the selected files again and rechecks the plan.</p>":""}
      <p>Changed originals stay beside the files as .bak backups. Existing settings and unrelated files stay in place. Nothing is launched or enabled.</p>
      ${item.filename==="Omni360.xex"?"<p>In Aurora, open File Manager → Hdd1 → Apps → Omni360 → Omni360.xex. Launch it manually. Your default dashboard stays unchanged.</p>":""}
      ${item.filename?.toLowerCase()==="anylink360_manager.xex"?"<p>This copies only the installer. Run AnyLink360_Manager.xex in Aurora’s File Manager. RustyBox leaves plugin slots, pploader.ini and launch.ini unchanged.</p>":""}
      ${item.shared ? '<div class="notice">Multiple versions use this folder. Check the selected variant.</div>' : ""}
      <div class="notice">Only install packages you trust. Hashes verify file contents, not the publisher.</div>
      <table><thead><tr><th>Action</th><th>File</th><th>Size</th></tr></thead><tbody>
      ${plan.changes.map(r=>`<tr><td>${r.action}</td><td class="mono">${esc(r.path)}</td><td>${fmtBytes(r.bytes)}</td></tr>`).join("")}
      </tbody></table>`,writes?(plan.replacements?"Back up and update":"Install files"):plan.directories?.length?"Ensure folders":"Record match");
    m.querySelector(".primary").onclick=()=>{
      dialogs.delete(m);m.remove();
      runJob({action:"apply",console_id:cid(),item:item.id,roms:item.roms,revision:plan.revision}).catch(reportError);
    };
  }
  const status=q("#hb-progress");
  async function run(body,item,upload){
    if(busy)return;
    busy=true;gate();
    status.textContent="Starting…";
    try{
      const {job}=await (upload?upload():api("/api/homebrew",{body}));
      if(left)return;
      if(body.action==="apply"){ctx.openJob(job);return;}
      for(;;){
        const {job:j,events}=await api("/api/jobs/"+job);
        if(left)return;
        status.innerHTML=`<a href="#jobs/${job}">Job #${job}</a> · ${esc(j.step || j.status)}`;
        if(j.status==="done"){
          if(item?.artwork){
            const plan=events.find(e=>e.type==="result" && e.name==="artwork_review")?.data;
            if(!plan)throw Error("Review expired. Review the artwork again.");
            item.artwork(plan);
          }else if(item){
            const plan=events.find(e=>e.type==="result"&&e.name==="homebrew_review")?.data;
            if(!plan)throw Error("Review expired. Review this package again.");
            review(item,plan);
          }else await load();
          break;
        }
        if(["cancelled","failed"].includes(j.status))throw Error(events.findLast(e=>e.type==="error")?.message||j.error?.message||"Job "+j.status);
        await new Promise(resolve=>setTimeout(resolve,900));
      }
    }catch(e){status.textContent=e.message;status.classList.add("notice","err");}
    finally{busy=false;gate();}
  }
  function runJob(...args){status.classList.remove("notice","err");return run(...args);}
  picker.onchange=()=>{sessionStorage.setItem("hb-console",picker.value);load().catch(e=>toast(e.message,"err"));};
  q("#hb-check").onclick=()=>load().catch(e=>toast(e.message,"err"));
  q("#hb-scan").onclick=()=>runJob({action:"scan",console_id:cid()});
  q("#hb-refresh").onclick=()=>runJob({action:"refresh"});
  q("#hb-table").onclick=e=>{
    const target=e.target.closest("[data-review]");
    if(!target)return;
    runJob({action:"review",console_id:cid(),item:target.dataset.review},catalog.items.find(i=>i.id===target.dataset.review)).catch(reportError);
  };
  q("#hb-artwork").onclick=()=>{
    const id=cid();
    applicationArt({folders:online ? catalog.applications : [], consoleId:id,
      consoleName:picker.selectedOptions[0]?.textContent || "Offline",
      dialog, close:m=>{dialogs.delete(m);m.remove();},runJob,
      active:()=>!left && id===cid() && !busy
    }).catch(e=>toast(e.message,"err"));
  };
  q("#hb-roms").onclick=async()=>{
    const m=dialog("Copy games from RomM",`
      <div class="row"><label class="field grow">Xbox emulator<select id="rom-target">${options(catalog.emulators)}</select></label>
      <label class="field grow">RomM platform<select id="rom-platform"><option value="">Loading…</option></select></label></div>
      <p>Choose a compatible emulator. Review downloads a temporary copy and checks ZIPs for a single cartridge. Existing ROMs stay in place.</p>
      <details><summary>Supported cartridges</summary>NES (.nes), SNES (.sfc, .smc), Game Boy (.gb, .gbc, .gba), Genesis (.gen, .md), Master System (.sms), Game Gear (.gg), .32x, .n64, .z64, .v64, .pce, .ngp, .ngc, .ws, .wsc, .a26, .a78, .lnx, .col and .nds. .unh files and disc images are excluded.</details>
      <div class="row"><input class="grow" type="search" placeholder="Filter this page" aria-label="Filter this page">
      <button class="btn small" id="rom-prev" disabled>Previous</button><button class="btn small" id="rom-next" disabled>Next</button></div>
      <p id="rom-count" class="muted" role="status"></p><div id="rom-list"></div>`,"Review copy…");
    const get=s=>m.querySelector(s), platform=get("#rom-platform"), accept=get(".primary"),
      prev=get("#rom-prev"), next=get("#rom-next"), filter=get("[type=search]"), list=get("#rom-list"), count=get("#rom-count");
    let rows=[], page="", seq=0;
    const selected=new Map();
    accept.disabled=true;
    function summary(){
      const bytes=[...selected.values()].reduce((sum,f)=>sum+f.bytes,0);
      accept.disabled=!selected.size || selected.size>50 || bytes>128*1024**2;
      count.textContent=`${page} · ${selected.size} of 50 selected · ${fmtBytes(bytes)} of 128 MiB (also applies after extraction)`;
    }
    function drawFiles(){
      list.innerHTML=rows.map(({name,download:d},i)=>[name,d.path].join(" ").toLowerCase().includes(filter.value.trim().toLowerCase())?
        `<label class="check"><input type="checkbox" value="${i}" ${selected.has(d.file)?"checked":""}>
          <span><strong>${esc(name||d.path)}</strong> · ${fmtBytes(d.bytes)}<br><small class="muted">${esc(d.path)}</small></span></label>`:"").join("") || "<p>No matching cartridge files or ZIPs on this page.</p>";
    }
    list.onchange=e=>{
      const d=rows[e.target.value].download;
      if(e.target.checked)selected.set(d.file,d);else selected.delete(d.file);
      summary();
    };
    filter.oninput=drawFiles;
    async function browse(offset){
      const token=++seq;
      accept.disabled=prev.disabled=next.disabled=filter.disabled=true;
      rows=[];list.textContent="";count.textContent="Reading RomM…";
      if(!platform.value){count.textContent="Choose a platform.";return;}
      try{
        const data=await api(`/api/homebrew/romm?platform=${platform.value}&offset=${offset}`);
        if(token!==seq || !m.isConnected)return;
        rows=data.items;
        page=`${data.count?offset+1:0}–${offset+data.count} of ${data.total??"unknown"} games`;
        prev.disabled=!offset;next.disabled=!data.count || (data.total==null?data.count<50:offset+data.count>=data.total);
        prev.onclick=()=>browse(Math.max(0,offset-50));next.onclick=()=>browse(offset+data.count);
        filter.disabled=false;drawFiles();summary();
      }catch(e){if(token===seq)count.textContent=e.message;}
    }
    platform.onchange=()=>{selected.clear();filter.value="";browse(0).catch(reportError);};
    accept.onclick=()=>{
      const roms={folder:get("#rom-target").value,files:[...selected.values()]};
      dialogs.delete(m);m.remove();
      runJob({action:"review",console_id:cid(),roms},{title:"RomM · "+roms.folder,roms}).catch(reportError);
    };
    try{
      const {platforms}=await api("/api/homebrew/romm");
      platform.innerHTML='<option value="">Select platform</option>'+platforms.map(p=>`<option value="${p.id}">${esc(p.name)}${p.count==null?"":" · "+p.count}</option>`).join("");
      if(!platforms.length)count.textContent="No additional platforms in RomM.";
    }catch(e){count.textContent=e.message;}
  };
  q("#hb-import").onclick=()=>importDialog("Catalog");
  q("#hb-emulator").onclick=()=>importDialog("Emulators");
  function importDialog(category){
    const m=dialog("Import a package or menu",`
      <label class="field">Use file as<select id="hb-kind"><option value="Catalog">ConsoleMods package (match filename)</option>
      <option value="Menu">ConsoleModsRepo_*.ini menu</option>${options(["Apps","Homebrew","Dashboards","Skins","Plugins","Utility","Emulators","Ports","Trainers","Mods"])}</select></label>
      <p>Standalone .7z packages use the filename as the folder. Apps, Homebrew, Emulators, Ports and Dashboards also accept ZIP. Ports install under Hdd1:/Ports. Emulators get Roms, Saves and Screenshots folders. Use a stable name for updates. Maximum 128 MiB compressed and expanded.</p>
      <p>For an Aurora utility include Main.lua at the root. Skins use a custom .xzp file. Name trainer archives by title ID (for example 545407F2.7z). Plugins and dashboards are copied only. Activation stays manual.</p>
      <input type="file" accept=".7z,.zip,.ini,.xzp,.xex"><label class="check"><input type="checkbox"> Replace cached file with the same name</label>
      <p>Import stores a copy in RustyBox. Review the package before installing. Refresh catalogs after importing a menu.</p>`,"Import file");
    m.querySelector("#hb-kind").value=category;
    m.querySelector(".primary").onclick=()=>{
      const file=m.querySelector("[type=file]").files[0];
      if(!file || file.size>128*1024**2){toast("Select a file up to 128 MiB","err");return;}
      const params=new URLSearchParams({category:m.querySelector("select").value,name:file.name,replace:m.querySelector("[type=checkbox]").checked});
      dialogs.delete(m);m.remove();
      runJob({action:"import"},null,async()=>{
        const r=await fetch("/api/homebrew/import?"+params,{method:"POST",headers:{"Content-Type":"application/octet-stream"},body:file});
        if(!r.ok)throw Error((await r.json().catch(()=>({}))).message || "Import failed · HTTP "+r.status);
        return r.json();
      }).catch(reportError);
    };
  };
  q("#hb-search").oninput=draw;
  for(const id of ["#hb-type","#hb-status","#hb-source"])q(id).onchange=draw;
  await load();
}
