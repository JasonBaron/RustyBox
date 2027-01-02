//! Read-only virtual library. Only file versions present in the current RomM
//! snapshot can supply Xbox identity or be selected for deployment.
use super::*;
use crate::{igdb::store::GameMeta, romm::Selection, transfer::Loc};
use axum::{
    http::header,
    response::{IntoResponse, Response},
};

pub(in crate::web::console) const API_LIBRARY: i64 = -1;
const LABEL: &str = "RomM API";

#[derive(Default, Clone, Deserialize, Serialize)]
pub(super) struct Details {
    summary: Option<String>,
    path_cover_small: Option<String>,
    path_cover_large: Option<String>,
    igdb_id: Option<i64>,
    metadatum: Option<Metadata>,
}
#[derive(Default, Clone, Deserialize, Serialize)]
struct Metadata {
    genres: Option<Vec<String>>,
    developers: Option<Vec<String>>,
    publishers: Option<Vec<String>>,
    first_release_date: Option<i64>,
    average_rating: Option<f64>,
}
impl Details {
    // Only permit fixed origin RomM cover resources for this Xbox record.
    pub(super) fn cover_path(&self, platform: u64, id: u64, large: bool) -> Option<&str> {
        let prefix = format!("/assets/romm/resources/roms/{platform}/{id}/cover/");
        let mut paths = [&self.path_cover_small, &self.path_cover_large];
        if large {
            paths.reverse();
        }
        paths
            .into_iter()
            .flatten()
            .filter_map(|s| s.split('?').next())
            .find(|p| {
                matches!(
                    p.strip_prefix(&prefix),
                    Some(
                        "small.png"
                            | "big.png"
                            | "small.jpg"
                            | "big.jpg"
                            | "small.webp"
                            | "big.webp"
                    )
                )
            })
    }
    fn info(&self, tid: &str, name: &str, platform: u64, id: u64, ts: u64) -> GameMeta {
        let m = self.metadatum.clone().unwrap_or_default();
        GameMeta {
            title_id: tid.to_string(),
            status: "romm".into(),
            name: Some(name.into()),
            igdb_id: self.igdb_id,
            summary: self.summary.clone(),
            release: m
                .first_release_date
                .map(|v| if v > 10_000_000_000 { v / 1000 } else { v }),
            genres: m.genres.unwrap_or_default(),
            developers: m.developers.unwrap_or_default(),
            publishers: m.publishers.unwrap_or_default(),
            rating: m.average_rating,
            url: Some(format!("/rom/{id}?tab=media&subtab=walkthrough")),
            cover: self.cover_path(platform, id, false).map(|_| id.to_string()),
            fetched_at: ts as i64,
        }
    }
}

pub(in crate::web::console) fn fetch_cover(
    dir: &Path,
    id: u64,
    large: bool,
) -> Result<(&'static str, Vec<u8>), Error> {
    let cat = Catalog::load(dir).ok_or_else(|| Error::not_found("Missing RomM catalog"))?;
    let cfg = Config::env()
        .filter(|c| c.key() == cat.key)
        .ok_or_else(|| Error::not_found("Missing RomM configuration"))?;
    let path = cat
        .details
        .get(&id)
        .and_then(|d| d.cover_path(cat.platform, id, large))
        .ok_or_else(|| Error::not_found("Missing RomM cover"))?;
    let r = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(15))
        .build()
        .get(&format!("{}{path}", cfg.base))
        .set("Authorization", &format!("Bearer {}", cfg.token))
        .call()
        .map_err(|_| Error::backend("RomM cover unavailable"))?;
    if r.status() != 200 {
        return Err(Error::backend("RomM cover redirected"));
    }
    let mut buf = vec![];
    const MAX: u64 = 5 * 1024 * 1024;
    r.into_reader().take(MAX + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX {
        return Err(Error::backend("RomM cover too large"));
    }
    let mime = if buf.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if buf.starts_with(&[255, 216, 255]) {
        "image/jpeg"
    } else if buf.starts_with(b"RIFF") && buf.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        return Err(Error::backend("Invalid RomM cover"));
    };
    Ok((mime, buf))
}

pub(in crate::web::console) async fn cover(
    State(st): S,
    UrlPath(id): UrlPath<u64>,
) -> ApiResult<Response> {
    let dir = st.cfg.config_dir.clone();
    let (mime, data) = tokio::task::spawn_blocking(move || fetch_cover(&dir, id, false))
        .await
        .map_err(|_| ApiError::bad("RomM cover request interrupted"))??;
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "private, max-age=3600"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        data,
    )
        .into_response())
}

