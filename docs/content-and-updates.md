# Content and title updates

## Content (mods, homebrew, trainers, saves, cheats, patches)

**Content** in the sidebar uses the public **Arisen Studio** database (`db.arisen.studio`). Press **Download Arisen catalog** once. **Refresh Arisen** fetches the catalog separately from local scans. A network failure keeps the previous catalog. Game names and covers use indexed RomM metadata when available. Search by game, title ID, package, description, author or mode. **Only games I have** includes RomM API titles.

- **Install…** on the console: the plan shows the files and where each goes (placeholders such as `{AURORAPATH}`, `{CATEGORYID}` and `{NAME}` are filled in; `Hdd:\\` becomes `/Hdd1/`). Then a job downloads the file, unpacks a zip, and sends each file. When an install path names one file but the zip has several (a readme beside the trainer), the file with that name is sent.
- **Keep a copy…** downloads the files into a library of the same kind as `TitleID/Name/file`, so you can install from your own library later (**Install on console…** on any non-game library item; the destination is suggested from the kind of library and can be changed).
- Cheats are data (nothing to install) and patches are for the Xenia emulator, so those two can be browsed and kept but not installed on the console.

### Local validation

RustyBox checks configured local Trainers, Mods, Homebrew, Game saves and Title updates libraries at startup and hourly when due. Opening Content also requests a check when due. **Check local files** forces a fresh pass. Existing Custom indexes can supply matches. Use Libraries to scan those roots first. Opening Content never installs a package. If Xenia patches are stored separately, add that folder as a second read-only **Title updates** library. Keep the console update folder separate.

- **Validated** means each required file has a local copy that passed the checks. ZIPs match by title or category, package, filename and mirror version and URL where applicable. A loose trainer XEX needs a matching title ID and single named target. RustyBox checks ZIP paths, expansion limits, CRC, expected targets and XEX2 headers. Xenia patch copies are compared with the cached patch. The limit is 128 MiB per matched file and 128 MiB unpacked, with up to 2,048 ZIP entries.
- **Needs review** includes packages with any failed copy. Expand **Library files** for the reason or the SHA-256 of a passing file. Duplicate copies are left alone. These checks cannot confirm publisher identity, compatibility or which cheats a trainer provides.
- **Install from library** prefers a passing ZIP. Select another validated copy or choose a fresh download. RustyBox checks the selected local file's size and modification time and compares its staged SHA-256 before transfer. Local checks are cached under `/config/content-checks.json`.

Expand **Library files** and choose **Delete local file** to remove a single download from a writable content library. Confirm the path and size. The action leaves other copies and the console alone. Linked paths, read-only libraries and generic Custom folders are excluded.

Install paths normally stay on `Hdd1`, `Usb0` or `Usb1`. With **Console → Edit → Aurora folder** set to `Game`, a trainer can also go under `/Game/User/Trainers/<TitleID>/`. Aurora must be running and `/Game/Aurora.xex` must be present at install time. Parent traversal is refused, escaping ZIP entries are skipped and remote downloads are restricted to the configured database site.

### Xbox inventory

Opening **Content → Trainers** or **Mods** checks the selected online console when its inventory is over 15 minutes old or missing. Use **Scan Xbox** to refresh immediately. This job only reads the Xbox. It scans the configured Aurora folder under `User/Trainers` and `Trainers`, plus `/Hdd1/Trainers`, `/Hdd1/Mods` and `/Hdd1/Arisen Studio`. Expand the last scan to see paths checked and up to 100 unmatched files. A failed scan keeps the previous snapshot in RustyBox. Scan again after external changes.

- **Installed on Xbox** requires every named file for the catalog entry. Manual copies can match by title ID or mod category and filename. A mod in `/Hdd1/Mods/<package>` can also match by package and filename. This indicates file presence, not whether the mod is enabled or compatible.
- **Review** flags multiple possible matches, incomplete or split file sets and unsupported targets. RustyBox never moves files discovered by scanning.
- **Update available** requires an older known numeric version. RustyBox remembers versioned catalog installs and rechecks the file hash during scans. For manual installs it can read a small plain-text `<filename>.version` alongside the file, or `version.txt` in a folder named for the package. Without version evidence the installed version stays unknown. Catalog entries without a version cannot advertise an update.

Combine **Validated** and **Not found on Xbox** to see local copies ready to install. Clear **Only games I have** if you want to see all catalog entries. **Review update** opens the usual install plan. Check the destination carefully if the manual copy is elsewhere. Installing at the catalog location leaves the other copy intact.

## Homebrew

