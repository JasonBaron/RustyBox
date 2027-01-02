//! Sending games from libraries to the console: a plan first (what goes where, what is already
//! there, what is too big for the drive, what a replace would remove), then the transfer.

use serde::Serialize;

use super::{
    Console, ConsoleGame, Sent,
    ftp::{Ftp, ftp_path},
    max_file_for, scan_games,
};
use crate::{
    convert::Ctl,
    error::Error,
    library::{Item, LibPath, tidy::expected},
    transfer::{Loc, run::GAME_CONTENT},
};

#[derive(Clone, Serialize)]
pub struct Entry {
    pub cover_rom: Option<u64>,
    pub retry_bytes: u64,
    pub catalog_source: Option<super::deployment::SourceRef>,
    pub name: String,
    pub title_id: Option<String>,
    pub kind: String,
    pub bytes: u64,
    pub converts_iso: bool,
    pub disc: Option<i64>,
    pub package_count: usize,
    pub selected_discs: Vec<u8>,
    pub source_path: String,
    pub package_paths: Vec<String>,
    pub source_bytes: u64,
    pub steps: Vec<String>,
    /// Where it ends up on the console.
    pub output: String,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
    #[serde(skip)]
    pub work: Option<Work>,
}

#[derive(Clone, serde::Deserialize, Serialize)]
pub struct Target {
    pub path: String,
    pub media_id: String,
    pub disc: u8,
}

#[derive(Clone)]
pub struct Work {
    pub(crate) romm: Option<crate::romm::Selection>,
    pub src: Loc,
    pub src_rel: String,
    pub dest: String,
    /// Old copies on the console to remove: (FTP path of the title folder, remove before sending).
    pub removals: Vec<(String, bool)>,
    pub convert: bool,
    pub archive: bool,
    pub source_bytes: u64,
    pub estimated_bytes: u64,
    pub expected_title_id: Option<String>,
    pub expected_media_id: Option<String>,
    pub expected_disc: Option<i64>,
    pub temp_root: Option<std::path::PathBuf>,
    pub packages: Vec<String>,
    pub targets: Vec<Target>,
}

#[derive(Serialize)]
pub struct Plan {
    pub actions: super::completion::Available,
    pub console: String,
    pub dest: String,
    pub entries: Vec<Entry>,
    pub problems: Vec<String>,
    pub ok: bool,
    pub capacity: super::capacity::Capacity,
}

pub struct Options<'a> {
    /// The games folder to send into, as the user wrote it (default: the console's first).
    pub dest: Option<&'a str>,
    pub layout: &'a str,
    pub replace: bool,
}

fn fmt_bytes(n: u64) -> String {
    let u = ["B", "KB", "MB", "GB", "TB"];
    let (mut v, mut i) = (n as f64, 0);
    while v >= 1024.0 && i < u.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", u[i])
    }
}

/// Something to send: a game from a library, or one found in a folder (a USB stick, say).
#[derive(Clone)]
pub struct SendItem {
    pub(crate) romm: Option<crate::romm::Selection>,
    pub name: String,
    pub title_id: Option<String>,
    /// `iso` or `god`.
    pub kind: String,
    pub relpath: String,
    pub size: i64,
    pub available: bool,
    pub content_kind: String,
    pub health: Option<String>,
    pub discs: Option<i64>,
    pub disc: Option<i64>,
    pub media_id: Option<String>,
    pub reused: bool,
    pub packages: Vec<super::Package>,
    pub loc: Loc,
}

impl SendItem {
    // A title folder's indexed metadata describes only one of its containers.
    pub fn select_packages(&mut self, packages: Vec<super::Package>) {
        if let [p] = packages.as_slice() {
            self.disc = (p.disc > 0).then_some(i64::from(p.disc));
            self.media_id = Some(p.media_id.clone());
        } else {
            self.disc = None;
            self.media_id = None;
        }
        self.discs = packages
            .iter()
            .map(|p| i64::from(p.discs))
            .chain(self.discs)
            .max();
        self.size = packages.iter().map(|p| p.bytes as i64).sum();
        self.health = packages.iter().find_map(|p| p.health.clone());
        self.packages = packages;
    }