pub(in crate::web::console) struct Source {
    pub id: i64,
    pub item: send::SendItem,
    pub hit: Match,
    member: String,
}
impl Source {
    pub fn row(&self) -> Value {
        let i = &self.item;
        json!({"item_id":self.id,"title_id":i.title_id,"name":i.name,"kind":i.kind,"size":i.size,
            "available":true,"disc":i.disc,"relpath":i.relpath,"library_id":API_LIBRARY,"library_name":LABEL,
            "media_id":i.media_id,"discs":i.discs,"health":i.health,"member":self.member,
            "catalog_source":self.hit.source})
    }
}

impl Catalog {
    pub(super) fn save(&self, dir: &Path) -> Result<(), Error> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() as u64 > LIMIT {
            return Err(Error::backend("RomM catalog exceeds 16 MiB"));
        }
        crate::fsops::write_private(&dir.join(CACHE), &bytes)?;
        Ok(())
    }
    pub(super) fn reuse(&mut self, previous: Option<Self>) {
        let Some(mut old) = previous.filter(|c| c.key == self.key && c.api) else {
            return;
        };
        for (path, hit) in &mut self.entries {
            if let Some(hit) = hit
                && let Some(file) = &hit.remote
                && (file.modified.is_some() || file.sha1.is_some())
                && let Some(Some(prev)) = old.entries.remove(path)
                && prev.remote == hit.remote
            {
                hit.discs = prev.discs;
                hit.unavailable = prev.unavailable;
            }
        }
    }
    pub(in crate::web::console) fn sources(&self) -> Vec<Source> {
        let mut rows = vec![];
        if !self.api {
            return rows;
        }
        for (path, hit) in &self.entries {
            let Some(hit) = hit else { continue };
            let Some(d) = &hit.remote else { continue };
            for disc in &hit.discs {
                let meta = &disc.meta;
                let kind = crate::archive::kind(path).unwrap_or("iso");
                let relpath = match disc.index {
                    Some(i) => format!("{path}/@{i}"),
                    None => path.clone(),
                };
                // Negative, JS-safe IDs never alias SQLite rows. Include the
                // version and member so stale selections cannot change discs.
                let hash = Sha1::digest(
                    json!([
                        self.key,
                        d,
                        disc.index,
                        meta.title_id,
                        meta.media_id,
                        meta.disc
                    ])
                    .to_string(),
                );
                let id = -1 - ((u64::from_le_bytes(hash[..8].try_into().unwrap()) >> 12) as i64);
                let item = send::SendItem {
                    name: hit
                        .name
                        .clone()
                        .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path).to_owned()),
                    title_id: Some(meta.title_id.clone()),
                    kind: kind.into(),
                    relpath,
                    size: d.bytes as i64,
                    available: true,
                    content_kind: crate::xbox::meta::content_kind(meta.content_type).into(),
                    health: meta.health.clone(),
                    discs: meta.discs.map(i64::from),
                    disc: meta.disc.map(i64::from),
                    media_id: meta.media_id.clone(),
                    reused: false,
                    packages: vec![],
                    // No filesystem path is resolved until a private staging directory exists.
                    loc: Loc::Local(PathBuf::new()),
                    romm: Some(Selection {
                        download: d.clone(),
                        key: self.key.clone(),
                        image_bound: disc.image_bound,
                        member: disc.index,
                    }),
                };
                rows.push(Source {
                    id,
                    item,
                    hit: hit.clone(),
                    member: disc.member.clone(),
                });
            }
        }
        rows.sort_by_key(|s| (s.item.kind != "zar", s.item.relpath.clone()));
        rows
    }

    pub(in crate::web) fn games(&self) -> Vec<(library::Copy, GameMeta)> {
        self.sources()
            .into_iter()
            .filter_map(|s| {
                let i = s.item;
                let id = i.romm.as_ref()?.download.rom;
                let info = self.details.get(&id)?.info(
                    i.title_id.as_deref()?,
                    &i.name,
                    self.platform,
                    id,
                    self.synced,
                );
                Some((
                    library::Copy {
                        writable: false,
                        item_id: s.id,
                        library_id: API_LIBRARY,
                        library_name: LABEL.into(),
                        path_label: String::new(),
                        relpath: i.relpath,
                        kind: i.kind,
                        size: i.size,
                        available: true,
                        disc: i.disc,
                        discs: i.discs,
                        media_id: i.media_id,
                        health: i.health,
                    },
                    info,
                ))
            })
            .collect()
    }
}

