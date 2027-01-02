// Present choices without creating libraries, contacting RomM or starting a scan.
export function setupGuide({ mock, login, consoles, libs, romm, requested }) {
  if (mock) return "";
  const hasConsole = consoles.length > 0;
  const hasLibrary = libs.some(l => ["iso", "archive", "god"].includes(l.kind) && l.paths.length);
  const open = requested || (!hasConsole && !hasLibrary);
  const source = !romm ? "Status unavailable. Retry in Settings."
    : !romm.configured ? "Set the server URL, read token and mode in Docker. You can also use local folders."
    : romm.api ? "API configured. Index ZAR and ISO first. Include ZIP when needed."
    : "Mount mode configured. Check the library path and refresh the catalog.";
  return `
    <details class="card setup-guide" ${open ? "open" : ""}>
      <summary><strong>${open ? "Get started with RustyBox" : "Setup guide"}</strong></summary>
      <p>${login ? "Login enabled." : '<a href="#settings?section=security">Set a login</a> before sharing access.'}
        Start with any option. You can combine sources later.</p>
      <div class="setup-options">
        <section>
          <h2>Xbox only</h2>
          <p>${hasConsole ? "Open Console and scan the selected Xbox to see installed games." : "Enable FTP in Aurora, test the connection and save your Xbox. Scan console works without a library."}</p>
          <a class="btn small primary" href="#console">${hasConsole ? "Open console" : "Connect Xbox"}</a>
        </section>
        <section>
          <h2>Local folders</h2>
          <p>Mount a folder read-only with compose.local.yaml. Choose ISO, GOD or archive, add the container path and scan.</p>
          <a class="btn small" href="#libraries?setup=local">Add local library</a>
        </section>
        <section>
          <h2>RomM</h2>
          <p>${source}</p>
          <a class="btn small" href="#settings?section=romm">${romm?.configured ? "Review RomM" : "Set up RomM"}</a>
        </section>
      </div>
    </details>`;
}
