import { trimSlashes } from "./util.js";

// Provider-neutral view model. Title grouping does not imply a complete installation.
export const sourceKey = (s) => `${s.library_id}:${s.item_id}:${s.package || ""}`;
function mediaId(value) {
  return value && value !== "00000000" ? value.toUpperCase() : null;
}

// Keep locations attached to their own package. A matching title folder alone
// doesn't establish which release or which discs it contains.
export function consoleEvidence(source, consoles, scanned = true) {
  if (!scanned) return { status: "not_scanned", locations: [] };
  const copies = consoles.flatMap((c) => (c.packages || []).map((pkg) => ({
    ...pkg, location: pkg.path?.startsWith("/") ? pkg.path : [c.path, pkg.path].filter(Boolean).join("/"),
  })));
  const disc = copies.filter((p) => p.disc && p.disc === source.disc);
  const id = mediaId(source.media_id);
  const matches = disc.filter((p) => id && mediaId(p.media_id) === id);
  if (matches.length) {
    if (matches.every((p) => !p.health && p.verified_at_upload)) return { status: "verified_at_upload", locations: matches };
    if (matches.every(p => !p.health && p.size_confirmed)) return {status:"size_confirmed", locations:matches};
    return { status: matches.some((p) => !p.health) ? "present_unverified" : "incomplete", locations: matches };
  }
  if (disc.length) {
    const unknown = !id || disc.some((p) => !mediaId(p.media_id));
    return { status: unknown ? "unverified_release" : "different_release", locations: disc };
  }
  const uncertain = consoles.filter((c) => !c.packages?.length || c.packages.some((p) => !p.disc));
  if (uncertain.length || (!source.disc && consoles.length)) {
    return { status: "title_only", locations: (uncertain.length ? uncertain : consoles).map((c) => ({location: c.path})) };
  }
  return { status: "missing", locations: [] };
}

export function chooseSource(game, slot, source, scanned) {
  slot.source = source;
  Object.assign(slot, consoleEvidence(source, game.consoles, scanned));
  slot.selectable = Boolean(game.title_id && source.available && !source.health);
  game.review = game.conflicting_variants || !game.title_id || game.missing_discs.length > 0 ||
    game.slots.some((s) => !s.disc || ["different_release", "unverified_release", "title_only", "incomplete"].includes(s.status)
      || s.sources.some((o) => o.health) || !s.source.available);
}

export function selectionState(game, selected) {
  const eligible = game.slots.filter((s) => s.selectable);
  const count = eligible.filter((s) => selected.has(s.key)).length;
  return { disabled: !eligible.length, checked: count > 0 && count === eligible.length, indeterminate: count > 0 && count < eligible.length };
}

// A healthy RomM ZAR is the retained source. Local copies remain selectable.
const sourceRank = s => s.kind === "zar" && s.catalog_source?.provider === "romm" ? 0
  : s.library_id === -1 && s.catalog_source?.provider === "romm" ? 0.5 : s.kind === "god" ? 1 : s.kind === "iso" ? 2 : 3;

export function catalogTitles(items) {
  const titles = new Set(items.filter(i => i.catalog_source && i.title_id).map(i => i.title_id));
  return items.filter(i => i.catalog_source || titles.has(i.title_id));
}

export function groupInventory(items, consoles, scanned = true) {
  const groups = new Map();
  const get = (id, name) => {
    if (!groups.has(id)) groups.set(id, { id, name, title_id: /^[0-9A-F]{8}$/.test(id) ? id : null, slots: new Map(), consoles: [], expected: 1 });
    return groups.get(id);
  };
  for (const item of items) {
    const id = item.title_id?.toUpperCase() || `unknown:${item.library_id}:${item.item_id}`;
    const game = get(id, item.name);
    if (item.catalog_source && !game.catalogName) {
      game.catalogName = item.name;
      game.name = item.name;
    }
    const parts = item.kind === "god" && item.packages?.length ? item.packages : [null];
    for (const pkg of parts) {
      const disc = pkg ? (pkg.disc || null) : item.disc || (item.discs === 1 ? 1 : null);
      const key = disc ? String(disc) : `unknown:${item.library_id}:${item.item_id}`;
      game.expected = Math.max(game.expected, pkg?.discs || item.discs || 1);
      if (!game.slots.has(key)) game.slots.set(key, { key: `${id}:${key}`, disc, sources: [] });
      game.slots.get(key).sources.push({ ...item, disc, package: pkg?.path, media_id: pkg?.media_id || item.media_id, health: pkg ? pkg.health : (item.health || item.package_error), bytes: pkg?.bytes || item.size });
    }
  }
  for (const console of consoles) get(console.title_id.toUpperCase(), console.name).consoles.push(console);
  for (const game of groups.values()) {
    game.slots = [...game.slots.values()].sort((a, b) => (a.disc || 999) - (b.disc || 999));
    for (const slot of game.slots) {
      slot.sources.sort((a, b) => Number(Boolean(a.health) || !a.available) - Number(Boolean(b.health) || !b.available) || sourceRank(a) - sourceRank(b) || Number(!!b.catalog_source) - Number(!!a.catalog_source) || sourceKey(a).localeCompare(sourceKey(b)));
      slot.source = slot.sources[0];
    }
    const known = new Set(game.slots.map((s) => s.disc).filter(Boolean));
    game.missing_discs = game.slots.length ? Array.from({length: game.expected}, (_, i) => i + 1).filter((d) => !known.has(d)) : [];
    game.conflicting_variants = game.slots.some((s)=>new Set(s.sources.map((o)=>mediaId(o.media_id)).filter(Boolean)).size>1);
    game.searchText = [
      game.name, game.title_id,
      ...game.slots.flatMap((s) => s.sources.flatMap((o) => [o.library_name, o.relpath, o.package, o.media_id])),
      ...game.consoles.flatMap((c) => [c.path, ...(c.packages || []).flatMap((p) => [p.path, p.media_id])]),
    ].join(" ").toLowerCase();
    game.review = false;
    for (const slot of game.slots) chooseSource(game, slot, slot.source, scanned);
  }
  return [...groups.values()].sort((a, b) => a.name.localeCompare(b.name));
}