pub(super) fn scan(
    dir: &Path,
    cfg: &Config,
    job: &crate::jobs::Job,
    quick: bool,
) -> Result<(), Error> {
    let _guard = REFRESH
        .try_lock()
        .map_err(|_| Error::conflict("A RomM refresh is already running"))?;
    job.step("Reading Xbox 360 file details and metadata from RomM");
    let mut cat = Catalog::fetch(cfg)?;
    cat.reuse(Catalog::load(dir));
    let token = job.cancel_token();
    let cancel = || token.is_cancelled();
    let ctl = Ctl {
        cancelled: &cancel,
        progress: &|_, _| {},
    };
    let agent = crate::romm::agent();
    let mut files: Vec<_> = cat
        .entries
        .iter()
        .filter_map(|(p, h)| Some((p, h.as_ref()?)))
        .filter(|(p, h)| h.remote.is_some() && (!quick || crate::archive::kind(p) != Some("zip")))
        .map(|(p, _)| p.clone())
        .collect();
    files.sort_by_key(|p| (crate::archive::kind(p) == Some("zip"), p.clone()));
    let total = files.len();
    let mut failed = 0;
    let mut missing = 0;
    let mut repeated = 0;
    let mut cached = 0;
    let mut saved_fast = false;
    for (n, path) in files.into_iter().enumerate() {
        ctl.check()?;
        if !saved_fast && crate::archive::kind(&path) == Some("zip") {
            // A deflated ISO may require reading gigabytes. Make indexed
            // ZAR and ISO sources usable while that pass is running.
            if n > 0 {
                cat.save(dir)?;
            }
            saved_fast = true;
        }
        let hit = cat.entries.get_mut(&path).and_then(Option::as_mut).unwrap();
        if hit.discs.is_empty() {
            // Reprobe every 404 so a restored file works without a metadata
            // change. Keep recurring misses out of the persistent event log.
            let previous_404 = hit.unavailable;
            if previous_404 {
                job.activity(format!(
                    "Rechecking unavailable RomM file · {} of {total}",
                    n + 1
                ));
            } else {
                job.step(format!(
                    "Reading RomM disc headers · {} of {total} · {path}",
                    n + 1
                ));
            }
            let d = hit.remote.as_ref().unwrap();
            hit.unavailable = false;
            match d.probe(cfg, &agent, &cancel) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    hit.unavailable = true;
                    missing += 1;
                    if previous_404 {
                        repeated += 1;
                    } else {
                        job.log(format!(
                            "RomM lists this file but returned HTTP 404 · {path}"
                        ));
                        eprintln!(
                            "{}",
                            json!({"event":"romm_file_unavailable","file":d.file,"rom":d.rom,"status":404})
                        );
                    }
                }
                Ok(mut discs)
                    if discs.iter().all(|d| {
                        d.meta.platform == "xbox360"
                            && crate::xbox::meta::content_kind(d.meta.content_type) == "game"
                    }) =>
                {
                    for disc in &mut discs {
                        disc.meta.game_name = None;
                    }
                    hit.discs = discs
                }
                result => {
                    ctl.check()?;
                    failed += 1;
                    let reason = result
                        .err()
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| "Unsupported disc type".to_owned());
                    job.log(format!("Skipped {path} · {reason}"));
                    eprintln!(
                        "{}",
                        json!({"event":"romm_index_error","file":d.file,"reason":reason})
                    );
                }
            }
        } else {
            cached += 1;
        }
        job.progress(99.0 * (n + 1) as f32 / total as f32);
    }
    ctl.check()?;
    cat.save(dir)?;
    if missing > 0 {
        job.log(format!(
            "RomM returned HTTP 404 for {missing} catalog files ({repeated} still unavailable). Review paths in Settings → RomM library. Check storage and rescan Xbox 360 in RomM."
        ));
    }
    job.step(format!(
        "Indexed {} of {total} RomM files · {cached} unchanged · {missing} unavailable in RomM · {failed} skipped",
        total - failed - missing
    ));
    eprintln!(
        "{}",
        json!({"event":"romm_index","files":total,"cached":cached,"failed":failed,"unavailable":missing})
    );
    if failed > 0 || (total > 0 && missing == total) {
        return Err(Error::backend(format!(
            "Indexed {} of {total} RomM files. Review the log for {missing} unavailable and {failed} skipped files.",
            total - failed - missing
        )));
    }
    Ok(())
}
