//! Read-only inventory. A download is never evidence of an Xbox install.
use super::*;
use crate::web::homebrew;
use crate::{
    console::{
        Console,
        ftp::{Ftp, file_name, parent},
    },
    fsops,
    jobs::{Job, now},
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};

const HASH_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Default, Deserialize, Serialize)]
struct Snapshot {
    scanned: u64,
    roots: Vec<String>,
    files: BTreeMap<String, File>,
}

#[derive(Deserialize, Serialize)]
struct File {
    path: String,
    size: u64,
    version: String,
    // Only carry an install's version forward when its bytes still match.
    digest: String,
}

fn storage(root: &Path, c: &Console) -> PathBuf {
    root.join(format!("content-xbox-{}.json", homebrew::identity(c)))
}

fn load(path: &Path) -> Result<Snapshot, Error> {
    match fs::read(path) {
        Ok(b) => Ok(serde_json::from_slice(&b)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Snapshot::default()),
        Err(e) => Err(e.into()),
    }
}

fn digest(ftp: &mut Ftp, path: &str, size: u64) -> Result<String, Error> {
    if size == 0 || size > HASH_LIMIT {
        return Ok(String::new());
    }
    let bytes = ftp.read(path, 0, size + 1)?;
    if bytes.len() as u64 != size {
        return Err(Error::conflict("Xbox file changed during scan"));
    }
    Ok(downloads::digest(&bytes))
}

fn collect(ftp: &mut Ftp, c: &Console, job: &Job, old: &Snapshot) -> Result<Snapshot, Error> {
    let aurora = homebrew::aurora(c)?;
    if aurora.eq_ignore_ascii_case("/Game")
        && !ftp
            .stat("/Game/Aurora.xex")?
            .is_some_and(|e| !e.is_dir && e.size > 0)
    {
        return Err(Error::validation(
            "Start Aurora or set its physical folder in Console → Edit. Previous scan kept.",
        ));
    }
    let mut snap = Snapshot {
        roots: vec![
            format!("{aurora}/User/Trainers"),
            format!("{aurora}/Trainers"),
            "/Hdd1/Trainers".into(),
            "/Hdd1/Mods".into(),
            "/Hdd1/Arisen Studio".into(),
        ],
        ..Default::default()
    };
    let mut visited = HashSet::new();
    let mut queue: Vec<_> = snap.roots.iter().map(|p| (p.clone(), 0)).collect();
    let mut budget = 128 * 1024 * 1024u64;
    while let Some((dir, depth)) = queue.pop() {
        if job.is_cancelled() {
            return Err(Error::backend("Cancelled"));
        }
        if !visited.insert(dir.to_ascii_lowercase()) {
            continue;
        }
        if depth > 10 || visited.len() > 5000 {
            return Err(Error::validation(
                "Xbox content scan exceeded folder limits. Previous scan kept.",
            ));
        }
        if depth == 0 || visited.len() % 50 == 0 {
            job.step(format!("Checking {dir} · {} files", snap.files.len()))
        }
        let entries = match ftp.list(&dir) {
            Ok(v) => v,
            Err(Error::NotFound(_)) if depth == 0 => continue,
            Err(e) => return Err(e),
        };
        for e in entries {
            if e.name.is_empty()
                || e.name.contains(['/', '\\'])
                || matches!(e.name.as_str(), "." | "..")
                || e.name.chars().any(char::is_control)
            {
                return Err(Error::validation(
                    "Unexpected Xbox directory entry. Previous scan kept.",
                ));
            }
            let path = format!("{dir}/{}", e.name);
            if e.is_dir {
                if queue.len() + visited.len() >= 5000 {
                    return Err(Error::validation(
                        "Too many Xbox content folders. Previous scan kept.",
                    ));
                }
                queue.push((path, depth + 1));
                continue;
            }
            if snap.files.len() >= 20000 {
                return Err(Error::validation(
                    "Too many Xbox content files. Previous scan kept.",
                ));
            }
            let key = path.to_ascii_lowercase();
            let mut file = File {
                path,
                size: e.size,
                version: String::new(),
                digest: String::new(),
            };
            if let Some(prev) = old.files.get(&key)
                && !prev.digest.is_empty()
                && prev.size == e.size
                && e.size <= budget
            {
                budget -= e.size;
                let hash = digest(ftp, &file.path, e.size)?;
                if hash == prev.digest {
                    file.version = prev.version.clone();
                    file.digest = hash
                }
            }
            if snap.files.insert(key, file).is_some() {
                return Err(Error::conflict(
                    "Duplicate Xbox content path. Previous scan kept.",
                ));
            }
        }
    }
    // Manual installations may supply a small, plain-text version marker.
    let mut markers = 0;
    for (key, file) in &mut snap.files {
        if (key.ends_with(".version") || key.ends_with("/version.txt"))
            && (1..=64).contains(&file.size)
        {
            if job.is_cancelled() {
                return Err(Error::backend("Cancelled"));
            }
            if markers >= 512 {
                break;
            }
            markers += 1;
            let data = ftp.read(&file.path, 0, file.size + 1)?;
            if let Ok(s) = std::str::from_utf8(&data) {
                let v = s.trim().trim_start_matches(['v', 'V']);
                if v.split('.').all(|part| {
                    !part.is_empty()
                        && part.bytes().all(|b| b.is_ascii_digit())
                        && part.parse::<u32>().is_ok()
                }) {
                    file.version = v.into()
                }
            }
        }
    }
    snap.scanned = now();
    Ok(snap)
}

