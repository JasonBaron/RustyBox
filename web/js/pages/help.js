import { esc } from "../util.js";

export const title = "Help";

const features = {
  dashboard: "Check setup progress, offline paths, failed jobs and shortcuts to common tasks.",
  games: "Find a title by name or title ID. Compare its copies and disc numbers before selecting a source.",
  audit: "Review source validation failures and missing files. Check the mount or RomM connection before changing a library.",
  libraries: "Register storage paths and scan for ISO images, archives or Games on Demand (GOD) folders. Open a library to inspect individual files.",
  discover: "Browse the Xbox 360 catalog and check which titles are already in your collection.",
  wanted: "Track missing titles, search configured indexers and follow imports from download clients.",
  torrents: "Choose files from a torrent and monitor the download. Use only content you have permission to copy.",
  console: "Connect over FTP, scan the Xbox, browse files or send games. An offline inventory is the last saved scan. Use Check again to confirm live access.",
  drive: "Work with an Xbox drive attached to a computer. Keep the browser tab open while sharing a drive through the browser.",
  updates: "Check title updates against your game and media ID. Review the selected version and destination before installing.",
  homebrew: "Review apps, emulators, skins and application artwork for Aurora and Omni360. Installing a dashboard leaves activation to you.",
  content: "Match trainers and mods to games. Index downloads for local copies and scan the Xbox separately for installed files.",
  usb: "Prepare or back up supported USB devices. The default container has no host device access. Confirm the device and back up its contents before formatting.",
  import: "Bring files into a writable library. Copy keeps the source. Move removes it after transfer. Check the plan before starting.",
  compare: "Compare two libraries and review missing items before choosing what to send and in which direction.",
  tools: "Import a folder containing default.xex from your Xbox into a local GOD or ISO library. Optionally store the ISO in RomM. Use Console to review and send the new GOD back. You can also create an ISO from a local folder.",
  jobs: "Follow progress, pause or resume supported transfers and save logs. Removing a history entry removes the record, so review recovery options first.",
  settings: "Configure access, RomM and optional sidebar shortcuts. Hiding a shortcut leaves the page available through Quick find.",
};

const guides = [
  ["Set up a source", [
    ["console", "Xbox only", "Enable FTP in Aurora, add the console and scan its games folders. You can start without a library."],
    ["libraries?setup=local", "Local folders", "Mount your folder read-only, add the path as seen inside the container and scan the library."],
    ["settings?section=romm", "RomM", "Test the connection, then index ZAR and ISO. Include ZIP separately. Check Library audit if a source is unavailable."],
  ]],
  ["Send and verify", [
    ["console", "Choose a game", "Scan first. Match the title ID and disc, select a source and review the destination, free space and reserve. Leave Replace off to preserve existing files."],
    ["console", "Check the second pass", "Choose full checksum readback for a fresh comparison. A size match or a saved checksum alone cannot confirm the current bytes. Review the job for any game files copied."],
  ]],
  ["Recover an interrupted transfer", [
    ["jobs", "Review retry", "Restore FTP and source access. Open the original job, choose unfinished items and review the retry plan. Resolve conflicting files before starting. Verified matches are skipped."],
    ["jobs", "Retry artwork only", "If covers are pending, scan content in Aurora first. Retry the covers from the job without sending the game again."],
  ]],
];

export function render(root, ctx) {
  const {version, build, revision} = ctx.status;
  const repo = "https://github.com/JasonBaron/RustyBox";
  const published = /^[0-9a-f]{40}$/i.test(revision || "");
  const checks = published ? repo + "/commit/" + revision + "/checks" : repo + "/actions/workflows/container.yml";
  const hidden = new Set(ctx.status.hidden_pages);
  const groups = ctx.groups.map(group => [group.label || "Overview",
    group.pages.filter(page => page.id !== "help").map(page =>
      [page.id, page.label, features[page.id]])]);
  root.innerHTML = `<div class="page-head"><h1>Help</h1>
    <p class="muted">Choose a task or look up a feature. Press Ctrl K or / for Quick find.</p>
    <label class="field">Search help<input type="search" placeholder="Try FTP, checksum or artwork"></label>
    <p class="muted" role="status"></p></div><section class="card build-details">
      <div class="row">
        <div class="grow"><b>RustyBox ${esc([version, build, revision?.slice(0, 8)].filter(Boolean).join(" · "))}</b>
          <div><a href="${checks}" target="_blank" rel="noopener noreferrer">${published ? "Build and scan checks for this revision" : "GitHub build and scan history"}</a>
          · <a href="${repo}/actions/workflows/jetrel-coverage.yml" target="_blank" rel="noopener noreferrer">Coverage history</a></div>
        </div>
        <a class="btn" href="https://github.com/sponsors/JasonBaron" target="_blank" rel="noopener noreferrer">♥ Sponsor JasonBaron</a>
        <a class="btn" href="https://buymeacoffee.com/succinctrecords" target="_blank" rel="noopener noreferrer">☕ Support WB2024, original creator</a>
      </div>
    </section><div class="help-grid"></div>`;
  const input = root.querySelector("input");
  const draw = () => {
    const query = input.value.trim().toLowerCase();
    let count = 0;
    root.querySelector(".help-grid").innerHTML = [...guides, ...groups].map(([heading, items]) => {
      const matches = items.filter(item => [heading, ...item].join(" ").toLowerCase().includes(query));
      count += matches.length;
      if (!matches.length) return "";
      return `<section class="card"><h2>${esc(heading)}</h2>${matches.map(([path, label, text]) =>
        `<div><a href="#${esc(path)}">${esc(label)}</a>${hidden.has(path) ? " · Hidden shortcut" : ""}
         <p>${esc(text)}</p></div>`).join("")}</section>`;
    }).join("");
    root.querySelector("[role=status]").textContent = count
      ? `${count} matching link${count === 1 ? "" : "s"}` : "No matches. Try a shorter search.";
  };
  input.oninput = draw;
  draw();
}
