// Rebuild offline with Node, librsvg and ImageMagick. No third-party artwork.
import { execFileSync } from "node:child_process";
import { accessSync, constants, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
const output = fileURLToPath(new URL("../web/app-covers/", import.meta.url));
// Resolve only system and standard Homebrew installs. Never search the caller's PATH.
const binDirs = ["/usr/bin", "/opt/homebrew/bin", "/usr/local/bin"];
export function findTool(name, check = accessSync) {
  if (!["rsvg-convert", "magick"].includes(name)) throw new Error("Unsupported artwork tool");
  for (const dir of binDirs) {
    const path = join(dir, name);
    try {
      check(path, constants.X_OK);
      return path;
    } catch (error) {
      if (error.code !== "ENOENT" && error.code !== "EACCES") throw error;
    }
  }
  throw new Error("Install " + name + " in " + binDirs.join(", "));
}
const svg = ([name,title,kind,c,base,sz,icon])=>`<svg width="1024" height="640" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 640">
<defs>
<radialGradient id="bg" cx=".5" cy=".35" r=".65"><stop stop-color="${base}"/><stop offset="1" stop-color="#091223"/></radialGradient>
<linearGradient id="stripe"><stop stop-color="${c}"/><stop offset="1" stop-color="white" stop-opacity=".08"/></linearGradient>
<clipPath id="cut"><rect width="420" height="600"/></clipPath>
<g id="grid" fill="#091223">${[0,1,2,3].map(i=>`<rect x="${i%2*18}" y="${Math.floor(i/2)*18}" width="15" height="15" rx="3"/>`).join('')}</g>
<g id="sign" stroke="white" fill="none" stroke-linejoin="round" stroke-linecap="round" stroke-width="14">${icon}</g>
</defs>
<rect width="1024" height="640" fill="#091223"/>
<g font-family="Arial, sans-serif" font-weight="bold" text-anchor="middle" fill="white">
<g transform="translate(480 0)" clip-path="url(#cut)">
<rect width="420" height="600" fill="url(#bg)"/>
${[129,155,186,224,270,326].map((r,i)=>`<circle cx="210" cy="257" r="${r}" fill="none" stroke="${c}" stroke-opacity="${0.32-i*.05}" stroke-width="1.7"/>`).join('')}
<circle cx="210" cy="257" r="126" fill="#061028" opacity=".27"/>
<use href="#sign" transform="translate(210 257)"/>
<rect width="420" height="78" fill="${c}"/>
<use href="#grid" transform="translate(54 22)"/>
<text x="237" y="51" fill="#091223" font-size="34" letter-spacing="2">APPLICATION</text>
${title.length > 18 ? `<text x="210" y="452" font-size="38">${title.split(" ").slice(0,-1).join(" ")}</text><text x="210" y="494" font-size="38">${title.split(" ").at(-1)}</text>` : `<text x="210" y="478" font-size="${sz}" letter-spacing="-1.5">${title}</text>`}
<text x="210" y="531" font-size="29" fill="${c}">${kind}</text>
<rect y="590" width="420" height="10" fill="${c}"/>
</g>
<rect x="420" width="60" height="600" fill="${c}"/>
<use href="#grid" transform="translate(433 22)"/>
<text transform="translate(439 319) rotate(90)" font-size="${Math.min(32,Math.floor(785/name.length))}" fill="#091223">${name}</text>
<rect width="420" height="600" fill="url(#bg)"/>
<g clip-path="url(#cut)"><path d="M-40 360L441 28M-40 520L441 188M-40 680L441 348" stroke="url(#stripe)" stroke-width="110" opacity=".16"/>
<use href="#sign" transform="translate(210 236) scale(1.52)"/>
<text x="210" y="427" font-size="${Math.min(35,Math.floor(620/name.length))}">${name}</text>
<text x="210" y="478" font-size="22" letter-spacing="4" fill="${c}">APPLICATION</text></g></g></svg>`;
const originals = [
  [
    "XenonNow",
    "XenonNow",
    "Game streaming",
    "#6ae995",
    "#0c7255",
    63,
    "<path d=\"M-53 43H-62A34 34 0 0 1-65-25A48 48 0 0 1 26-39A41 41 0 0 1 61 43H53\"/><path d=\"M-16-20L29 10L-16 40Z\" fill=\"white\" stroke-width=\"7\"/>"
  ],
  [
    "AnyLink 360 Manager",
    "AnyLink 360",
    "Manager",
    "#53e4ec",
    "#026c87",
    58,
    "<g transform=\"rotate(-45)\"><path d=\"M-23 -33H-58A33 33 0 0 0-58 33H-23M23 -33H58A33 33 0 0 1 58 33H23M-41 0H41\"/></g>"
  ],
  [
    "FFPlay",
    "FFPlay",
    "Media player",
    "#ffb550",
    "#b74117",
    74,
    "<rect x=\"-84\" y=\"-61\" width=\"168\" height=\"122\" rx=\"23\"/><path d=\"M-15-26L26 0L-15 26Z\" stroke-width=\"7\" fill=\"white\"/>"
  ],
  [
    "Salvia",
    "Salvia",
    "Emulator frontend",
    "#cd9bff",
    "#6838c1",
    74,
    "<g stroke=\"none\" fill=\"white\" transform=\"translate(-88 -64) scale(16)\"><rect x=\"2\" y=\"0\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"0\" height=\"1.01\" width=\"1.01\"/><rect x=\"3\" y=\"1\" height=\"1.01\" width=\"1.01\"/><rect x=\"7\" y=\"1\" height=\"1.01\" width=\"1.01\"/><rect x=\"2\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"3\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"4\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"5\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"6\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"7\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"1\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"2\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"4\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"5\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"6\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"9\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"0\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"1\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"2\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"3\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"4\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"5\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"6\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"7\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"9\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"10\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"0\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"2\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"3\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"4\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"5\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"6\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"7\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"10\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"0\" y=\"6\" height=\"1.01\" width=\"1.01\"/><rect x=\"2\" y=\"6\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"6\" height=\"1.01\" width=\"1.01\"/><rect x=\"10\" y=\"6\" height=\"1.01\" width=\"1.01\"/><rect x=\"3\" y=\"7\" height=\"1.01\" width=\"1.01\"/><rect x=\"4\" y=\"7\" height=\"1.01\" width=\"1.01\"/><rect x=\"6\" y=\"7\" height=\"1.01\" width=\"1.01\"/><rect x=\"7\" y=\"7\" height=\"1.01\" width=\"1.01\"/></g>"
  ],
  [
    "Silverdash360",
    "Silverdash360",
    "Dashboard",
    "#8ac4ff",
    "#2451ab",
    48,
    "<rect x=\"-75\" y=\"-65\" width=\"60\" height=\"130\" rx=\"10\"/><rect x=\"12\" y=\"-65\" width=\"63\" height=\"50\" rx=\"10\"/><rect x=\"12\" y=\"14\" width=\"63\" height=\"51\" rx=\"10\"/>"
  ],
  [
    "Tube360",
    "Tube360",
    "Video player",
    "#ff8585",
    "#bd2044",
    68,
    "<rect x=\"-87\" y=\"-58\" rx=\"29\" width=\"174\" height=\"116\" fill=\"white\" stroke=\"none\"/><path d=\"M-18 -28L31 0L-18 28Z\" fill=\"#9e1f3f\" stroke=\"none\"/>"
  ]
];
const icons = {
  "tiles": "<rect x=\"-75\" y=\"-65\" width=\"60\" height=\"130\" rx=\"10\"/><rect x=\"12\" y=\"-65\" width=\"63\" height=\"50\" rx=\"10\"/><rect x=\"12\" y=\"14\" width=\"63\" height=\"51\" rx=\"10\"/>",
  "play": "<rect x=\"-84\" y=\"-61\" width=\"168\" height=\"122\" rx=\"23\"/><path d=\"M-15-26L26 0L-15 26Z\" stroke-width=\"7\" fill=\"white\"/>",
  "pixel": "<g stroke=\"none\" fill=\"white\" transform=\"translate(-88 -64) scale(16)\"><rect x=\"2\" y=\"0\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"0\" height=\"1.01\" width=\"1.01\"/><rect x=\"3\" y=\"1\" height=\"1.01\" width=\"1.01\"/><rect x=\"7\" y=\"1\" height=\"1.01\" width=\"1.01\"/><rect x=\"2\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"3\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"4\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"5\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"6\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"7\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"2\" height=\"1.01\" width=\"1.01\"/><rect x=\"1\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"2\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"4\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"5\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"6\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"9\" y=\"3\" height=\"1.01\" width=\"1.01\"/><rect x=\"0\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"1\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"2\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"3\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"4\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"5\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"6\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"7\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"9\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"10\" y=\"4\" height=\"1.01\" width=\"1.01\"/><rect x=\"0\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"2\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"3\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"4\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"5\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"6\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"7\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"10\" y=\"5\" height=\"1.01\" width=\"1.01\"/><rect x=\"0\" y=\"6\" height=\"1.01\" width=\"1.01\"/><rect x=\"2\" y=\"6\" height=\"1.01\" width=\"1.01\"/><rect x=\"8\" y=\"6\" height=\"1.01\" width=\"1.01\"/><rect x=\"10\" y=\"6\" height=\"1.01\" width=\"1.01\"/><rect x=\"3\" y=\"7\" height=\"1.01\" width=\"1.01\"/><rect x=\"4\" y=\"7\" height=\"1.01\" width=\"1.01\"/><rect x=\"6\" y=\"7\" height=\"1.01\" width=\"1.01\"/><rect x=\"7\" y=\"7\" height=\"1.01\" width=\"1.01\"/></g>",
  "folder": "<path d=\"M-84 47V-50Q-84-65-69-65H-22L4-39H69Q84-39 84-24V47Q84 62 69 62H-69Q-84 62-84 47ZM-82-15H82\"/>",
  "sliders": "<path d=\"M-79-49H-52M-12-49H79M-79 0H16M56 0H79M-79 49H-39M1 49H79\"/><circle cx=\"-32\" cy=\"-49\" r=\"16\"/><circle cx=\"36\" cy=\"0\" r=\"16\"/><circle cx=\"-19\" cy=\"49\" r=\"16\"/>",
  "chip": "<rect x=\"-57\" y=\"-57\" width=\"114\" height=\"114\" rx=\"12\"/><rect x=\"-20\" y=\"-20\" width=\"40\" height=\"40\" rx=\"4\"/><path transform=\"rotate(0)\" d=\"M-33-58V-80M0-58V-80M33-58V-80\"/><path transform=\"rotate(90)\" d=\"M-33-58V-80M0-58V-80M33-58V-80\"/><path transform=\"rotate(180)\" d=\"M-33-58V-80M0-58V-80M33-58V-80\"/><path transform=\"rotate(270)\" d=\"M-33-58V-80M0-58V-80M33-58V-80\"/>",
  "clock": "<circle r=\"75\"/><path d=\"M0-43V0L32 18\"/>",
  "music": "<path d=\"M-39 42V-46L61-69V18M-38-17L61-40\"/><ellipse cx=\"-59\" cy=\"48\" rx=\"20\" ry=\"15\" fill=\"white\"/><ellipse cx=\"41\" cy=\"24\" rx=\"20\" ry=\"15\" fill=\"white\"/>",
  "pad": "<path d=\"M-30-49H30Q75-60 84-3L93 44Q87 83 55 51L36 30H-36L-55 51Q-87 83-93 44L-84-3Q-75-60-30-49Z\"/><path d=\"M-58-10H-28M-43-25V5M32 1H33M53-19H54\"/>"
};
const additional = [
  ["Aurora","Dashboard","tiles"],
  ["Omni360","Dashboard","tiles"],
  ["Series360","Dashboard","tiles"],
  ["Freestyle Dash","Dashboard","tiles","FSD|Freestyle|FSD3|Freestyle3"],
  ["XeXMenu","File manager","folder"],
  ["DashLaunch","System settings","sliders"],
  ["XM360","Content manager","folder"],
  ["Simple 360 NAND Flasher","NAND utility","chip","Simple360NANDFlasher|Simple NAND Flasher"],
  ["HDD Compatibility Fixer","Xbox compatibility","chip"],
  ["TimeFixer","System clock","clock"],
  ["XeLLLaunch","System utility","chip","XellLaunch2"],
  ["XenonDumper","System utility","chip"],
  ["GamePad 36ster","Controller test","pad"],
  ["MilkyTracker","Music tracker","music"],
  ["Fakeanim","Startup animation","play"],
  ["Lightshow","Lighting utility","sliders"],
  ["XDON","Network storage","folder"],
  ["NXE2GOD","Game conversion","folder"],
  ["RetroArch 360","Multi-system","pad","RetroArch|RetroArchV3"],
  ["Amiga360","Amiga","chip","A360RF26"],
  ["3DOx","3DO","pad"],
  ["CPx3","Arcade","pixel"],
  ["DOSXbox360","DOS","chip"],
  ["DOSBox","DOS","chip","DOSBox-Beta"],
  ["XeBoyAdvance","Game Boy Advance","pad"],
  ["VBA360","Game Boy Advance","pad"],
  ["MAME360","Arcade","pixel"],
  ["FBNeo","Arcade","pixel","FBNeo2021"],
  ["FBANext","Arcade","pixel"],
  ["DSon360","Nintendo DS","pad"],
  ["FCE360","NES","pad"],
  ["PCE360","PC Engine","pad"],
  ["FreePSX","PlayStation","pad"],
  ["PCSXR-360","PlayStation","pad"],
  ["Genesis360","Mega Drive","pad"],
  ["Genesis Plus","Mega Drive","pad","GenesisPlus360"],
  ["SMS360","Master System","pad"],
  ["Snes360","Super Nintendo","pad"],
  ["ScummVM","Adventure games","pixel"],
  ["Virtual JaguarX","Atari Jaguar","pad"],
  ["PPSSPP","PSP","pad"],
  ["Homebrew","Utility","tiles"]
];
const covers = originals.map(row=>({row,aliases:[]}));
for (const [name,kind,icon,alias] of additional) {
  const [, , , color,base] = originals[covers.length%originals.length];
  const size = Math.min(68,Math.floor(660/name.length));
  covers.push({row:[name,name,kind,color,base,size,icons[icon]], aliases:alias?.split("|") || []});
}
export function generate(directory, run = execFileSync, resolve = findTool) {
  const render = resolve("rsvg-convert");
  const convert = resolve("magick");
  const env = { PATH: binDirs.join(":") };
  mkdirSync(directory, {recursive:true});
  const catalog = covers.map(({row,aliases})=>{
    const [name,,kind] = row;
    const id = name.toLowerCase().replace(/[^a-z0-9]/g,"");
    const rendered = run(render,["-z","2"],{env, input:svg(row),maxBuffer:8*1024*1024});
    run(convert,["-","-resize","1024x640!","-crop","900x600+0+0","+repage","-depth","8","-strip","-quality","94",join(directory, id+".webp")],{env, input:rendered});
    return {id,name,kind,aliases};
  });
  writeFileSync(join(directory, "catalog.json"),JSON.stringify(catalog,null,2)+"\n");
}
if (import.meta.main) generate(output);