    pub fn from_library(item: &Item, lp: &LibPath) -> SendItem {
        SendItem {
            romm: None,
            name: item.game_name.clone().unwrap_or_else(|| item.name.clone()),
            title_id: item.title_id.clone(),
            kind: item.kind.clone(),
            relpath: item.relpath.clone(),
            size: item.size,
            available: item.available,
            content_kind: item.content_kind.clone(),
            health: item.health.clone(),
            discs: item.discs,
            disc: item.disc,
            media_id: item.media_id.clone(),
            reused: false,
            packages: vec![],
            loc: Loc::of(lp),
        }
    }
}

pub fn build(
    console: &Console,
    ftp: &mut Ftp,
    items: &[SendItem],
    opt: &Options,
) -> Result<Plan, Error> {
    let mut problems = Vec::new();
    let dest_root = match opt.dest {
        Some(d) => {
            let d = ftp_path(d);
            if !console
                .game_paths
                .iter()
                .any(|g| ftp_path(g).eq_ignore_ascii_case(&d))
            {
                return Err(Error::validation(format!(
                    "{d} isn't one of this console's games folders. Add it to the console first."
                )));
            }
            d
        }
        None => ftp_path(&console.game_paths[0]),
    };
    // Read each games directory once for the whole batch. Replacement needs full metadata.
    let on_console: Vec<ConsoleGame> = if opt.replace {
        let never = || false;
        let quiet = |_: f32, _: &str| {};
        scan_games(
            ftp,
            console,
            &Ctl {
                cancelled: &never,
                progress: &quiet,
            },
        )?
    } else {
        scan_games_quick(ftp, console)
    };
    let max = max_file_for(&dest_root);
    let mut entries = Vec::new();
    let mut title_names = std::collections::HashMap::<String, String>::new();
    let mut seen_dest = std::collections::HashMap::<String, Vec<Option<i64>>>::new();
    for item in items {
        let name = item.name.clone();
        let archive = matches!(item.kind.as_str(), "zar" | "zip");
        let converting = item.kind == "iso" || archive;
        let mut e = Entry {
            cover_rom: None,
            retry_bytes: 0,
            catalog_source: None,
            converts_iso: converting,
            disc: if item.packages.len() > 1 {
                None
            } else {
                item.disc
            },
            package_count: item.packages.len(),
            selected_discs: item
                .packages
                .iter()
                .map(|p| p.disc)
                .filter(|&d| d > 0)
                .collect(),
            source_path: item.relpath.clone(),
            package_paths: item.packages.iter().map(|p| p.path.clone()).collect(),
            source_bytes: item.size.max(0) as u64,
            name: name.clone(),
            title_id: item.title_id.clone(),
            kind: item.kind.clone(),
            bytes: item.size.max(0) as u64,
            steps: vec![],
            output: String::new(),
            problems: vec![],
            warnings: vec![],
            work: None,
        };
        if item.discs.unwrap_or(1) > 1 {
            e.warnings.push("Disc roles are not automatically classified. Installation-only or additional-content discs may need Content deployment rather than GOD.".into());
        }
        if !item.available {
            e.problems
                .push("This game's folder is offline right now".into());
        }
        if item.content_kind != "game" {
            e.problems.push(format!(
                "This is {} content. Use Install content for add-ons and updates.",
                if item.content_kind == "dlc" {
                    "add-on (DLC)"
                } else {
                    "other"
                }
            ));
        }
        if let Some(h) = &item.health {
            e.problems.push(format!("Source needs review. {h}"));
        }
        // Converted ISOs and existing GODs use the same selected layout.
        let rel = match (item.kind.as_str(), &item.title_id) {
            ("god" | "iso" | "zar" | "zip", Some(t)) => {
                let canonical = title_names
                    .entry(t.to_uppercase())
                    .or_insert_with(|| name.clone());
                expected(opt.layout, t, Some(canonical))
            }
            ("god" | "iso" | "zar" | "zip", None) => {
                e.problems.push("Title ID is missing; rescan this source before deployment so the selected layout can be applied".into());
                String::new()
            }
            (k, _) => {
                e.problems
                    .push(format!("{k} items can't be sent to the games folder"));
                String::new()
            }
        };
        let dest = format!("{dest_root}/{rel}");
        e.output = dest.clone();
        let seen = seen_dest.entry(dest.to_ascii_lowercase()).or_default();
        let discs = if item.packages.is_empty() {
            vec![item.disc.filter(|&d| d > 0)]
        } else {
            item.packages
                .iter()
                .map(|p| (p.disc > 0).then_some(i64::from(p.disc)))
                .collect()
        };
        for disc in discs {
            if !seen.is_empty() && (disc.is_none() || seen.contains(&None) || seen.contains(&disc))
            {
                e.problems.push("Duplicate or unknown disc numbers share a destination. Choose one source per disc.".into());
                break;
            }
            seen.push(disc);
        }
        let tree = if archive || item.romm.is_some() {
            Ok(Vec::new())
        } else {
            item.loc.tree(&item.relpath)
        };
        let tree = match tree {
            Ok(t) => t,
            Err(err) => {
                e.problems.push(format!("Can't read the source: {err}"));
                entries.push(e);
                continue;
            }
        };
        let checked_tree = super::deployment::selected_tree(&tree, &e.package_paths);
        let preflight = if converting {
            super::paths::validate(&dest)
        } else {
            super::paths::preflight(&dest, &checked_tree)
        };
        if let Err(err) = preflight {
            e.problems.push(err.to_string());
        }
        e.bytes = checked_tree
            .iter()
            .filter(|t| !t.is_dir)
            .map(|t| t.size)
            .sum();
        if converting {
            let source_size = if let Some(remote) = &item.romm {
                e.steps.push(format!(
                    "Download {} from RomM to temporary storage and check the selected file",
                    fmt_bytes(remote.download.bytes)
                ));
                if archive {
                    e.steps.push(format!(
                        "Extract and verify the selected {} disc",
                        item.kind.to_uppercase()
                    ));
                }
                e.warnings.push(format!(
                    "Allow {} of temporary space including the download and reserve.",
                    fmt_bytes(remote.required())
                ));
                remote.image_bound
            } else if archive {
                let Loc::Local(root) = &item.loc else {
                    return Err(Error::validation(
                        "Archives require a local read-only mount",
                    ));
                };
                let source =
                    crate::archive::Source::open(root, &item.relpath, item.size.max(0) as u64)?;
                e.steps.push(
                    if item.kind == "zar" {
                        "Extract ZAR, verify SHA-256 and rebuild the disc image"
                    } else {
                        "Extract the selected disc from ZIP and verify its CRC"
                    }
                    .into(),
                );
                e.warnings.push(format!(
                    "Allow {} of temporary space including reserve. Only this disc is staged.",
                    fmt_bytes(
                        source.image_bound
                            + super::pipeline::estimate(source.image_bound)
                            + 1024 * 1024 * 1024
                    )
                ));
                source.image_bound
            } else if let Some(path) = item.loc.local_path(&item.relpath) {
                match crate::convert::god::inspect_iso(&path) {
                    Ok((tid, _, _, used)) => {
                        if item
                            .title_id
                            .as_ref()
                            .is_some_and(|t| !t.eq_ignore_ascii_case(&tid))
                        {
                            e.problems
                                .push("ISO metadata no longer matches its indexed Title ID".into());
                        }
                        used
                    }
                    Err(err) => {
                        e.problems.push(format!("Cannot inspect ISO: {err}"));
                        item.size.max(0) as u64
                    }
                }
            } else {
                item.size.max(0) as u64
            };
            e.bytes = super::pipeline::estimate(source_size);
            if !archive && item.romm.is_none() {
                let stage = if item.loc.local_path(&item.relpath).is_none() {
                    source_size
                } else {
                    0
                };
                e.warnings.push(format!(
                    "Allow {} of temporary space including reserve.",
                    fmt_bytes(
                        e.bytes
                            .saturating_add(stage)
                            .saturating_add(1024 * 1024 * 1024)
                    )
                ));
            }
            e.steps.push("Convert ISO to GOD in temporary storage, transfer and verify, then clean up temporary output; original source is preserved".into());
            e.warnings.push("Transfer size is an estimate until conversion finishes. Temporary storage is checked before conversion.".into());
        }
        if item.reused {
            e.steps.push("Reuse an existing GOD package matched by Title ID, Media ID and disc; no ISO conversion needed".into());
        }
        if let Some(max) = max.filter(|_| !converting)
            && let Some(big) = checked_tree
                .iter()
                .filter(|t| !t.is_dir)
                .max_by_key(|t| t.size)
            && big.size > max
        {
            e.problems.push(format!(
                "A file of {} is too big for a USB stick (FAT32 holds files under 4 GB). {}",
                fmt_bytes(big.size),
                if item.kind == "iso" {
                    "Convert the ISO to GOD first: its files are small."
                } else {
                    ""
                }
            ));
        }
        // What is already on the console.
        let mut removals = Vec::new();
        if opt.replace {
            if item.kind != "god" && !converting {
                e.warnings.push(
                    "Replace only swaps Games on Demand folders; an ISO is simply overwritten if it has the same name."
                        .into(),
                );
            } else if let Some(t) = &item.title_id {
                for g in on_console
                    .iter()
                    .filter(|g| g.title_id.eq_ignore_ascii_case(t))
                {
                    if g.content
                        .iter()
                        .filter(|c| GAME_CONTENT.iter().any(|x| x.eq_ignore_ascii_case(c)))
                        .count()
                        == 0
                    {
                        continue;
                    }
                    if !g.path.eq_ignore_ascii_case(&dest)
                        && (item.discs.unwrap_or(1) > 1
                            || item.packages.len() > 1
                            || g.packages.len() > 1
                            || g.packages.iter().any(|p| p.discs > 1))
                    {
                        e.problems.push(format!("Replacing this copy could remove other discs in {}. Use the existing folder layout or turn off Replace.", g.path));
                        continue;
                    }
                    removals.push((g.path.clone(), g.path.eq_ignore_ascii_case(&dest)));
                }
            }
        } else if ftp.repair {
            if item.kind != "god" && !converting {
                e.problems
                    .push("Repair needs a GOD source or temporary GOD conversion.".into());
            }
            e.steps.push("Repair missing and differing game files here using the selected source. Keep other folders and discs.".into());
        } else if let Ok(Some(st)) = ftp.stat(&dest)
            && (st.is_dir || st.size > 0)
        {
            e.warnings.push(
                "This folder already exists. Leave Replace off to verify existing files and send missing ones. A conflicting file stops this item."
                    .into(),
            );
        }
        if !opt.replace
            && let Some(t) = &item.title_id
        {
            // Found elsewhere on the console under another name?
            for g in on_console
                .iter()
                .filter(|g| g.title_id.eq_ignore_ascii_case(t))
                .filter(|g| !g.path.eq_ignore_ascii_case(&dest))
            {
                e.warnings.push(format!(
                    "This game is already on the console as \"{}\". Tick Replace to swap that copy for this one.",
                    g.path
                ));
            }
        }
        e.steps.push(format!(
            "Copy {} to the console; verify before promoting each file",
            fmt_bytes(e.bytes)
        ));
        if removals.iter().any(|(p, _)| p.eq_ignore_ascii_case(&dest)) {
            e.warnings.push("Files are replaced individually after verification. Unrelated existing files are preserved; the folder is not treated as proof of a complete game.".into());
        }
        for (p, _) in removals
            .iter()
            .filter(|(p, _)| !p.eq_ignore_ascii_case(&dest))
        {
            e.steps.push(format!("Remove the old copy \"{p}\" once the new one is verified (saved games, add-ons and updates are kept)"));
        }
        e.work = Some(Work {
            romm: item.romm.clone(),
            src: item.loc.clone(),
            src_rel: item.relpath.clone(),
            dest,
            removals,
            convert: converting,
            archive,
            source_bytes: item.size.max(0) as u64,
            estimated_bytes: e.bytes,
            expected_title_id: item.title_id.clone(),
            expected_media_id: item.media_id.clone(),
            expected_disc: item.disc,
            temp_root: None,
            packages: e.package_paths.clone(),
            targets: vec![],
        });
        entries.push(e);
    }
    if entries.is_empty() {
        problems.push("Choose at least one game".into());
    }
    let mut upload_bytes = 0u64;
    for entry in &entries {
        if let Some(work) = &entry.work {
            let estimate = if work.convert {
                work.estimated_bytes
            } else {
                super::capacity::estimate(
                    ftp,
                    &work.dest,
                    &super::deployment::selected_tree(
                        &work.src.tree(&work.src_rel)?,
                        &work.packages,
                    ),
                    opt.replace || ftp.repair,
                )?
            };
            upload_bytes = upload_bytes
                .checked_add(estimate)
                .ok_or_else(|| Error::validation("Transfer size overflow"))?;
        }
    }
    let capacity = super::capacity::check(ftp, &dest_root, upload_bytes)?;
    if let Some(problem) = &capacity.problem {
        problems.push(problem.clone());
    }
    let ok = problems.is_empty() && entries.iter().all(|e| e.problems.is_empty());
    Ok(Plan {
        actions: super::completion::Available::probe(ftp, console).unwrap_or_default(),
        capacity,
        console: console.name.clone(),
        dest: dest_root,
        entries,
        problems,
        ok,
    })
}

