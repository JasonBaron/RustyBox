//! Match catalog downloads to the existing, read-only library index.
//! Neither a title ID alone nor a ubiquitous filename like Trainer.zip is a match.
use super::validation::{Check, Report};
use super::*;
use crate::convert::plan::safe_name;
use crate::jobs::{Job, now};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub(super) fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Clone, Serialize)]
pub(super) struct Copy {
    pub key: String,
    #[serde(skip)]
    root: String,
    #[serde(flatten)]
    pub check: Check,
    pub library: String,
    pub relpath: String,
    pub size: i64,
    pub removable: bool,
    #[serde(skip)]
    library_id: i64,
    #[serde(skip)]
    item_id: i64,
    #[serde(skip)]
    mtime: i64,
}

#[derive(Default)]
pub(super) struct Downloads(HashMap<String, Vec<Copy>>, Report);

// Legacy patch mirrors replace punctuation with underscores. Only consider a
// candidate under the same title ID and still require identical patch bytes.
fn patch_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "(). _-".contains(c) {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

pub(super) const KINDS: &[&str] = &["trainers", "mods", "homebrew", "saves", "patches"];
impl Downloads {
    pub async fn read(st: &AppState, kind: &str) -> Result<Self, Error> {
        if !KINDS.contains(&kind) {
            return Ok(Self::default());
        }
        let kind = kind.to_owned();
        let dir = st.cfg.config_dir.clone();
        let report = tokio::task::spawn_blocking(move || Report::read(&dir))
            .await
            .map_err(|_| Error::backend("Reading local checks failed"))?;
        let mut index = st.db.run(move |c| Self::from_index(c, &kind)).await?;
        index.1 = report;
        Ok(index)
    }

    fn from_index(c: &rusqlite::Connection, kind: &str) -> Result<Self, Error> {
        let mut stmt=c.prepare("SELECT i.library_id, i.id, l.name, i.relpath, i.size, i.mtime, p.id, p.path, p.writable, l.kind
                FROM items i JOIN libraries l ON l.id=i.library_id JOIN library_paths p ON p.id=i.path_id
                WHERE l.kind IN (?1,'custom') AND p.remote_url IS NULL AND i.available=1
                AND i.kind='file' AND (i.relpath LIKE '%.zip' OR i.relpath LIKE '%.xex' OR (?1='patches' AND i.relpath LIKE '%.patch.toml'))
                ORDER BY i.relpath COLLATE NOCASE, i.id")?;
        let mut rows = stmt.query([kind])?;
        let mut map = Self::default();
        while let Some(row) = rows.next()? {
            let relpath: String = row.get(3)?;
            let library_id: i64 = row.get(0)?;
            let item_id: i64 = row.get(1)?;
            let size: i64 = row.get(4)?;
            let mtime: i64 = row.get(5)?;
            let path_id: i64 = row.get(6)?;
            let root: String = row.get(7)?;
            let key = digest(&serde_json::to_vec(&(
                library_id, item_id, path_id, &root, &relpath, size, mtime,
            ))?);
            let filename = relpath
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            map.0.entry(filename).or_default().push(Copy {
                key,
                root,
                check: Check::default(),
                library: row.get(2)?,
                removable: row.get::<_, bool>(8)? && row.get::<_, String>(9)? == kind,
                library_id,
                item_id,
                relpath,
                size,
                mtime,
            });
        }
        Ok(map)
    }

    pub fn matches(&self, item: &content::Item) -> Vec<Vec<Copy>> {
        item.files
            .iter()
            .map(|f| {
                let mut found = vec![];
                let leaf = f
                    .url
                    .split(['?', '#'])
                    .next()
                    .unwrap_or("")
                    .rsplit('/')
                    .next()
                    .unwrap_or("");
                let archive = safe_name(leaf.strip_prefix("local-patch:").unwrap_or(leaf))
                    .to_ascii_lowercase();
                let mut names = vec![archive.clone()];
                if item.kind == "patches" {
                    let mirrored = patch_name(&f.name);
                    if mirrored != archive {
                        names.push(mirrored);
                    }
                }
                // A loose trainer can satisfy one exact file target, never a folder
                // or a package with multiple destinations.
                if item.kind == "trainers" && f.install_paths.len() == 1 {
                    let name = f.install_paths[0]
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if name.ends_with(".xex") && name != archive {
                        names.push(name);
                    }
                }
                for name in names {
                    for candidate in self.0.get(&name).into_iter().flatten() {
                        if matches_path(&candidate.relpath, item, f) {
                            let mut copy = candidate.clone();
                            // Changes to catalog destinations require a new validation too.
                            copy.key = digest(
                                &serde_json::to_vec(&(
                                    "mapping-v2",
                                    &copy.key,
                                    &f.url,
                                    &f.install_paths,
                                ))
                                .expect("string tuple"),
                            );
                            if let Some(check) = self.1.files.get(&copy.key) {
                                copy.check = check.clone();
                                if let Some(hash) = &check.sha256 {
                                    copy.key.push_str(hash)
                                }
                            }
                            found.push(copy)
                        }
                    }
                }
                found.sort_by_key(|c| {
                    (
                        c.check.sha256.is_none(),
                        !c.relpath.to_ascii_lowercase().ends_with(".zip"),
                        std::cmp::Reverse(c.relpath.matches('/').count()),
                    )
                });
                found
            })
            .collect()
    }
}

pub(super) fn versioned_mirror(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    let _ = parts.next();
    parts
        .next()
        .is_some_and(|p| p.len() == 12 && p.bytes().all(|b| b.is_ascii_hexdigit()))
        && parts.count() >= 3
}

fn matches_path(path: &str, item: &content::Item, file: &content::FileSpec) -> bool {
    let dirs: Vec<_> = path.split('/').collect();
    if dirs.len() < 2 {
        return false;
    }
    let parents = &dirs[..dirs.len() - 1];
    let title = item.title_id.as_deref().filter(|s| is_title_id(s));
    // Reject conflicting IDs even in nested dumps of several trainer trees.
    let mut scoped = false;
    for d in parents {
        if is_title_id(d) {
            if !title.is_some_and(|t| d.eq_ignore_ascii_case(t)) {
                return false;
            }
            scoped = true;
        }
        if matches!(item.kind.as_str(), "mods" | "homebrew" | "saves")
            && !item.category.is_empty()
            && d.eq_ignore_ascii_case(&item.category)
        {
            scoped = true;
        }
    }
    if !scoped {
        return false;
    }
    let parent = parents.last().unwrap();
    // Mirror layout: group/name/version/first 12 hex digits of SHA256(URL)/file.
    let package = if versioned_mirror(path) {
        if item.kind != "patches"
            && !parent.eq_ignore_ascii_case(&digest(file.url.as_bytes())[..12])
        {
            return false;
        }
        let version = parents[parents.len() - 2];
        let published = if file.version.is_empty() {
            &item.version
        } else {
            &file.version
        };
        if !published.is_empty() && !version.eq_ignore_ascii_case(&safe_name(published)) {
            return false;
        }
        Some(parents[parents.len() - 3])
    } else if is_title_id(parent) || parent.eq_ignore_ascii_case(&item.category) {
        None
    } else {
        Some(*parent)
    };
    package.is_none_or(|s| {
        (item.kind == "patches" && s.eq_ignore_ascii_case(&patch_name(&item.name)))
            || s.eq_ignore_ascii_case(&safe_name(&item.name))
            || s.eq_ignore_ascii_case(&safe_name(&file.name))
    })
}

pub(super) async fn select(
    st: &AppState,
    item: &content::Item,
    spec: &mut install::Spec,
    keys: &[Option<String>],
) -> ApiResult<()> {
    if keys.len() != spec.files.len() {
        return Err(ApiError::bad("Review the changed catalog files again"));
    }
    let index = Downloads::read(st, &item.kind).await?;
    for ((file, choices), key) in spec.files.iter_mut().zip(index.matches(item)).zip(keys) {
        let Some(key) = key else { continue };
        let copy = choices.into_iter().find(|x| &x.key == key).ok_or_else(|| {
            ApiError::bad("Download changed or is unavailable. Rescan downloads and review again.")
        })?;
        let sha256 = copy
            .check
            .sha256
            .ok_or_else(|| ApiError::bad("This copy has not passed local validation"))?;
        let (lib, id) = (copy.library_id, copy.item_id);
        let (row, lp) = st.db.run(move |c| library::get_item(c, lib, id)).await?;
        if lp.is_remote()
            || !row.available
            || row.relpath != copy.relpath
            || row.size != copy.size
            || row.mtime != copy.mtime
        {
            return Err(ApiError::bad("Download changed. Review the source again."));
        }
        file.source = install::Source::Indexed {
            root: lp.path.into(),
            rel: row.relpath,
            bytes: row.size as u64,
            mtime: row.mtime,
            sha256,
        };
    }
    Ok(())
}

#[derive(Deserialize)]
pub(super) struct Delete {
    id: String,
    key: String,
    reviewed: Option<String>,
}

// Never broaden game/folder deletion to arbitrary library files. Only a current
// catalog match in a writable typed library may be removed, one file at a time.
fn review(copy: &Copy) -> Result<(std::path::PathBuf, String), Error> {
    use std::os::unix::fs::MetadataExt;
    let root = std::path::Path::new(&copy.root);
    let path = crate::fsops::contained(root, &copy.relpath)?;
    let m = std::fs::symlink_metadata(&path)?;
    if !copy.removable
        || root.is_symlink()
        || path != std::fs::canonicalize(root)?.join(&copy.relpath)
        || !m.is_file()
        || m.len() != copy.size as u64
        || library::scan::mtime_secs(&m) != copy.mtime
    {
        return Err(Error::conflict(
            "File changed, linked or read-only. Check local files again.",
        ));
    }
    let token = digest(&serde_json::to_vec(&(
        &copy.key,
        m.dev(),
        m.ino(),
        m.ctime(),
        m.ctime_nsec(),
    ))?);
    Ok((path, token))
}

pub(super) async fn delete(State(st): S, Json(req): Json<Delete>) -> ApiResult<Json<Value>> {
    let item = st
        .content
        .get(&req.id)
        .ok_or_else(|| ApiError::bad("Package changed. Reload Content."))?;
    let index = Downloads::read(&st, &item.kind).await?;
    let copy = index
        .matches(&item)
        .into_iter()
        .flatten()
        .find(|f| f.key == req.key && f.removable)
        .ok_or_else(|| ApiError::bad("This file is unavailable or read-only"))?;
    let (lib, id) = (copy.library_id, copy.item_id);
    let (row, lp) = st.db.run(move |c| library::get_item(c, lib, id)).await?;
    if lp.is_remote()
        || !lp.writable
        || !row.available
        || row.kind != "file"
        || lp.path != copy.root
        || row.relpath != copy.relpath
    {
        return Err(ApiError::bad("Library changed. Review the file again."));
    }
    let (path, token) = review(&copy)?;
    let Some(reviewed) = req.reviewed else {
        return Ok(Json(json!({"path":path,"size":copy.size,"reviewed":token})));
    };
    if reviewed != token {
        return Err(ApiError::bad("File changed. Review it again."));
    }
    let job = st
        .jobs
        .create(
            "remove",
            "Delete local download",
            vec![
                format!("scan:{lib}"),
                RESOURCE.into(),
                format!("dest:{}", lp.id),
                Loc::of(&lp).source_resource(&copy.relpath),
            ],
        )
        .map_err(|j| ApiError::busy(&j))?;
    let jid = job.id;
    let db = st.db.clone();
    st.jobs.spawn(job, move |job| async move {
        if job.is_cancelled() {
            return Ok(());
        }
        db.run(move |c| {
            let (row, lp) = library::get_item(c, lib, id)?;
            if !lp.writable
                || lp.is_remote()
                || lp.path != copy.root
                || row.relpath != copy.relpath
                || review(&copy)? != (path.clone(), token)
            {
                return Err(Error::conflict("File or library changed since review"));
            }
            std::fs::remove_file(&path)?;
            c.execute(
                "DELETE FROM items WHERE id=?1 AND library_id=?2",
                rusqlite::params![id, lib],
            )?;
            Ok(())
        })
        .await?;
        job.step("Deleted one local download");
        Ok(())
    });
    Ok(Json(json!({"job":jid})))
}

const RESOURCE: &str = "content-checks";

pub(super) async fn validate(st: &AppState, job: Arc<Job>, scope: String) -> Result<(), Error> {
    let mut candidates = HashMap::new();
    let catalog = st.content.fetched();
    let items = st.content.items();
    for &kind in KINDS {
        let index = st.db.run(move |c| Downloads::from_index(c, kind)).await?;
        for item in items.iter().filter(|i| i.kind == kind) {
            for (file, choices) in item.files.iter().zip(index.matches(item)) {
                for copy in choices {
                    let patch = file
                        .url
                        .strip_prefix("local-patch:")
                        .map(|name| st.content.dir().join("patches").join(name));
                    candidates.insert(copy.key.clone(), (copy, file.install_paths.clone(), patch));
                }
            }
        }
    }
    let dir = st.cfg.config_dir.clone();
    tokio::task::spawn_blocking(move || {
        let mut report = Report {
            catalog,
            scope,
            ..Default::default()
        };
        let total = candidates.len();
        let mut paths = HashSet::new();
        let mut affected = HashSet::new();
        let mut bad = 0;
        // Limit concurrent reads and memory even on large hosts.
        use rayon::prelude::*;
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(3)
            .build()
            .map_err(|e| Error::backend(e.to_string()))?;
        let candidates: Vec<_> = candidates.into_iter().collect();
        for (i, group) in candidates.chunks(48).enumerate() {
            if job.is_cancelled() {
                return Ok(());
            }
            job.step(format!("Checking local packages · {} of {total}", i * 48));
            let checked: Vec<_> = pool.install(|| {
                group
                    .par_iter()
                    .filter_map(|(key, (copy, paths, patch))| {
                        if job.is_cancelled() {
                            return None;
                        }
                        let check = validation::inspect(
                            copy.root.as_ref(),
                            &copy.relpath,
                            copy.size,
                            copy.mtime,
                            paths,
                            patch.as_deref(),
                        );
                        Some((key.clone(), copy, check))
                    })
                    .collect()
            });
            for (key, copy, check) in checked {
                let path = (copy.root.as_str(), copy.relpath.as_str());
                paths.insert(path);
                if let Some(problem) = &check.problem {
                    bad += 1;
                    if affected.insert(path) && affected.len() <= 20 {
                        job.log(format!("{} · {problem}", copy.relpath));
                    }
                }
                report.files.insert(key, check);
            }
        }
        if job.is_cancelled() {
            return Ok(());
        }
        let health = validation::Health {
            paths: paths.len(),
            warnings: bad,
            affected: affected.len(),
        };
        let summary = format!(
            "{} local files · {} need review · {bad} warnings across {total} catalog checks",
            health.paths, health.affected
        );
        report.health = Some(health);
        report.save(&dir)?;
        job.step(summary);
        Ok::<_, Error>(())
    })
    .await
    .map_err(|_| Error::backend("Local validation interrupted"))?
}

pub(super) async fn scan(State(st): S) -> ApiResult<Json<Value>> {
    start(st, false).await
}

pub(super) async fn automatic(State(st): S) -> ApiResult<Json<Value>> {
    start(st, true).await
}

pub(in crate::web) fn background(st: Arc<AppState>) {
    tokio::spawn(async move {
        loop {
            if let Err(e) = start(st.clone(), true).await {
                eprintln!("Content scan deferred: {}", e.message());
            }
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
    });
}

async fn start(st: Arc<AppState>, auto: bool) -> ApiResult<Json<Value>> {
    let mut libs = st.db.run(|c| library::list_libraries(c)).await?;
    libs.retain(|l| {
        KINDS.contains(&l.kind.as_str()) && (!auto || l.paths.iter().all(|p| !p.is_remote()))
    });
    if libs.is_empty() {
        if auto {
            return Ok(Json(json!({})));
        }
        return Err(ApiError::bad("Add a local content library first."));
    }
    let roots: Vec<_> = libs
        .iter()
        .flat_map(|l| l.paths.iter().map(|p| (l.id, &l.kind, p.id, &p.path)))
        .collect();
    let scope = digest(&serde_json::to_vec(&roots).map_err(Error::from)?);
    if auto {
        if let Some(j) = st
            .jobs
            .all()
            .iter()
            .find(|j| j.resources.iter().any(|r| r == RESOURCE) && !j.status().is_terminal())
        {
            return Ok(Json(json!({"job":j.id})));
        }
        let dir = st.cfg.config_dir.clone();
        let report = tokio::task::spawn_blocking(move || Report::read(&dir))
            .await
            .map_err(|_| ApiError::bad("Could not read validation history"))?;
        if report.health.is_some()
            && report.scope == scope
            && report.checked != 0
            && now().saturating_sub(report.checked) < 3600
            && report.catalog == st.content.fetched()
        {
            return Ok(Json(json!({"checked":report.checked})));
        }
    }
    let mut resources: Vec<_> = libs.iter().map(|l| format!("scan:{}", l.id)).collect();
    resources.push(RESOURCE.into());
    let job = st
        .jobs
        .create("scan", "Check local content downloads", resources)
        .map_err(|j| ApiError::busy(&j))?;
    let id = job.id;
    let state = st.clone();
    st.jobs.spawn(job, move |job| async move {
        for lib in libs {
            if job.is_cancelled() {
                return Ok(());
            }
            library::scan::scan_library(state.db.clone(), job.clone(), lib).await?;
        }
        validate(&state, job, scope).await
    });
    Ok(Json(json!({"job":id})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patch_mirror_names_preserve_release_and_disc() {
        assert_eq!(
            patch_name("45410850 - Mirror's Edge.patch.toml"),
            "45410850 - mirror_s edge.patch.toml"
        );
        assert_ne!(
            patch_name("Red Dead Redemption (GOTY, Disc 1)"),
            patch_name("Red Dead Redemption (GOTY, Disc 2)")
        );
    }
}
