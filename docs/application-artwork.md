# Application artwork

Open **Homebrew → Scan existing files → Application artwork**. Pick the installed folder, use the suggested cover or browse all covers, then choose Aurora, Omni360 or both. **Custom image** accepts PNG, JPEG or WebP up to 8 MiB and 4096 pixels per side. Use a portrait front or a 900 × 600 wrap with the front on the right.

Choose **Review artwork** to see each destination, file size and action. **Apply artwork** rechecks the review, stages each change and verifies the final file over FTP. Matching files are skipped. Replaced originals stay in the same directory as `rb-app-*.bak`. Jobs shows the backup paths. Each dashboard is updated independently. If one fails, review again to see what remains.

The picker uses directly installed folders under `Hdd1/Apps`, `Hdd1/Emulators`, `Hdd1/Dashboards` and `Hdd1/Tools`. The folder needs a launchable Xbox executable. Nested installs may require manual handling. Artwork leaves the dashboard categories, games and startup settings alone.

- **Aurora** needs the correct dashboard folder under **Console → Edit** and an existing content scan. RustyBox reads a copy of the catalog in memory, matches a unique directory and executable, then targets that record’s GameData cover. Applications often share a title ID. If you have multiple matches or a missing record, check the scan paths and rescan.
- **Omni360** needs `Hdd1/Apps/Omni360/Omni360.xex` and a scan path that includes the selected app. Its Apps and Emulators shelves use the folder name as the cover key. RustyBox writes the front to CustomCovers and refuses conflicting BIN or JPEG overrides. Check for duplicate folder names if two apps share artwork.
- Reopen the dashboard if artwork is cached. A rescan may also be necessary after moving an application.

## Included covers

The offline set has 47 named covers and a general Homebrew cover for unlisted applications. These are original labels. No executables, BIOS files, games or third-party logos are included. Check the package source, installation instructions and compatibility with your console before installing anything.

| Use | Applications |
| --- | --- |
| Dashboards | Aurora, Freestyle Dash, Omni360, Series360, Silverdash360 |
| Media and streaming | FFPlay, MilkyTracker, Tube360, XenonNow |
| Accessories and files | AnyLink 360 Manager, GamePad 36ster, XeXMenu, XDON, XM360 |
| Console utilities | DashLaunch, Fakeanim, HDD Compatibility Fixer, Lightshow, NXE2GOD, Simple 360 NAND Flasher, TimeFixer, XeLLLaunch, XenonDumper |
| Frontends | RetroArch 360, Salvia |
| Arcade | CPx3, FBANext, FBNeo, MAME360 |
| Computers and adventure games | Amiga360, DOSBox, DOSXbox360, ScummVM |
| Nintendo | DSon360, FCE360, Snes360, VBA360, XeBoyAdvance |
| Sega | Genesis360, Genesis Plus, SMS360 |
| Sony | FreePSX, PCSXR-360, PPSSPP |
| Other systems | 3DOx, PCE360, Virtual JaguarX |

For package availability check **Homebrew → Refresh catalogs**. The [ConsoleMods menus mirrored by Omni360](https://github.com/JustGillin/omni360/tree/v0.50.0-beta/tools/data/homebrew) supplied many of the app names and folder aliases. Other sources include [AnyLink360](https://github.com/Tupapa2712/AnyLink360), [Omni360](https://github.com/JustGillin/omni360) and [XenonNow](https://github.com/PrincessGhostFace/XenonNow). A cover can be used with a manual installation even when no package is available in the catalog. Tools that modify the console require separate review.

## Maintaining the set

Edit [the generator](../scripts/app-covers.mjs) and run `node scripts/app-covers.mjs` with Node 24, librsvg and ImageMagick installed. The generator only searches `/usr/bin`, `/opt/homebrew/bin` and `/usr/local/bin`. Review the rendered names and run `node tests/app_artwork.mjs`. The [manifest](../web/app-covers/catalog.json) and WebP files ship with the embedded web assets. Normal builds and the running service do not need the generator or internet access for the cover set.
