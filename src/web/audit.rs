//! Read-only ISO retention report. Only scratch and the versioned proof cache are writable.
use super::{ApiError, ApiResult, AppState, S};
use crate::{
    archive,
    console::pipeline::{self, Scratch},
    convert::Ctl,
    error::Error,
    jobs::{self, Job},
    library::{self, Item, LibPath},
    transfer::Loc,
    xbox::xiso::audit::{Proof, inspect},
};
use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

struct Source {
    item: Item,
    lp: LibPath,
}
struct Inventory {
    sources: Vec<Source>,
    protected: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    cache: PathBuf,
    temp: PathBuf,
}

async fn inventory(st: &AppState) -> Result<Inventory, Error> {
    let cache = st.cfg.config_dir.join("iso-audit-v1");
    let temp = pipeline::temp_root(&st.cfg.config_dir);
    st.db.run(move |c| load(c, cache, temp)).await
}

fn load(c: &rusqlite::Connection, cache: PathBuf, temp: PathBuf) -> Result<Inventory, Error> {
    let mut roots = vec![];
    let mut protected = vec![PathBuf::from(
        std::env::var("RUSTYBOX_ROMM_ROOT").unwrap_or_else(|_| "/data/library".into()),
    )];
    for lib in library::list_libraries(c)? {
        for path in lib.paths.into_iter().filter(|p| p.remote_url.is_none()) {
            roots.push(PathBuf::from(&path.path));
            if !path.writable || lib.kind == "archive" {
                protected.push(PathBuf::from(path.path));
            }
        }
    }
    roots.extend(protected.clone());
    let mut stmt=c.prepare("SELECT library_id,id FROM items WHERE kind IN ('zar','zip','iso') ORDER BY kind='iso',relpath,id")?;
    let mut sources = Vec::new();
    for row in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (lid, id) = row?;
        let (item, lp) = library::get_item(c, lid, id)?;
        if lp.remote_url.is_none() {
            sources.push(Source { item, lp });
        }
    }
    Ok(Inventory {
        sources,
        protected,
        roots,
        cache,
        temp,
    })
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    dev: u64,
    inode: u64,
    bytes: u64,
    links: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}
#[derive(Serialize, Deserialize)]
struct Record {
    stamp: Stamp,
    checked: u64,
    proof: Option<Proof>,
    error: Option<String>,
}

