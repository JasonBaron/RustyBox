//! Installing a mod, trainer, save or app on the console: work out where each file goes, then
//! (in a job) download, unpack and send it over FTP.
//!
//! Install paths come from a database on the internet and from files, so they are never trusted:
//! they are turned into plain console paths, must stay inside a real drive, and zip entries that
//! try to climb out of their folder are skipped.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{Db, Item};
use crate::{
    console::{
        Console,
        ftp::{Ftp, ftp_path},
        send_tree,
    },
    convert::{Ctl, plan::safe_name},
    error::Error,
    transfer::Loc,
};

/// Where a file to install comes from.
#[derive(Clone)]
pub enum Source {
    Url(String),
    Indexed {
        root: PathBuf,
        rel: String,
        bytes: u64,
        mtime: i64,
        sha256: String,
    },
    Local {
        loc: Loc,
        rel: String,
    },
    Package {
        loc: Loc,
        rel: String,
        bytes: u64,
    },
}

#[derive(Clone)]
pub struct SpecFile {
    pub name: String,
    pub source: Source,
    /// Install paths with the placeholders filled in, as console paths.
    pub targets: Vec<String>,
}

#[derive(Clone)]
pub struct Spec {
    pub title: String,
    pub files: Vec<SpecFile>,
}

#[derive(Debug, Serialize)]
pub struct PlanFile {
    pub name: String,
    pub from: String,
    pub targets: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Plan {
    pub title: String,
    pub files: Vec<PlanFile>,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
    pub ok: bool,
}

/// Fill in the placeholders in an install path and make it a console path inside a drive.
pub fn resolve_template(
    t: &str,
    item_name: &str,
    category: &str,
    title_id: Option<&str>,
    console: &Console,
) -> Result<String, Error> {
    let aurora = ftp_path(&console.aurora_path);
    let filled = t
        .replace("{AURORAPATH}", &aurora)
        .replace("{CATEGORYID}", category)
        .replace("{NAME}", &safe_name(item_name))
        .replace("{TITLEID}", &title_id.unwrap_or("").to_uppercase());
    if let (Some(a), Some(b)) = (filled.find('{'), filled.find('}'))
        && a < b
    {
        return Err(Error::validation(format!(
            "The install path \"{t}\" uses {} which RustyBox doesn't know how to fill in",
            &filled[a..=b]
        )));
    }
    let keep_dir = filled.ends_with(['/', '\\']);
    let mut p = ftp_path(&filled);
    if filled.chars().any(char::is_control) || p.split('/').any(|s| matches!(s, "." | "..")) {
        return Err(Error::validation(format!(
            "The install path \"{t}\" isn't valid"
        )));
    }
    let drive = p
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or("")
        .to_lowercase();
    // Game points at the running app. Restrict it to Aurora's trainer subtree.
    let game_trainer = aurora.eq_ignore_ascii_case("/Game")
        && trainer_path(&p)
        && (t.starts_with("{AURORAPATH}")
            || t.trim_start_matches('/')
                .to_ascii_lowercase()
                .starts_with("game/"));
    if !(matches!(drive.as_str(), "hdd1" | "usb0" | "usb1") || game_trainer)
        || p.matches('/').count() < 2
    {
        return Err(Error::validation(format!(
            "The install path \"{t}\" doesn't go to a folder on the console's drives"
        )));
    }
    if game_trainer {
        crate::console::paths::validate(&p)?;
        if let Some(tid) = title_id
            && !p
                .split('/')
                .nth(4)
                .is_some_and(|v| v.eq_ignore_ascii_case(tid))
        {
            return Err(Error::validation(
                "Trainer path does not match the game title ID",
            ));
        }
    }
    if keep_dir && !p.ends_with('/') {
        p.push('/');
    }
    Ok(p)
}

fn trainer_path(p: &str) -> bool {
    let mut parts = p.trim_start_matches('/').split('/');
    ["Game", "User", "Trainers"]
        .iter()
        .all(|s| parts.next().is_some_and(|x| x.eq_ignore_ascii_case(s)))
        && parts.next().is_some_and(super::is_title_id)
        && parts.next().is_some_and(|s| !s.is_empty())
}

/// A spec for something in the database.
pub fn spec_for(item: &Item, console: &Console) -> Result<Spec, Vec<String>> {
    let mut problems = Vec::new();
    let mut files = Vec::new();
    if item.files.is_empty() || item.files.iter().all(|f| f.install_paths.is_empty()) {
        return Err(vec![format!(
            "{} has nothing to install on the console. Use Download to keep it in a library.",
            item.name
        )]);
    }
    for f in &item.files {
        let mut targets = Vec::new();
        for t in &f.install_paths {
            match resolve_template(
                t,
                &item.name,
                &item.category,
                item.title_id.as_deref(),
                console,
            ) {
                Ok(p)
                    if trainer_path(&p)
                        && (item.kind != "trainers"
                            || item.title_id.is_none()
                            || !t.starts_with("{AURORAPATH}")) =>
                {
                    problems.push("Only Aurora trainer templates can use the Game alias".into())
                }
                Ok(p) => targets.push(p),
                Err(e) => problems.push(e.to_string()),
            }
        }
        files.push(SpecFile {
            name: if f.name.is_empty() {
                item.name.clone()
            } else {
                f.name.clone()
            },
            source: Source::Url(f.url.clone()),
            targets,
        });
    }
    if problems.is_empty() {
        Ok(Spec {
            title: item.name.clone(),
            files,
        })
    } else {
        Err(problems)
    }
}

/// A spec for a file or folder from a library, to go to a folder on the console.
pub fn spec_for_local(
    name: &str,
    loc: Loc,
    rel: &str,
    dest: &str,
    console: &Console,
) -> Result<Spec, Vec<String>> {
    let target =
        resolve_template(dest, name, "", None, console).map_err(|e| vec![e.to_string()])?;
    Ok(Spec {
        title: name.to_string(),
        files: vec![SpecFile {
            name: name.to_string(),
            source: Source::Local {
                loc,
                rel: rel.to_string(),
            },
            targets: vec![if target.ends_with('/') {
                target
            } else {
                format!("{target}/")
            }],
        }],
    })
}

/// Only standalone, shared-content packages. Never infer a title from a filename.
pub fn package(loc: Loc, rel: &str) -> Result<Spec, Error> {
    use crate::xbox::stfs;
    let stat = loc
        .stat(rel)?
        .filter(|s| !s.is_dir && s.size >= stfs::HEADER_LEN as u64 && s.size <= u32::MAX as u64)
        .ok_or_else(|| Error::validation("Expected one standalone Xbox 360 package under 4 GiB"))?;
    let h = stfs::parse(&loc.read(rel, 0, stfs::HEADER_LEN as u64)?).map_err(Error::validation)?;
    let name = rel.rsplit('/').next().unwrap_or_default();
    if !matches!(h.magic.as_str(), "LIVE" | "PIRS")
        || matches!(h.title_id.as_str(), "00000000" | "FFFFFFFF")
        || name.is_empty()
        || name.contains('\\')
    {
        return Err(Error::validation(
            "Expected a LIVE or PIRS package with a valid Title ID",
        ));
    }
    let kind = match h.content_type {
        2 => "DLC",
        0xD0000 => "Arcade",
        0xB0000 if !name.to_ascii_lowercase().starts_with("tu_") => "Title update",
        _ => {
            return Err(Error::validation(
                "Only standalone DLC, Arcade games and Content-folder title updates are supported. Use the GOD library for multi-file games.",
            ));
        }
    };
    let dest = format!(
        "/Hdd1/Content/0000000000000000/{}/{:08X}/{name}",
        h.title_id, h.content_type
    );
    crate::console::paths::validate(&dest)?;
    let title = format!("{kind} · {} · {name}", h.title_id);
    Ok(Spec {
        title: title.clone(),
        files: vec![SpecFile {
            name: title,
            source: Source::Package {
                loc,
                rel: rel.into(),
                bytes: stat.size,
            },
            targets: vec![dest],
        }],
    })
}

pub fn plan(spec: &Spec, base: &str) -> Plan {
    let mut warnings = vec![
        "Files that are already on the console with the same name are replaced.".to_string(),
        "RustyBox can't see the console's free space: make sure there is room.".to_string(),
    ];
    if spec
        .files
        .iter()
        .any(|f| matches!(f.source, Source::Package { .. }))
    {
        warnings=vec!["Checks free space before copying. Conflicting files stop the install. The package stays unchanged and is never launched.".into()];
    }
    let mut problems = Vec::new();
    let files: Vec<PlanFile> = spec
        .files
        .iter()
        .map(|f| {
            if f.targets.is_empty() {
                problems.push(format!("{} has no place to go on the console", f.name));
            }
            PlanFile {
                name: f.name.clone(),
                from: match &f.source {
                    Source::Url(u) if u.starts_with("mock://") => {
                        "a pretend download (mock mode)".into()
                    }
                    Source::Url(u) => u.replace(base, "the Arisen Studio database"),
                    Source::Package { rel, bytes, .. } => format!("{rel} ({bytes} bytes)"),
                    Source::Indexed { rel, .. } => format!("indexed download · {rel}"),
                    Source::Local { rel, .. } => format!("your library: {rel}"),
                },
                targets: f.targets.clone(),
            }
        })
        .collect();
    if spec
        .files
        .iter()
        .any(|f| matches!(f.source, Source::Url(_) | Source::Indexed { .. }))
    {
        warnings.push("Zip files are unpacked first, then each file is sent.".into());
    }
    Plan {
        title: spec.title.clone(),
        ok: problems.is_empty(),
        files,
        problems,
        warnings,
    }
}

fn is_dir_path(p: &str) -> bool {
    p.ends_with('/') || !p.rsplit('/').next().unwrap_or("").contains('.')
}

/// Match explicit file destinations by unique leaf name. Only directory-only
/// layouts use the catalog's original positional or fan-out behavior.
pub fn map_files(targets: &[String], files: &[String]) -> Result<Vec<(String, String)>, Error> {
    let mut out = Vec::new();
    let put = |t: &str, rel: &str, only_name: bool| -> String {
        if is_dir_path(t) {
            let name = if only_name {
                rel.rsplit('/').next().unwrap_or(rel)
            } else {
                rel
            };
            format!("{}/{name}", t.trim_end_matches('/'))
        } else {
            t.to_string()
        }
    };
    match targets.len() {
        0 => {}
        1 => {
            if !is_dir_path(&targets[0]) && files.len() > 1 {
                // The path names one file but the download has more (a readme, say): send the
                // one with that name, or the only one with that kind of extension.
                let want = targets[0].rsplit('/').next().unwrap_or("").to_lowercase();
                let base = |f: &str| f.rsplit('/').next().unwrap_or(f).to_lowercase();
                let ext = |f: &str| base(f).rsplit_once('.').map(|(_, e)| e.to_string());
                let by_name: Vec<&String> = files.iter().filter(|f| base(f) == want).collect();
                let by_ext: Vec<&String> = files
                    .iter()
                    .filter(|f| ext(f).is_some() && ext(f) == ext(&want))
                    .collect();
                let pick = match (by_name.len(), by_ext.len()) {
                    (1, _) => by_name[0],
                    (0, 1) => by_ext[0],
                    _ => {
                        return Err(Error::validation(format!(
                            "{} names a single file but the download has {} files and none is clearly the one",
                            targets[0],
                            files.len()
                        )));
                    }
                };
                out.push((pick.clone(), targets[0].clone()));
            } else {
                for f in files {
                    out.push((f.clone(), put(&targets[0], f, false)));
                }
            }
        }
        _ if targets.iter().any(|t| !is_dir_path(t)) => {
            // A dotless target can be a content package (e.g. NXE2GOD).
            // In mixed layouts require an exact file match for it as well.
            let mut by_name = std::collections::HashMap::new();
            for file in files {
                let name = file.rsplit('/').next().unwrap_or(file).to_lowercase();
                by_name
                    .entry(name)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(file));
            }
            for target in targets {
                let leaf = target.rsplit('/').next().unwrap_or(target);
                let Some(Some(file)) = by_name.get(&leaf.to_lowercase()) else {
                    return Err(Error::validation(format!(
                        "Expected one file named {leaf}. Review this package's install paths."
                    )));
                };
                out.push(((*file).clone(), target.clone()));
            }
        }
        n if n == files.len() => {
            for (t, f) in targets.iter().zip(files) {
                out.push((f.clone(), put(t, f, true)));
            }
        }
        _ => {
            for t in targets {
                for f in files {
                    out.push((f.clone(), put(t, f, is_dir_path(t))));
                }
            }
        }
    }
    let mut destinations = std::collections::HashSet::new();
    for (source, target) in &out {
        if !destinations.insert(target.to_lowercase()) {
            return Err(Error::validation("Duplicate console destination"));
        }
        if target.to_ascii_lowercase().ends_with(".xex")
            && !source.to_ascii_lowercase().ends_with(".xex")
        {
            return Err(Error::validation(
                "Expected an XEX executable at this destination",
            ));
        }
    }
    Ok(out)
}