/// Look for both layouts without descending into every title's content directories.
fn scan_games_quick(ftp: &mut Ftp, c: &Console) -> Vec<ConsoleGame> {
    let mut out = Vec::new();
    for root in &c.game_paths {
        let root = ftp_path(root);
        let Ok(top) = ftp.list(&root) else { continue };
        for e in top.into_iter().filter(|e| e.is_dir) {
            let path = format!("{root}/{}", e.name);
            if super::is_title_id(&e.name) {
                out.push(game_at(&path, &e.name));
            } else if let Ok(inner) = ftp.list(&path) {
                for x in inner
                    .into_iter()
                    .filter(|x| x.is_dir && super::is_title_id(&x.name))
                {
                    out.push(game_at(&format!("{path}/{}", x.name), &x.name));
                }
            }
        }
    }
    out
}

fn game_at(path: &str, title_id: &str) -> ConsoleGame {
    ConsoleGame {
        title_id: title_id.to_uppercase(),
        name: String::new(),
        path: path.to_string(),
        content: vec![],
        size: 0,
        packages: vec![],
    }
}

/// Remove a game's own files from a title folder on the console, leaving saved games, add-ons,
/// updates and anything else. The folder (and a now-empty name folder above it) goes only if
/// nothing else is in it.
pub fn remove_old_copy(ftp: &mut Ftp, path: &str) -> Result<String, Error> {
    let mut kept = Vec::new();
    for e in ftp.list(path)? {
        if e.is_dir && GAME_CONTENT.iter().any(|g| g.eq_ignore_ascii_case(&e.name)) {
            ftp.delete_tree(&format!("{path}/{}", e.name))?;
        } else {
            kept.push(e.name);
        }
    }
    if kept.is_empty() {
        ftp.remove_dir(path)?;
        let parent = super::ftp::parent(path);
        if parent.matches('/').count() >= 2 && ftp.list(&parent).is_ok_and(|l| l.is_empty()) {
            let _ = ftp.remove_dir(&parent);
        }
        Ok(format!("removed {path}"))
    } else {
        Ok(format!(
            "removed the game from {path} and kept {}",
            kept.join(", ")
        ))
    }
}