#[derive(Deserialize)]
pub(super) struct Scan {
    console_id: u32,
    #[serde(default)]
    automatic: bool,
}

pub(super) async fn scan(State(st): S, Json(req): Json<Scan>) -> ApiResult<Json<Value>> {
    let c = st.consoles.get(req.console_id)?;
    let path = storage(&st.cfg.config_dir, &c);
    let tag = format!("trainer-scan:{}", homebrew::identity(&c));
    let resources = vec![format!("console:{}", c.id), tag.clone()];
    let title = format!("Index trainers and mods on {}", c.name);
    let job = if req.automatic {
        if let Some(j) = st
            .jobs
            .all()
            .iter()
            .find(|j| j.resources.contains(&tag) && !j.status().is_terminal())
        {
            return Ok(Json(json!({"job":j.id})));
        }
        let snapshot = load(&path)?;
        if snapshot.scanned > 0 && now().saturating_sub(snapshot.scanned) < 900 {
            return Ok(Json(json!({"scanned":snapshot.scanned})));
        }
        st.jobs
            .create("content", &title, resources)
            .map_err(|j| ApiError::busy(&j))?
    } else {
        st.jobs.create_queued("content", &title, resources)
    };
    let id = job.id;
    st.jobs.spawn(job, move |job| async move {
        let j = job.clone();
        let n = tokio::task::spawn_blocking(move || {
            let old = load(&path)?;
            let mut ftp = c.connect()?;
            let result = collect(&mut ftp, &c, &j, &old);
            ftp.quit();
            let fresh = result?;
            if j.is_cancelled() {
                return Err(Error::backend("Cancelled"));
            }
            fsops::write_private(&path, &serde_json::to_vec(&fresh)?)?;
            Ok::<_, Error>(fresh.files.len())
        })
        .await
        .map_err(|_| Error::backend("Xbox scan interrupted"))??;
        job.step(format!(
            "Indexed {n} Xbox files. Open Content to compare trainers and mods."
        ));
        Ok(())
    });
    Ok(Json(json!({"job":id})))
}

fn version(item: &content::Item) -> &str {
    if item.files.len() == 1 && !item.files[0].version.is_empty() {
        &item.files[0].version
    } else {
        &item.version
    }
}

// Merge only the targets just sent. Never turn a single install into a full scan.
pub(super) fn record(
    root: &Path,
    c: &Console,
    ftp: &mut Ftp,
    item: &content::Item,
    spec: &install::Spec,
) -> Result<(), Error> {
    if !matches!(item.kind.as_str(), "trainers" | "mods") {
        return Ok(());
    }
    let path = storage(root, c);
    let mut snapshot = load(&path)?;
    for f in &spec.files {
        let known = match &f.source {
            install::Source::Url(_) => true,
            install::Source::Indexed { rel, .. } => downloads::versioned_mirror(rel),
            _ => false,
        };
        for target in &f.targets {
            if target.ends_with('/') || !file_name(target).contains('.') {
                continue;
            }
            let Some(entry) = ftp.stat(target)?.filter(|e| !e.is_dir && e.size > 0) else {
                return Err(Error::conflict("Could not confirm Xbox file after install"));
            };
            let mut file = File {
                path: target.clone(),
                size: entry.size,
                version: String::new(),
                digest: String::new(),
            };
            if known && !version(item).is_empty() {
                file.digest = digest(ftp, target, entry.size)?;
                if !file.digest.is_empty() {
                    file.version = version(item).into()
                }
            }
            snapshot.files.insert(target.to_ascii_lowercase(), file);
        }
    }
    fsops::write_private(&path, &serde_json::to_vec(&snapshot)?)
}

#[derive(Default, Serialize)]
pub(super) struct Status {
    pub installed: bool,
    pub update: bool,
    pub review: bool,
    pub known: bool,
    pub paths: Vec<String>,
    version: String,
    offered: String,
    reason: &'static str,
}

#[derive(Default)]
pub(super) struct Index {
    pub rows: HashMap<String, Status>,
    pub summary: Value,
}

fn scoped(path: &str, item: &content::Item) -> bool {
    let dirs = parent(path);
    let tid = item.title_id.as_deref().unwrap_or("");
    let mut matched = false;
    for d in dirs.split('/') {
        if is_title_id(d) {
            if !d.eq_ignore_ascii_case(tid) {
                return false;
            }
            matched = true;
        }
        if item.kind == "mods"
            && !item.category.is_empty()
            && d.eq_ignore_ascii_case(&item.category)
        {
            matched = true
        }
    }
    if item.kind == "trainers" {
        matched && dirs.contains("/trainers/")
    } else {
        // Homebrew imports also use /Hdd1/Mods/<package>/<file>.
        let package = crate::convert::plan::safe_name(&item.name);
        let named = dirs
            .strip_prefix("/hdd1/mods/")
            .is_some_and(|folder| folder.eq_ignore_ascii_case(&package) && !package.is_empty());
        (matched || named) && !dirs.contains("/trainers/")
    }
}