1. Check the Aurora folder under **Console → Edit**. It must contain `Aurora.xex`. The `/Game` alias is usable while Aurora is running.
2. Opening **Homebrew** checks an online console when its scan is missing or over 15 minutes old. **Scan existing files** forces a refresh. This lists known paths over FTP and hashes small Lua entry points. Previously scanned paths stay available offline. Unmatched items are under **Other installed paths**.
3. **Refresh catalogs** checks the [ConsoleMods Homebrew Store](https://consolemods.org/wiki/Xbox_360:Homebrew_Store) menus and [XboxUnity AuroraScripts](https://github.com/XboxUnity/AuroraScripts). When a menu fails, RustyBox can retain its last saved copy or use [Omni360](https://github.com/JustGillin/omni360/tree/master/tools/data/homebrew) for Apps, Emulators and Homebrew. Check **Source notices**. The mirror only provides menu metadata. Its package URLs still point to ConsoleMods.
4. Select **Review**. Detected means a matching path exists. Script matches or differs refers to the main Lua file only. Review compares all packaged files using SHA-256. Look at the target, source and proposed changes, especially when multiple variants use the same directory. Numeric utility downgrades are blocked. Lua comparisons ignore the UTF-8 BOM, line endings and surrounding whitespace. Check other package versions manually before updating. A manual installation can be recorded without an upload when the files match.
5. Confirm the individual install or update. The job rechecks the plan, stages files and reads back each upload before renaming. It preserves recognized settings and unrelated files. Replaced files remain alongside their replacements as `rb*.bak`. Review the Jobs log for backup paths or an incomplete rollback after a disconnect. No package is executed or enabled. Activate plugins, skins and dashboards separately.

### Importing local files

**Import file** stores a copy under `/config/homebrew/import`. Refresh catalogs after adding a menu. Standalone uploads appear immediately. Replace cached file only changes the local import. Review is still required before copying to the console.

| Input | Mapping |
| --- | --- |
| `ConsoleModsRepo_<menu>.ini` | Local menu overrides that online menu until removed from the import directory. |
| ConsoleMods package | Use the exact .7z filename from Files & sources to supply a blocked download. The local file takes precedence. |
| Apps or Dashboards | `/Hdd1/Apps/<name>` |
| Emulators, Homebrew, Mods or Plugins | `/Hdd1/<category>/<name>`. Mods here are staged separately from game files. |
| Utility | Aurora utility with Main.lua at the archive root. Installs under `<Aurora>/User/Scripts/Utility/<name>`. |
| Trainers | Use `<8-digit title ID>.7z` with trainer subfolders inside. Destination is `<Aurora>/User/Trainers/<title ID>`. |
| Skins | Custom XUIZ .xzp files go directly into `<Aurora>/Skins`. Default.xzp is protected. |

For standalone .7z files use a stable filename matching the installed folder. An enclosing directory of the same name is stripped. Stay within 128 MiB compressed and expanded, 1,500 files and FATX path limits. Docker includes 7z, prlimit and timeout. Multipart packages and special destinations such as LIVE are manual. Only import trusted sources. Hashes detect changes and transfer errors but do not establish publisher authenticity.

### Emulators and RomM

1. Use **Homebrew → Upload emulator** with a trusted Xbox 360 build. ZIPs for Emulators, Apps, Homebrew and Dashboards must include an Xbox 360 executable. A single enclosing ZIP directory is stripped. Use a stable package name like `Example.zip` to target `/Hdd1/Emulators/Example`.
2. Review and install. RustyBox creates `Roms`, `Saves` and `Screenshots` below the emulator. Point the emulator to those paths if it uses a different layout. You can also scan a manually installed folder.
3. With RomM API mode enabled, choose **Copy from RomM** and pair a platform with a compatible emulator. The selection spans pages for that platform. Each batch supports 50 files and 128 MiB before and after extraction. Raw cartridge files and ZIPs with one supported cartridge are eligible. Disc sets, BIOS installation and emulator-specific configuration are separate.
4. Review the filenames. RustyBox adds the RomM file ID for stable FATX names. Applying fetches the selected files again, checks the reviewed plan and reads back uploads. Existing ROMs at the same path are preserved even if different. RomM remains read-only.

### Dashboard options

[Series360](https://x360.pistatrack.com/dashboard) 0.12.145 uses a pinned ZIP checksum. New installs use `/Hdd1/Apps/Series360`. Existing Series360 folders in Apps, Tools or Dashboards take precedence. Multiple locations block the review. Launch `default.xex` manually. RustyBox leaves Aurora and boot settings alone.

The Skins category includes three [Aurora skins](https://github.com/theodor-ubp/xbox360-skins-aurora). Install only from sources you trust. For [AnyLink360](https://github.com/Tupapa2712/AnyLink360), review [Manager 6.1.0](https://github.com/Tupapa2712/AnyLink360/releases/tag/v6.1.0) in Apps or import the standalone Manager XEX. The GitHub release must match its SHA-256. Staged means the installer is ready to open in Aurora. RustyBox leaves plugin variants, activation and boot settings to the Manager. If the installed Manager is detected under /Hdd1/Apps/AnyLink 360 Manager, follow the [upstream update instructions](https://github.com/Tupapa2712/AnyLink360#update-from-53-or-earlier) for your installed version.

### Game-specific extras

**Games → Trainers and mods** searches Content by title ID. The owned filter includes RomM API titles. Set **Settings → RomM library → Walkthroughs in RomM** to the browser-accessible RomM base URL on each browser. Expand a RomM game to open its Walkthrough tab. [RomM manages walkthrough imports](https://docs.romm.app/5.5.0/using/walkthroughs/) and the guides remain in RomM.

## Title updates

**Updates** in the sidebar works with a library of kind **Title updates**.

- **In your library**: every file with an STFS header of content type `000B0000` is listed with its game, TU number and media ID, and whether it **fits** (its media ID is one of the game's known discs, or a disc you own), is for **another release?**, or is **unknown**.
- **Find updates on XboxUnity**: search by name or title ID, see every update per media ID, and download the ones you tick (a download must really be a title update package, not an error page).
- **Install on the console**: updates go to `Content/0000000000000000/<TitleID>/000B0000/` on the drive of your first games folder.
- **On the console** shows which games already have updates installed.