impl Source {
    fn resources(&self) -> [String; 5] {
        [
            format!("scan:{}", self.lp.library_id),
            format!("dest:{}", self.lp.id),
            format!("item:{}:{}", self.lp.library_id, self.item.id),
            format!("path:{}", self.lp.path),
            Loc::of(&self.lp).source_resource(&self.item.relpath),
        ]
    }
    fn outer(&self) -> &str {
        archive::split(&self.item.relpath).0
    }
    fn path(&self) -> PathBuf {
        Path::new(&self.lp.path).join(self.outer())
    }
    fn stamp(&self) -> Result<Stamp, Error> {
        if !self.item.available {
            return Err(Error::validation("Unavailable. Rescan the library."));
        }
        let m = archive::open(Path::new(&self.lp.path), self.outer())?.metadata()?;
        if m.len() != self.item.size as u64 || library::scan::mtime_secs(&m) != self.item.mtime {
            return Err(Error::validation(
                "Size or timestamp changed. Rescan the library.",
            ));
        }
        Ok(Stamp {
            dev: m.dev(),
            inode: m.ino(),
            bytes: m.len(),
            links: m.nlink(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        })
    }
    fn key(&self, cache: &Path) -> PathBuf {
        let key = format!(
            "{}\0{}\0{}",
            self.lp.path, self.item.kind, self.item.relpath
        );
        cache.join(format!(
            "{}.json",
            crate::xbox::xiso::audit::hex(&Sha256::digest(key))
        ))
    }
    fn validate(&self, temp: &Path, ctl: &Ctl) -> Result<Proof, Error> {
        let root = Path::new(&self.lp.path);
        let i = &self.item;
        let proof = if i.kind == "iso" {
            inspect(archive::open(root, &i.relpath)?, ctl)?
        } else {
            let src = archive::Source::open(root, &i.relpath, i.size as u64)?;
            let mut scratch = Scratch::new(temp)?;
            let (_, free) = library::health::space(&scratch.0)
                .ok_or_else(|| Error::backend("Cannot check scratch space"))?;
            if free < src.image_bound.saturating_mul(2).saturating_add(1 << 30) {
                return Err(Error::backend(
                    "Insufficient temporary space to validate this archive",
                ));
            }
            let image = src.stage(&scratch.0, ctl)?;
            let proof = inspect(fs::File::open(image)?, ctl)?;
            scratch.cleanup()?;
            proof
        };
        if !self.identity_matches(&proof) {
            return Err(Error::validation(
                "Image identity differs from the index. Rescan the library.",
            ));
        }
        Ok(proof)
    }

    fn identity_matches(&self, proof: &Proof) -> bool {
        let i = &self.item;
        let m = &proof.meta;
        i.title_id.as_ref() == Some(&m.title_id)
            && i.media_id == m.media_id
            && i.disc == m.disc.map(i64::from)
            && i.discs == m.discs.map(i64::from)
    }
}

fn cached(key: &Path, stamp: &Stamp) -> Option<Record> {
    let record: Record = serde_json::from_slice(&fs::read(key).ok()?).ok()?;
    (record.stamp == *stamp).then_some(record)
}

// Check the intended directories before creating them, including existing symlink ancestors.
fn resolved(path: &Path) -> Result<PathBuf, Error> {
    if path
        .components()
        .any(|p| p == std::path::Component::ParentDir)
    {
        return Err(Error::validation("Unsafe directory"));
    }
    for ancestor in path.ancestors() {
        if ancestor.try_exists()? {
            return Ok(ancestor
                .canonicalize()?
                .join(path.strip_prefix(ancestor).unwrap()));
        }
        if ancestor.symlink_metadata().is_ok() {
            return Err(Error::validation("Unresolved directory link"));
        }
    }
    Err(Error::validation("No accessible parent directory"))
}

impl Inventory {
    fn run(&self, job: &Job, force: bool) -> Result<(), Error> {
        let temp = resolved(&self.temp)?;
        let cache = resolved(&self.cache)?;
        for root in &self.roots {
            let root = resolved(root)?;
            if temp.starts_with(&root) || cache.starts_with(&root) {
                return Err(Error::validation(
                    "Choose temporary and configuration directories outside library roots",
                ));
            }
        }
        fs::create_dir_all(&cache)?;
        let ctl = Ctl {
            cancelled: &|| job.is_cancelled(),
            progress: &|_, _| {},
        };
        let mut reused = 0;
        let mut failed = 0;
        let total = self.sources.len();
        for (n, s) in self.sources.iter().enumerate() {
            ctl.check()?;
            job.progress(100. * n as f32 / total as f32);
            let key = s.key(&cache);
            let stamp = match s.stamp() {
                Ok(v) => v,
                Err(e) => {
                    job.log(format!("{} · {e}", s.item.relpath));
                    failed += 1;
                    continue;
                }
            };
            if !force
                && cached(&key, &stamp)
                    .is_some_and(|r| r.proof.as_ref().is_some_and(|p| s.identity_matches(p)))
            {
                reused += 1;
                continue;
            }
            job.step(format!(
                "{} of {total} · Checking {}",
                n + 1,
                s.item.relpath
            ));
            let result = s.validate(&temp, &ctl);
            ctl.check()?;
            let (proof, error) = match result {
                Ok(p) if s.stamp().ok().as_ref() == Some(&stamp) => (Some(p), None),
                Ok(_) => (None, Some("Source changed during validation".into())),
                Err(e) => (None, Some(e.to_string())),
            };
            if let Some(msg) = &error {
                failed += 1;
                job.log(format!("{} · {msg}", s.item.relpath));
            }
            let record = Record {
                stamp,
                proof,
                error,
                checked: jobs::now(),
            };
            let tmp = key.with_extension(format!("{}-{}.tmp", job.id, jobs::now()));
            fs::File::create_new(&tmp)
                .and_then(|f| serde_json::to_writer(f, &record).map_err(std::io::Error::other))?;
            fs::rename(tmp, key)?;
        }
        job.step(format!(
            "{} verified · {failed} need attention · {reused} cached",
            total - failed
        ));
        job.result(
            "library_audit",
            json!({"total":total,"failed":failed,"reused":reused}),
        );
        Ok(())
    }
}

#[derive(Default, Deserialize)]
pub(super) struct Options {
    #[serde(default)]
    force: bool,
}

pub(super) async fn start(State(st): S, opts: Option<Json<Options>>) -> ApiResult<Json<Value>> {
    let inv = inventory(&st).await?;
    if inv.sources.is_empty() {
        return Err(Error::validation("Scan a mounted ISO or archive library first").into());
    }
    let mut resources = BTreeSet::from(["archive-staging".into(), "library-audit".into()]);
    for s in &inv.sources {
        resources.extend(s.resources());
    }
    let job = st
        .jobs
        .create(
            "audit",
            "Validate archives and compare ISOs",
            resources.into_iter().collect(),
        )
        .map_err(|j| ApiError::busy(&j))?;
    let id = job.id;
    st.jobs.spawn(job, move |job| async move {
        tokio::task::spawn_blocking(move || inv.run(&job, opts.is_some_and(|o| o.force)))
            .await
            .map_err(|e| Error::backend(e.to_string()))?
    });
    Ok(Json(json!({"job":id})))
}

struct Row<'a> {
    src: &'a Source,
    record: Option<Record>,
    problem: Option<String>,
    busy: bool,
    identity: Option<(u64, u64, u64)>,
}
impl Row<'_> {
    // A naming convention suggests provenance only. Never promote a name
    // match to verified recovery, or override evidence of differing files.
    fn zar_pair(&self, other: &Row, outcome: &str) -> bool {
        let i = &self.src.item;
        let a = &other.src.item;
        let stem = |path: &Path| path.file_stem().map(|v| v.to_ascii_lowercase());
        a.kind == "zar"
            && !other.busy
            && other.problem.is_none()
            && self.problem.is_none()
            && !self.busy
            && matches!(outcome, "unverified" | "exact" | "content_only")
            && i.meta.as_deref() == Some("ok")
            && a.meta.as_deref() == Some("ok")
            && i.title_id.is_some()
            && i.title_id.as_deref() != Some("00000000")
            && i.title_id == a.title_id
            && i.media_id == a.media_id
            && i.disc == a.disc
            && i.discs == a.discs
            && stem(&self.src.path()) == stem(&other.src.path())
    }

    fn proof(&self) -> Option<&Proof> {
        self.record.as_ref()?.proof.as_ref()
    }
    fn details(&self) -> Value {
        let s = self.src;
        let i = &s.item;
        json!({"id":i.id,"path":s.path(),"member":archive::split(&i.relpath).1,"name":i.name,"kind":i.kind,
          "game":i.game_name,"title_id":i.title_id,"media_id":i.media_id,"disc":i.disc,"discs":i.discs,"bytes":i.size,
          "checked":self.record.as_ref().map(|r|r.checked),"proof":self.proof(),"problem":self.problem,"busy":self.busy})
    }
}