impl Index {
    pub fn read(root: &Path, c: &Console, items: &[content::Item]) -> Result<Self, Error> {
        let snapshot = load(&storage(root, c))?;
        Ok(Self::compare(&snapshot, c, items))
    }

    fn compare(snapshot: &Snapshot, c: &Console, items: &[content::Item]) -> Self {
        let mut leaves: HashMap<&str, Vec<&str>> = HashMap::new();
        for path in snapshot.files.keys() {
            leaves.entry(file_name(path)).or_default().push(path);
        }
        let mut candidates = Vec::new();
        let mut exact = HashSet::new();
        let mut uses: HashMap<&str, usize> = HashMap::new();
        for item in items
            .iter()
            .filter(|i| matches!(i.kind.as_str(), "trainers" | "mods"))
        {
            let mut targets = vec![];
            if let Ok(spec) = install::spec_for(item, c) {
                for target in spec.files.into_iter().flat_map(|f| f.targets) {
                    let key = target.to_ascii_lowercase();
                    if key.ends_with('/') || !file_name(&key).contains('.') {
                        targets.clear();
                        break;
                    }
                    if snapshot.scanned != 0
                        && !snapshot
                            .roots
                            .iter()
                            .any(|r| key.starts_with(&format!("{}/", r.to_ascii_lowercase())))
                    {
                        targets.clear();
                        break;
                    }
                    let mut paths = vec![];
                    for &path in leaves.get(file_name(&key)).into_iter().flatten() {
                        if path == key {
                            exact.insert(path);
                        }
                        if path == key || scoped(path, item) {
                            paths.push(path)
                        }
                    }
                    targets.push((key, paths));
                }
            }
            candidates.push((item, targets));
        }
        // A canonical target belongs to its package, even when another trainer
        // for the same game also calls its executable Trainer.xex.
        for (_, targets) in &mut candidates {
            for (key, paths) in targets {
                paths.retain(|p| *p == key.as_str() || !exact.contains(p));
                for &p in paths.iter() {
                    *uses.entry(p).or_default() += 1
                }
            }
        }
        let mut rows = HashMap::new();
        for (item, targets) in candidates {
            let mut s = Status {
                known: snapshot.scanned != 0,
                offered: version(item).into(),
                ..Default::default()
            };
            let targets: Vec<_> = targets.into_iter().map(|(_, p)| p).collect();
            let hits: Vec<_> = targets.iter().flatten().copied().collect();
            s.paths = hits
                .iter()
                .map(|p| snapshot.files[*p].path.clone())
                .collect();
            if targets.is_empty() {
                s.reason = "No unique catalog file target";
                s.review = true
            } else if hits.is_empty() {
                rows.insert(item.id.clone(), s);
                continue;
            } else if targets.iter().any(|v| v.len() > 1) || hits.iter().any(|p| uses[p] > 1) {
                s.reason = "Multiple possible matches";
                s.review = true;
            } else if hits.iter().any(|p| parent(p) != parent(hits[0])) && targets.len() > 1 {
                s.reason = "Files split between folders";
                s.review = true;
            } else if targets.iter().any(Vec::is_empty)
                || hits.iter().any(|p| snapshot.files[*p].size == 0)
            {
                s.reason = "Incomplete installation";
                s.review = true;
            } else {
                s.installed = true;
                s.known = true;
                let mut versions = HashSet::new();
                for p in &hits {
                    let mut v = snapshot.files[*p].version.as_str();
                    if v.is_empty() {
                        let folder = parent(p);
                        let specific = file_name(&folder)
                            .eq_ignore_ascii_case(&crate::convert::plan::safe_name(&item.name));
                        if let Some(marker) =
                            snapshot.files.get(&format!("{p}.version")).or_else(|| {
                                specific
                                    .then(|| snapshot.files.get(&format!("{folder}/version.txt")))
                                    .flatten()
                            })
                        {
                            v = &marker.version;
                        }
                    }
                    versions.insert(v);
                }
                if versions.len() == 1 {
                    s.version = versions.into_iter().next().unwrap().into()
                }
                s.update = homebrew::newer(&s.offered, &s.version);
            }
            rows.insert(item.id.clone(), s);
        }
        let unmatched: Vec<_> = snapshot
            .files
            .iter()
            .filter(|(k, _)| {
                !uses.contains_key(k.as_str())
                    && !k.ends_with(".version")
                    && !k.ends_with("/version.txt")
            })
            .map(|(_, v)| &v.path)
            .collect();
        let summary = json!({
            "scanned": snapshot.scanned,
            "roots": snapshot.roots,
            "files": snapshot.files.len(),
            "unmatched": unmatched.len(),
            "examples": unmatched.iter().take(100).collect::<Vec<_>>()
        });
        Self { rows, summary }
    }
}