/// Unpack a zip into `dest`, skipping entries that would land outside it. Returns the files
/// (relative paths) it made.
pub fn unzip(zip_path: &Path, dest: &Path) -> Result<Vec<String>, Error> {
    let f = fs::File::open(zip_path)?;
    let mut z =
        zip::ZipArchive::new(f).map_err(|e| Error::backend(format!("That zip is damaged: {e}")))?;
    if z.len() > 20_000 {
        return Err(Error::backend("That zip has too many files"));
    }
    let mut out = Vec::new();
    let mut total = 0u64;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| Error::backend(e.to_string()))?;
        let Some(rel) = e.enclosed_name() else {
            continue;
        };
        let target = dest.join(&rel);
        if e.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        total += e.size();
        if total > 8 * 1024 * 1024 * 1024 {
            return Err(Error::backend("That zip unpacks to too much data"));
        }
        if let Some(p) = target.parent() {
            fs::create_dir_all(p)?;
        }
        let mut w = fs::File::create(&target)?;
        std::io::copy(&mut e.by_ref().take(8 * 1024 * 1024 * 1024), &mut w)?;
        out.push(rel.to_string_lossy().replace('\\', "/"));
    }
    out.sort();
    Ok(out)
}

fn looks_like_zip(p: &Path) -> bool {
    let mut magic = [0u8; 4];
    fs::File::open(p)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && &magic == b"PK\x03\x04"
}