fn compare(iso: &Proof, archive: &Proof) -> &'static str {
    let a = &iso.meta;
    let b = &archive.meta;
    if a.title_id != b.title_id
        || a.disc != b.disc
        || a.media_id != b.media_id
        || a.discs != b.discs
    {
        return "variant";
    }
    if iso.tree_sha256 != archive.tree_sha256 {
        return "different";
    }
    if iso.image_bytes != archive.image_bytes || iso.image_sha256 != archive.image_sha256 {
        return "content_only";
    }
    "exact"
}

impl Inventory {
    fn report(&self, busy: HashSet<String>, running: Option<u64>) -> Value {
        let rows: Vec<_> = self
            .sources
            .iter()
            .map(|s| {
                let (record, problem, identity) = match s.stamp() {
                    Err(e) => (None, Some(e.to_string()), None),
                    Ok(stamp) => {
                        let key = s.key(&self.cache);
                        let record = cached(&key, &stamp)
                            .filter(|r| r.proof.as_ref().is_none_or(|p| s.identity_matches(p)));
                        let problem = if record.is_none() && key.exists() {
                            Some("Source changed or cache unreadable. Validate again.".into())
                        } else {
                            record.as_ref().and_then(|r| r.error.clone())
                        };
                        (record, problem, Some((stamp.dev, stamp.inode, stamp.links)))
                    }
                };
                Row {
                    src: s,
                    identity,
                    record,
                    problem,
                    busy: s.resources().iter().any(|r| busy.contains(r)),
                }
            })
            .collect();
        let (isos, archives): (Vec<_>, Vec<_>) =
            rows.iter().partition(|r| r.src.item.kind == "iso");
        let protected: Vec<_> = self
            .protected
            .iter()
            .map(|p| resolved(p))
            .collect::<Result<_, _>>()
            .unwrap_or_default();
        let mut result = Vec::new();
        let mut candidates = 0;
        let mut bytes = 0u64;
        let mut counted = HashSet::new();
        for iso in isos {
            let s = iso.src;
            let i = &s.item;
            let mut matches = vec![];
            let mut outcomes = HashSet::new();
            let mut discs = BTreeSet::new();
            let mut pairs = Vec::new();
            for a in &archives {
                let j = &a.src.item;
                if i.title_id.is_none() || j.title_id != i.title_id {
                    continue;
                }
                if let Some(p) = a.proof()
                    && let Some(d) = p.meta.disc
                {
                    discs.insert(i64::from(d));
                }
                if i.disc != j.disc {
                    continue;
                }
                let outcome = match (iso.proof(), a.proof()) {
                    _ if a.busy => "busy",
                    (Some(x), Some(y)) => compare(x, y),
                    _ => "unverified",
                };
                outcomes.insert(outcome);
                if iso.zar_pair(a, outcome) {
                    pairs.push(j.id);
                }
                let layout = iso.proof().zip(a.proof()).map(|(x, y)| {
                    if x.partition_offset != y.partition_offset {
                        "partition"
                    } else if x.image_bytes != y.image_bytes {
                        "length"
                    } else if outcome == "content_only" {
                        "layout_or_padding"
                    } else {
                        "same_extent"
                    }
                });
                matches.push(json!({"id":j.id,"comparison":outcome,"layout":layout,"path":a.src.path(),"name":j.name,"member":archive::split(&j.relpath).1}));
            }
            let missing: Vec<_> = (1..=i.discs.unwrap_or(0).min(255))
                .filter(|d| !discs.contains(d))
                .collect();
            let mut row = iso.details();
            row["matches"] = json!(matches);
            row["missing_archive_discs"] = json!(missing);
            let protected_path = protected.len() != self.protected.len()
                || !s.lp.writable
                || !matches!(iso.identity, Some((_, _, 1)))
                || s.path()
                    .canonicalize()
                    .map(|path| protected.iter().any(|root| path.starts_with(root)))
                    .unwrap_or(true);
            let status = if iso.busy {
                "busy"
            } else if iso.problem.is_some() {
                "error"
            } else if let Some(r) = &iso.record
                && let Some(p) = &r.proof
            {
                let m = &p.meta;
                if m.title_id == "00000000"
                    || m.media_id.is_none()
                    || !matches!((m.disc,m.discs),(Some(d),Some(n)) if d>0 && d<=n)
                {
                    "unknown"
                } else if outcomes.contains("exact") {
                    if protected_path || !counted.insert((r.stamp.dev, r.stamp.inode)) {
                        "protected"
                    } else {
                        bytes += r.stamp.bytes;
                        candidates += 1;
                        "candidate"
                    }
                } else if outcomes.contains("content_only") {
                    "content_only"
                } else if outcomes.contains("different") {
                    "different"
                } else if outcomes.contains("variant") {
                    "variant"
                } else if outcomes.is_empty() {
                    "no_archive"
                } else {
                    "unverified"
                }
            } else {
                "pending"
            };
            if !protected_path
                && let [id] = pairs.as_slice()
                && status != "candidate"
                && status != "protected"
                && let Some((dev, inode, _)) = iso.identity
                && counted.insert((dev, inode))
            {
                row["zar_pair"] = json!(id);
            }
            row["status"] = json!(status);
            result.push(row);
        }
        json!({"running":running,"generated":jobs::now(),"isos":result,"archives":archives.iter().map(|a|a.details()).collect::<Vec<_>>(),
            "candidates":candidates,"candidate_bytes":bytes})
    }
}

pub(super) async fn report(State(st): S) -> ApiResult<Json<Value>> {
    let inv = inventory(&st).await?;
    let active: Vec<_> = st
        .jobs
        .all()
        .into_iter()
        .filter(|j| !j.status().is_terminal())
        .collect();
    let running = active.iter().find(|j| j.kind == "audit").map(|j| j.id);
    let busy = active.iter().flat_map(|j| j.resources.clone()).collect();
    Ok(Json(
        tokio::task::spawn_blocking(move || inv.report(busy, running))
            .await
            .map_err(|e| Error::backend(e.to_string()))?,
    ))
}