/// Carry out one entry. Returns a note for the log.
/// A reviewed repair must still resolve to the same live package, even if
/// the console or source changed while queued. Never use a client path for IO.
pub fn check_targets(ftp: &mut Ftp, w: &Work) -> Result<(), Error> {
    if w.targets.is_empty() {
        return Ok(());
    }
    let tree = super::deployment::selected_tree(&w.src.tree(&w.src_rel)?, &w.packages);
    super::paths::preflight(&w.dest, &tree)?;
    let headers: Vec<_> = tree
        .iter()
        .filter(|e| !e.is_dir && !e.rel.contains(".data/"))
        .collect();
    if headers.len() != w.targets.len() {
        return Err(Error::conflict("Package selection changed. Scan again."));
    }
    for h in headers {
        let path = format!("{}/{}", w.dest, h.rel);
        let target = w.targets.iter().find(|t| t.path == path).ok_or_else(|| {
            Error::conflict(format!(
                "Selected package does not match {path}. Check the folder layout."
            ))
        })?;
        let source = w.src.read(&format!("{}/{}", w.src_rel, h.rel), 0, 0x2000)?;
        let remote = ftp.read(&path, 0, 0x10000)?;
        for bytes in [&source, &remote] {
            let header = crate::xbox::stfs::parse(bytes).map_err(Error::validation)?;
            if !header
                .title_id
                .eq_ignore_ascii_case(super::ftp::file_name(&w.dest))
                || target.disc == 0
                || target.disc != header.disc_number
                || target.media_id == "00000000"
                || !target.media_id.eq_ignore_ascii_case(&header.media_id)
                || crate::xbox::meta::content_kind(Some(header.content_type)) != "game"
            {
                return Err(Error::conflict(format!(
                    "Title, disc or Media ID changed at {path}. Scan again."
                )));
            }
        }
    }
    Ok(())
}

