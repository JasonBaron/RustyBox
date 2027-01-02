import {esc, fmtBytes, toast} from "./util.js";

export function bestCover(folder, covers) {
  const slug = s => s.toLowerCase().replace(/[^a-z0-9]/g, "");
  const id = slug(folder.split("/").at(-1));
  return covers.find(c => c.id === id || c.aliases.some(a => slug(a) === id))?.id || "homebrew";
}

export async function applicationArt({folders, consoleId, consoleName, dialog, close, runJob, active}) {
  const response = await fetch("/assets/app-covers/catalog.json");
  if (!response.ok) throw Error("Could not load the bundled covers");
  const covers = (await response.json()).sort((a,b) => a.name.localeCompare(b.name));
  if (!active()) return;
  const m = dialog("Application artwork · " + consoleName, `
    <div class="art-editor">
      <img class="art-preview" alt="Application cover preview">
      <div>
        <label class="field">Installed folder<select id="art-folder">${folders.map(p=>`<option>${esc(p)}</option>`).join("")}</select></label>
        ${folders.length ? "" : "<p>Scan existing files to select an installed application.</p>"}
        <div class="row">
          <label><input name="art-type" type="radio" value="stock" checked> Use default</label>
          <label><input name="art-type" type="radio" value="custom"> Custom image</label>
        </div>
        <label class="field" id="art-stock">Bundled artwork (${covers.length})
          <select>${covers.map(c=>`<option value="${esc(c.id)}">${esc(c.name)} · ${esc(c.kind)}</option>`).join("")}</select>
        </label>
        <div id="art-custom" hidden>
          <label class="field">PNG, JPEG or WebP up to 8 MiB<input type="file" accept="image/png,image/jpeg,image/webp"></label>
          <small>Use a portrait front or a 900 × 600 wrap with the front on the right.</small>
        </div>
        <div class="row">
          <label><input type="checkbox" id="art-aurora" checked> Aurora</label>
          <label><input type="checkbox" id="art-omni"> Omni360</label>
        </div>
      </div>
    </div>
    <p class="muted">Aurora needs an existing scan record. Omni360 uses Hdd1/Apps/Omni360. Review shows each file before you write it.</p>
    <details><summary>Browse all covers</summary><div class="art-grid">
      ${covers.map(c=>`<button type="button" data-cover="${esc(c.id)}"><img loading="lazy" alt="${esc(c.name)}" src="/assets/app-covers/${esc(c.id)}.webp"></button>`).join("")}
    </div></details>`, "Review artwork");
  const q = s => m.querySelector(s);
  const folder=q("#art-folder"), file=q("[type=file]"), stock=q("#art-stock select"),
    custom=q("[value=custom]"), preview=q(".art-preview"), submit=q(".primary"),
    aurora=q("#art-aurora"), omni=q("#art-omni");
  const refresh=()=>{
    const image=file.files[0];
    q("#art-stock").hidden=custom.checked;
    q("#art-custom").hidden=!custom.checked;
    submit.disabled=!folder.value || !(aurora.checked || omni.checked) ||
      (custom.checked && (!image?.size || image.size>8*1024**2));
    preview.hidden=custom.checked && !image;
    preview.classList.toggle("custom",custom.checked);
    if (!custom.checked) preview.src="/assets/app-covers/"+stock.value+".webp";
    else if (image && image.size<=8*1024**2) {
      const url=URL.createObjectURL(image);
      const img=new Image();
      img.onload=()=>{if (custom.checked && file.files[0]===image) preview.src=url; URL.revokeObjectURL(url);};
      img.onerror=()=>{URL.revokeObjectURL(url);submit.disabled=true;toast("Choose a valid cover image","err");};
      img.src=url;
    } else if (image) {preview.hidden=true; toast("Choose a cover up to 8 MiB","err");}
  };
  const suggest=()=>{ stock.value=bestCover(folder.value,covers); };
  m.onchange=e=>{if(e.target===folder)suggest();refresh();};
  q(".art-grid").onclick=e=>{
    const b=e.target.closest("[data-cover]");
    if (!b) return;
    stock.value=b.dataset.cover;
    q("[value=stock]").checked=true;
    q("details").open=false;
    refresh();
  };
  suggest();refresh();
  submit.onclick=()=>{
    const params=new URLSearchParams({console_id:consoleId,folder:folder.value,aurora:aurora.checked,omni:omni.checked});
    const body=custom.checked?file.files[0]:new Blob();
    if(!custom.checked) params.set("stock",stock.value);
    const upload=async()=>{
      const r=await fetch("/api/homebrew/artwork?"+params,{method:"POST",headers:{"Content-Type":"application/octet-stream"},body});
      if(!r.ok)throw Error((await r.json().catch(()=>({}))).message || "Artwork request failed · HTTP "+r.status);
      return r.json();
    };
    close(m);
    runJob({action:"review"}, {artwork(plan){
      const writes=plan.changes.filter(v=>v.action!=="Skip");
      const review=dialog("Review cover · "+consoleName,`
        <p>${esc(folder.value)}</p>
        ${plan.changes.map(v=>`<p><strong>${esc(v.action)}</strong> · ${fmtBytes(v.bytes)}<br><span class="mono">${esc(v.path)}</span></p>`).join("")}
        <p>${writes.length ? "Replacements are backed up beside the original. Check Jobs for verified files and backup paths." : "All covers match. No transfer needed."}</p>`,
        "Apply artwork");
      const button=review.querySelector(".primary");
      button.hidden=!writes.length;
      button.onclick=()=>{
        params.set("revision",plan.revision);
        close(review);
        runJob({action:"apply"},null,upload);
      };
    }},upload);
  };
}