export function sendSelection(sources) {
  const items = new Map(), packages = {}, catalog_sources = {};
  for (const source of sources) {
    const key = `${source.library_id}:${source.item_id}`;
    if (source.catalog_source) catalog_sources[source.item_id] = source.catalog_source;
    items.set(key, {library_id: source.library_id, item_id: source.item_id});
    if (source.package) (packages[source.item_id] ||= []).push(source.package);
  }
  return {exact_source:true, items: [...items.values()], ...(Object.keys(catalog_sources).length ? {catalog_sources} : {}), packages: Object.fromEntries(Object.entries(packages).map(([id, paths]) => [id, [...new Set(paths)]]))};
}

// An empty or offline catalog must never hide usable local sources, even
// when the previous browser session explicitly selected the RomM filter.
export function inventoryScope(scope, {romm, items}) {
  if (scope !== "auto" && scope !== "romm") return scope;
  if (scope === "auto" && items.some(i => i.kind === "zar" || i.kind === "zip")) return "0";
  const usable = romm?.matched > 0 && items.some((item) =>
    item.catalog_source && item.available && !item.health && !item.package_error && /^[0-9a-f]{8}$/i.test(item.title_id));
  return usable ? "romm" : "0";
}

export function mountSummary(mount) {
  if (!mount) return "Refresh the RomM catalog for mount details.";
  const {iso, zar, zip, partial} = mount;
  return `${partial ? "Partial scan · " : ""}${iso} ISO/XISO · ${zar} ZAR · ${zip} ZIP.${zar || zip ? " Use Scan archives to index them for Games and Console." : ""}`;
}

// Bulk actions skip ambiguous installations. Derive targets from scan
// evidence and let the worker validate both headers again after conversion.
export function healthCandidates(groups, roots, selected = null) {
  const rows = [];
  for (const game of groups) for (const slot of game.slots) {
    if (!game.title_id || !slot.disc || (selected && !selected.has(slot.key))) continue;
    const candidates = [];
    for (const source of selected ? [slot.source] : slot.sources) {
      if (!source.available || source.health || !mediaId(source.media_id)) continue;
      const { status, locations } = consoleEvidence(source, game.consoles);
      if (locations.length !== 1 || !(selected
        ? ["verified_at_upload", "size_confirmed", "present_unverified", "incomplete"].includes(status)
        : status === "incomplete")) continue;
      const path = locations[0].location;
      const suffix = source.kind === "god" ? source.package : "00007000/" + mediaId(source.media_id);
      if (!suffix || !path.endsWith("/" + game.title_id + "/" + suffix)) continue;
      const base = path.slice(0, -("/" + game.title_id + "/" + suffix).length);
      const dest = roots.find(r => base === "/" + trimSlashes(r)) ||
        roots.find(r => base.slice(0, base.lastIndexOf("/")) === "/" + trimSlashes(r));
      if (!dest) continue;
      const layout = base === "/" + trimSlashes(dest) ? "titleid" : "name_titleid";
      candidates.push({source, path, dest, layout, name:game.name, status});
    }
    if (candidates.length && new Set(candidates.map(r => r.path)).size === 1) rows.push(candidates[0]);
  }
  return rows;
}

export function healthSelection(rows) {
  const targets = {};
  for (const {source, path} of rows) {
    (targets[source.item_id] ||= []).push({path, disc:source.disc, media_id:source.media_id});
  }
  return {...sendSelection(rows.map(r => r.source)), targets, layout:rows[0].layout, dest:rows[0].dest,
    repair:true, checksum_readback:true, after_copy:"none"};
}