pub struct Report {
    pub files: usize,
    pub notes: Vec<String>,
}

/// Install everything in the spec. `staging` is a folder this job may fill and empty.
pub fn run(
    db: &Db,
    ftp: &mut Ftp,
    spec: &Spec,
    staging: &Path,
    ctl: &Ctl,
) -> Result<Report, Error> {
    if spec
        .files
        .iter()
        .flat_map(|f| &f.targets)
        .any(|s| trainer_path(s))
        && !ftp
            .stat("/Game/Aurora.xex")?
            .is_some_and(|e| !e.is_dir && e.size > 0)
    {
        return Err(Error::validation(
            "The Game alias is not serving Aurora. Start Aurora or set its physical folder in Console → Edit.",
        ));
    }
    fs::create_dir_all(staging)?;
    let mut sent = 0usize;
    let mut notes = Vec::new();
    let n = spec.files.len().max(1);
    let result = (|| -> Result<(), Error> {
        for (i, f) in spec.files.iter().enumerate() {
            ctl.check()?;
            let lo = i as f32 / n as f32;
            let scale = |frac: f32, what: &str| (ctl.progress)(lo + frac / n as f32, what);
            let sub = Ctl {
                cancelled: ctl.cancelled,
                progress: &scale,
            };
            let work = staging.join(format!("f{i}"));
            fs::create_dir_all(&work)?;
            // Get the files to send, as a folder here.
            let (root, rels): (PathBuf, Vec<String>) = match &f.source {
                Source::Package { loc, rel, bytes } => {
                    let current = package(loc.clone(), rel)?;
                    if current.files[0].targets != f.targets
                        || !matches!(&current.files[0].source,Source::Package{bytes:now,..} if now==bytes)
                    {
                        return Err(Error::conflict(
                            "Package changed while queued. Review it again.",
                        ));
                    }
                    let result = send_tree(ftp, loc, rel, &f.targets[0], false, &sub)?;
                    sent += result.files;
                    notes.push(format!(
                        "{} · {} sent, {} already present, {} checksum verified, {} size checked",
                        f.name,
                        result.files,
                        result.skipped,
                        result.checksum_verified,
                        result.size_checked
                    ));
                    continue;
                }
                Source::Url(_) | Source::Indexed { .. } => {
                    let dl = work.join("download");
                    let zip = match &f.source {
                        Source::Indexed {
                            root,
                            rel,
                            bytes,
                            mtime,
                            sha256,
                        } => {
                            let path = crate::fsops::contained(root, rel)?;
                            let m = fs::metadata(&path)?;
                            if !m.is_file()
                                || m.len() != *bytes
                                || crate::library::scan::mtime_secs(&m) != *mtime
                            {
                                return Err(Error::conflict(
                                    "Source changed since the last scan. Rescan downloads.",
                                ));
                            }
                            (sub.progress)(0.1, "Using indexed download");
                            notes.push(format!("Used indexed file · {rel}"));
                            if fs::copy(path, &dl)? != *bytes {
                                return Err(Error::conflict("Incomplete local copy"));
                            }
                            use sha2::{Digest, Sha256};
                            let mut hasher = Sha256::new();
                            let mut staged = fs::File::open(&dl)?;
                            let mut buf = [0u8; 65536];
                            loop {
                                let n = staged.read(&mut buf)?;
                                if n == 0 {
                                    break;
                                }
                                hasher.update(&buf[..n]);
                            }
                            let actual = hasher
                                .finalize()
                                .iter()
                                .map(|b| format!("{b:02x}"))
                                .collect::<String>();
                            if &actual != sha256 {
                                return Err(Error::conflict(
                                    "Source changed since validation. Rescan downloads.",
                                ));
                            }
                            rel.to_ascii_lowercase().ends_with(".zip")
                        }
                        Source::Url(url) => {
                            db.download(url, &dl, &sub)?;
                            url.split(['?', '#'])
                                .next()
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                .ends_with(".zip")
                        }
                        _ => unreachable!(),
                    };
                    if looks_like_zip(&dl) {
                        (sub.progress)(0.5, "Unpacking");
                        let out = work.join("unpacked");
                        let rels = unzip(&dl, &out)?;
                        (out, rels)
                    } else {
                        if zip {
                            return Err(Error::validation(
                                "Expected a ZIP archive. Check the downloaded file.",
                            ));
                        }
                        let name = if f.name.contains('.') {
                            safe_name(&f.name)
                        } else {
                            format!("{}.xex", safe_name(&f.name))
                        };
                        let out = work.join("single");
                        fs::create_dir_all(&out)?;
                        fs::rename(&dl, out.join(&name))?;
                        (out, vec![name])
                    }
                }
                Source::Local { loc, rel } => {
                    let tree = loc.tree(rel)?;
                    let is_file = tree.len() == 1 && tree[0].rel.is_empty();
                    // Copy it here first so a zip can be unpacked and one pass reads everything.
                    let out = work.join("local");
                    fs::create_dir_all(&out)?;
                    let name = rel.rsplit('/').next().unwrap_or("file").to_string();
                    let files: Vec<(String, String)> = if is_file {
                        vec![(rel.clone(), name.clone())]
                    } else {
                        tree.iter()
                            .filter(|e| !e.is_dir)
                            .map(|e| {
                                (
                                    format!("{}/{}", rel.trim_matches('/'), e.rel),
                                    e.rel.clone(),
                                )
                            })
                            .collect()
                    };
                    let mut rels = Vec::new();
                    for (src, dst) in files {
                        let size = loc.stat(&src)?.map(|s| s.size).unwrap_or(0);
                        let target = out.join(&dst);
                        if let Some(p) = target.parent() {
                            fs::create_dir_all(p)?;
                        }
                        let mut w = fs::File::create(&target)?;
                        let mut off = 0;
                        while off < size {
                            ctl.check()?;
                            let chunk = loc.read(&src, off, (4 * 1024 * 1024).min(size - off))?;
                            if chunk.is_empty() {
                                return Err(Error::backend(format!("{src} ended early")));
                            }
                            std::io::Write::write_all(&mut w, &chunk)?;
                            off += chunk.len() as u64;
                        }
                        rels.push(dst);
                    }
                    if rels.len() == 1 && looks_like_zip(&out.join(&rels[0])) {
                        let up = work.join("unpacked");
                        let r = unzip(&out.join(&rels[0]), &up)?;
                        (up, r)
                    } else {
                        (out, rels)
                    }
                }
            };
            if rels.is_empty() {
                return Err(Error::backend(format!("{} contained no files", f.name)));
            }
            let mappings = map_files(&f.targets, &rels)?;
            if f.targets.iter().any(|s| trainer_path(s)) {
                for (_, path) in &mappings {
                    crate::console::paths::validate(path)?;
                    if !trainer_path(path) {
                        return Err(Error::validation("Invalid Aurora trainer destination"));
                    }
                }
            }
            let loc = Loc::Local(root);
            for (j, (local, remote)) in mappings.iter().enumerate() {
                ctl.check()?;
                (sub.progress)(0.6 + 0.4 * j as f32 / mappings.len() as f32, local);
                send_tree(ftp, &loc, local, remote, true, &sub)?;
                sent += 1;
            }
            notes.push(format!("{}: {} file(s) sent", f.name, mappings.len()));
            let _ = fs::remove_dir_all(&work);
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(staging);
    result?;
    Ok(Report { files: sent, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c() -> Console {
        Console {
            host: "x".into(),
            ..Default::default()
        }
    }

    #[test]
    fn templates_are_filled_and_unsafe_ones_refused() {
        let r = |t: &str| resolve_template(t, "Legacy Menu", "gta5", Some("4d530805"), &c());
        assert_eq!(
            r("Hdd:\\Arisen Studio\\{CATEGORYID}\\{NAME}\\Menu.xex").unwrap(),
            "/Hdd1/Arisen Studio/gta5/Legacy Menu/Menu.xex"
        );
        assert_eq!(
            r("{AURORAPATH}\\User\\Trainers\\{TITLEID}\\T\\").unwrap(),
            "/Hdd1/Aurora/User/Trainers/4D530805/T/"
        );
        assert!(r("/{USBDEV}/PS3/x").is_err(), "unknown placeholder");
        assert!(r("Hdd:\\..\\x").is_err());
        assert!(r("C:\\Windows").is_err());
        assert!(r("Hdd:\\").is_err(), "never a whole drive");
        assert!(r("/etc/passwd").is_err());
    }

    #[test]
    fn game_alias_is_limited_to_the_configured_aurora_trainer_folder() {
        let c = Console {
            aurora_path: "Game".into(),
            ..c()
        };
        let r = |s: &str| resolve_template(s, "Trainer", "", Some("4156084C"), &c);
        assert_eq!(
            r(r"{AURORAPATH}\User\Trainers\4156084C\Trainer(RETROBYTE)\Trainer(RETROBYTE).xex")
                .unwrap(),
            "/Game/User/Trainers/4156084C/Trainer(RETROBYTE)/Trainer(RETROBYTE).xex"
        );
        for path in [
            "Game/Aurora.xex",
            "Game/User/Trainers/4156084C/../bad",
            "Game/User/Trainers/4156084C",
            "Game/User/Trainers/unknown/tool",
            "Game/User/Trainers/11111111/tool",
            "{AURORAPATH}/Plugins/plugin.xex",
        ] {
            assert!(r(path).is_err(), "{path}");
        }
    }
    #[test]
    fn explicit_files_match_by_name_without_guessing() {
        let targets = ["apps/Tool.xex".to_string(), "apps/User.ini".to_string()];
        let mut files = vec!["sub/user.ini".into(), "TOOL.XEX".into()];
        let expected = vec![
            ("TOOL.XEX".into(), targets[0].clone()),
            ("sub/user.ini".into(), targets[1].clone()),
        ];
        assert_eq!(map_files(&targets, &files).unwrap(), expected);
        files.insert(0, "README.txt".into());
        assert_eq!(map_files(&targets, &files).unwrap(), expected);
        files.push("other/Tool.xex".into());
        assert!(map_files(&targets, &files).is_err());
        assert!(map_files(&targets, &["one.xex".into(), "user.ini".into()]).is_err());
        assert!(map_files(&targets[..1], &["xenon.elf".into()]).is_err());
        assert!(
            map_files(
                &["A/File.ini".into(), "a/file.INI".into()],
                &["File.ini".into()]
            )
            .is_err()
        );
        assert!(map_files(&["a/".into(), "a/tool.xex".into()], &["tool.xex".into()]).is_err());
        let mixed = ["Content/NXE2GOD".into(), "apps/default.xex".into()];
        let mapped = map_files(
            &mixed,
            &[
                "xex/Default.xex".into(),
                "live/NXE2GOD".into(),
                "src.rar".into(),
            ],
        )
        .unwrap();
        assert_eq!(mapped[0], ("live/NXE2GOD".into(), "Content/NXE2GOD".into()));
    }

    #[test]
    fn files_are_mapped_onto_install_paths() {
        let f = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // One folder: everything goes under it, keeping subfolders.
        let m = map_files(&f(&["/Hdd1/Apps/Tool/"]), &f(&["a.xex", "data/b.bin"])).unwrap();
        assert_eq!(m[1].1, "/Hdd1/Apps/Tool/data/b.bin");
        // One file path and one file: exactly there.
        assert_eq!(
            map_files(&f(&["/Hdd1/Apps/Tool/x.xex"]), &f(&["a.xex"])).unwrap()[0].1,
            "/Hdd1/Apps/Tool/x.xex"
        );
        // One file path but many files: the one with that name wins; a readme is left behind.
        let m = map_files(
            &f(&["/Hdd1/Apps/Tool/x.xex"]),
            &f(&["readme.txt", "sub/X.XEX"]),
        )
        .unwrap();
        assert_eq!(
            m,
            vec![("sub/X.XEX".to_string(), "/Hdd1/Apps/Tool/x.xex".to_string())]
        );
        // ...and when nothing is clearly the one, it says so rather than guessing.
        assert!(map_files(&f(&["/Hdd1/Apps/Tool/x.xex"]), &f(&["a.xex", "b.xex"])).is_err());
        // As many paths as files: one each.
        let m = map_files(&f(&["/Hdd1/A/", "/Hdd1/B/"]), &f(&["one.xex", "two.xex"])).unwrap();
        assert_eq!(
            (m[0].1.as_str(), m[1].1.as_str()),
            ("/Hdd1/A/one.xex", "/Hdd1/B/two.xex")
        );
        // Otherwise every file to every path.
        assert_eq!(
            map_files(&f(&["/Hdd1/A/", "/Hdd1/B/"]), &f(&["x", "y", "z"]))
                .unwrap()
                .len(),
            6
        );
    }

    #[test]
    fn unzip_never_writes_outside_its_folder() {
        use std::io::Write;
        let d = std::env::temp_dir().join(format!("rustybox_unzip_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let zp = d.join("t.zip");
        {
            let mut z = zip::ZipWriter::new(fs::File::create(&zp).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("ok/a.txt", o).unwrap();
            z.write_all(b"1").unwrap();
            z.start_file("../evil.txt", o).unwrap();
            z.write_all(b"2").unwrap();
            z.finish().unwrap();
        }
        let out = d.join("out");
        let files = unzip(&zp, &out).unwrap();
        assert_eq!(files, vec!["ok/a.txt"]);
        assert!(!d.join("evil.txt").exists());
        let _ = fs::remove_dir_all(&d);
    }
}