pub fn run_entry(
    ftp: &mut Ftp,
    w: &Work,
    overwrite: bool,
    ctl: &Ctl,
    report: &dyn Fn(super::deployment::UploadSample<'_>),
) -> Result<(String, bool), Error> {
    super::paths::preflight(
        &w.dest,
        &super::deployment::selected_tree(&w.src.tree(&w.src_rel)?, &w.packages),
    )?;
    ctl.check()?;
    check_targets(ftp, w)?;
    let mut notes = Vec::new();
    let s: Sent = super::deployment::send_selected(
        ftp,
        &w.src,
        &w.src_rel,
        &w.dest,
        super::deployment::SendOptions {
            overwrite,
            packages: &w.packages,
        },
        ctl,
        Some(report),
    )?;
    notes.push(format!(
        "sent {} file(s){}",
        s.files,
        if s.skipped > 0 {
            format!(", {} already there", s.skipped)
        } else {
            String::new()
        }
    ));
    for (p, _) in w
        .removals
        .iter()
        .filter(|(p, _)| !p.eq_ignore_ascii_case(&w.dest))
    {
        notes.push(remove_old_copy(ftp, p)?);
    }
    if s.recovered_bytes > 0 {
        notes.push(format!(
            "{} recovered from verified temporary files",
            fmt_bytes(s.recovered_bytes)
        ));
    }
    notes.push(format!(
        "{} size checked, {} checksum verified, {} reused from index, {} retries",
        s.size_checked, s.checksum_verified, s.reused, s.retries
    ));
    Ok((notes.join("; "), s.files > 0))
}
