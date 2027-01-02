//! Console API: connection profiles, a file browser, the games on the console, comparing them
//! with a library, and sending games or fetching folders (as jobs that wait for the console).

use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{Path as UrlPath, Query, State},
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};

pub(super) mod artwork;
mod recovery;
pub(super) mod romm;
mod verify;
mod xex;
use serde_json::{Value, json};

use super::{ApiError, ApiResult, AppState, S};
use crate::{
    console::{
        self, Console, ConsoleGame, fake,
        ftp::{self, Ftp, ftp_path},
        send,
    },
    convert::Ctl,
    convert::plan::ItemRef,
    error::Error,
    library,
};

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/romm/cover/{id}", get(romm::cover))
        .route("/api/romm", get(romm::status))
        .route("/api/romm/refresh", post(romm::refresh))
        .route("/api/romm/archives", post(romm::archives))
        .route("/api/jobs/{job}/recovery", get(recovery::list))
        .route("/api/jobs/{job}/artwork", post(recovery::covers))
        .route("/api/jobs/{job}/transfer/{action}", post(control_transfer))
        .route("/api/jobs/{job}/retry/{item}/plan", post(recovery::preview))
        .route("/api/jobs/{job}/retry/{item}/start", post(recovery::start))
        .route("/api/consoles", get(list).post(create))
        .route("/api/consoles/test", post(test))
        .route("/api/consoles/{id}", put(update).delete(remove))
        .route("/api/consoles/{id}/ls", get(ls))
        .route("/api/consoles/{id}/selftest", post(selftest))
        .route("/api/consoles/{id}/mkdir", post(mkdir))
        .route("/api/consoles/{id}/rename", post(rename))
        .route("/api/consoles/{id}/delete", post(delete))
        .route(
            "/api/consoles/{id}/artwork",
            get(artwork::review).post(artwork::start),
        )
        .route("/api/consoles/{id}/xex/plan", post(xex::preview))
        .route("/api/consoles/{id}/xex/start", post(xex::start))
        .route("/api/consoles/{id}/verify", post(verify::start))
        .route("/api/consoles/{id}/status", get(connection_status))
        .route("/api/consoles/{id}/scan", post(scan))
        .route("/api/consoles/{id}/index", get(cached_index))
        .route("/api/consoles/{id}/index/refresh", post(refresh_index))
        .route("/api/consoles/{id}/deployments", get(deployments))
        .route("/api/consoles/{id}/games", get(games))
        .route("/api/consoles/{id}/compare", get(compare))
        .route("/api/consoles/{id}/inventory", get(inventory))
        .route("/api/consoles/{id}/send/plan", post(send_plan))
        .route("/api/consoles/{id}/send/start", post(send_start))
        .route("/api/consoles/{id}/fetch", post(fetch))
}

/// Slow network work runs off the async threads, with a limit so a dead console can't hang a page.
async fn limited<T: Send + 'static>(
    secs: u64,
    f: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    match tokio::time::timeout(Duration::from_secs(secs), tokio::task::spawn_blocking(f)).await {
        Ok(r) => r.map_err(|e| Error::backend(e.to_string()))?,
        Err(_) => Err(Error::coded(
            504,
            "CONSOLE_TIMEOUT",
            "The console didn't answer in time. Is it on, with Aurora running?",
        )),
    }
}

async fn cached_index(State(st): S, UrlPath(id): UrlPath<u32>) -> ApiResult<Json<Value>> {
    st.consoles.get(id)?;
    Ok(Json(
        json!({"index": console::index::load(&st.cfg.config_dir, id)?}),
    ))
}

async fn refresh_index(State(st): S, UrlPath(id): UrlPath<u32>) -> ApiResult<Json<Value>> {
    let c = st.consoles.get(id)?;
    let root = st.cfg.config_dir.clone();
    let job = st.jobs.create_queued(
        "console",
        &format!("Refresh evidence for {}", c.name),
        vec![format!("console:{id}")],
    );
    let job_id = job.id;
    st.jobs.spawn(job, move |job| async move {
        job.step("Reading console index and checking capabilities, free space and expected files");
        let token = job.cancel_token();
        let index = tokio::task::spawn_blocking(move || {
            let mut ftp = c.connect()?;
            let result = console::index::refresh(
                &mut ftp,
                &c,
                &root,
                &Ctl {
                    cancelled: &|| token.is_cancelled(),
                    progress: &|_, _| {},
                },
            );
            ftp.quit();
            result
        })
        .await
        .map_err(|e| Error::backend(e.to_string()))??;
        job.result("console_index", json!({
            "deployment_count": index.deployments.len(), "confirmation_count": index.confirmations.len(),
            "rest_supported": index.rest_supported, "space": index.space
        }));
        Ok(())
    });
    Ok(Json(json!({"job":job_id})))
}

/// Persistent file-level deployment evidence, with no FTP credentials.
async fn deployments(State(st): S, UrlPath(id): UrlPath<u32>) -> ApiResult<Json<Value>> {
    st.consoles.get(id)?;
    let root = st.cfg.config_dir.join("deployments").join(id.to_string());
    let manifests = tokio::task::spawn_blocking(
        move || -> Result<Vec<console::deployment::Manifest>, Error> {
            let mut manifests = Vec::new();
            let entries = match std::fs::read_dir(root) {
                Ok(e) => e,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(manifests),
                Err(e) => return Err(e.into()),
            };
            for entry in entries {
                let path = entry?.path();
                if path.extension().is_some_and(|e| e == "json") {
                    manifests.push(serde_json::from_slice(&std::fs::read(path)?)?);
                }
            }
            manifests.sort_by_key(|m| std::cmp::Reverse(m.updated));
            Ok(manifests)
        },
    )
    .await
    .map_err(|e| Error::backend(e.to_string()))??;
    Ok(Json(json!({"manifests": manifests})))
}

// ── Profiles ─────────────────────────────────────────────────────────────────

async fn list(State(st): S) -> Json<Value> {
    Json(json!(
        st.consoles
            .all()
            .iter()
            .map(|c| c.public())
            .collect::<Vec<_>>()
    ))
}

async fn create(State(st): S, Json(c): Json<Console>) -> ApiResult<Json<Value>> {
    let c = st.consoles.put(Console { id: 0, ..c })?;
    Ok(Json(c.public()))
}

async fn update(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Json(c): Json<Console>,
) -> ApiResult<Json<Value>> {
    let prior = st.consoles.get(id)?;
    let saved = st.consoles.put(Console { id, ..c })?;
    if prior.host != saved.host || prior.port != saved.port || prior.game_paths != saved.game_paths
    {
        let _ = std::fs::remove_file(games_cache(&st, id));
    }
    Ok(Json(saved.public()))
}

async fn remove(State(st): S, UrlPath(id): UrlPath<u32>) -> ApiResult<Json<Value>> {
    st.consoles.remove(id)?;
    let _ = std::fs::remove_file(games_cache(&st, id));
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct TestReq {
    /// Test a saved console (its stored password is used)...
    id: Option<u32>,
    /// ...or details typed in but not saved yet.
    #[serde(flatten)]
    console: Console,
}

/// A short authenticated FTP check. Avoid opening another connection while
/// the console is in use, particularly on dashboards with one available slot.
async fn connection_status(State(st): S, UrlPath(id): UrlPath<u32>) -> ApiResult<Json<Value>> {
    let mut c = st.consoles.get(id)?;
    let resource = format!("console:{id}");
    let state = if st
        .jobs
        .all()
        .iter()
        .any(|j| j.resources.contains(&resource) && !j.status().is_terminal())
    {
        "busy"
    } else {
        c.transfer.connect_timeout_secs = c.transfer.connect_timeout_secs.min(3);
        c.transfer.operation_timeout_secs = c.transfer.operation_timeout_secs.min(3);
        match limited(6, move || {
            let ftp = c.connect()?;
            ftp.quit();
            Ok(())
        })
        .await
        {
            Ok(()) => "online",
            Err(Error::Coded { code, .. }) if code == "CONSOLE_LOGIN" => "login_failed",
            Err(Error::Coded { code, .. })
                if code == "CONSOLE_UNREACHABLE" || code == "CONSOLE_TIMEOUT" =>
            {
                "offline"
            }
            Err(_) => "unavailable",
        }
    };
    Ok(Json(json!({"state":state,"checked":crate::jobs::now()})))
}

/// Try a connection and list the drives the console shows.
async fn test(State(st): S, Json(req): Json<TestReq>) -> ApiResult<Json<Value>> {
    let mut c = req.console;
    if let Some(id) = req.id {
        let saved = st.consoles.get(id)?;
        if c.password.is_empty() {
            c.password = saved.password;
        }
    }
    if c.host.trim().is_empty() {
        return Err(ApiError::bad("Enter the console's IP address"));
    }
    let c2 = c.clone();
    let drives = limited(20, move || {
        let mut f = Ftp::connect(&c2.login())?;
        let d = f.list("/")?;
        f.quit();
        Ok(d)
    })
    .await?;
    Ok(Json(json!({
        "ok": true,
        "drives": drives.iter().filter(|e| e.is_dir).map(|e| &e.name).collect::<Vec<_>>(),
    })))
}

// ── Browsing and file operations ─────────────────────────────────────────────

#[derive(Deserialize)]
struct PathQuery {
    path: Option<String>,
}

async fn ls(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Query(q): Query<PathQuery>,
) -> ApiResult<Json<Value>> {
    let c = st.consoles.get(id)?;
    let path = ftp_path(&q.path.unwrap_or_default());
    let p2 = path.clone();
    let mut entries = limited(30, move || {
        let mut f = c.connect()?;
        let e = f.list(&p2)?;
        f.quit();
        Ok(e)
    })
    .await?;
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let parent = (path != "/").then(|| ftp::parent(&path));
    Ok(Json(json!({
        "path": path,
        "parent": parent,
        "entries": entries.iter().map(|e| json!({"name": e.name, "is_dir": e.is_dir, "size": e.size})).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct MkdirReq {
    path: String,
}

async fn mkdir(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Json(req): Json<MkdirReq>,
) -> ApiResult<Json<Value>> {
    let c = st.consoles.get(id)?;
    let path = valid_target(&req.path)?;
    limited(30, move || {
        let mut f = c.connect()?;
        f.mkdir_p(&path)?;
        f.quit();
        Ok(())
    })
    .await?;
    Ok(Json(json!({"ok": true})))
}

/// A path the user typed, which must be inside a drive (not the top, not a drive itself).
fn valid_target(raw: &str) -> Result<String, Error> {
    let p = ftp_path(raw);
    if p.split('/').any(|s| s == "..") {
        return Err(Error::validation("Invalid path"));
    }
    if p.matches('/').count() < 2 {
        return Err(Error::validation(
            "Choose a folder inside a drive, such as Hdd1/Games",
        ));
    }
    Ok(p)
}

#[derive(Deserialize)]
struct RenameReq {
    from: String,
    to: String,
}

async fn rename(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Json(req): Json<RenameReq>,
) -> ApiResult<Json<Value>> {
    let c = st.consoles.get(id)?;
    let (from, to) = (valid_target(&req.from)?, valid_target(&req.to)?);
    limited(30, move || {
        let mut f = c.connect()?;
        if f.stat(&to)?.is_some() {
            return Err(Error::conflict(format!(
                "{to} already exists on the console"
            )));
        }
        f.rename(&from, &to)?;
        f.quit();
        Ok(())
    })
    .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct DeleteReq {
    path: String,
    #[serde(default)]
    confirm: bool,
}

/// Delete a file or folder on the console. Without `confirm` it only says what would go.
async fn delete(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Json(req): Json<DeleteReq>,
) -> ApiResult<Json<Value>> {
    let c = st.consoles.get(id)?;
    let path = valid_target(&req.path)?;
    let (c2, p2) = (c.clone(), path.clone());
    let (is_dir, files, bytes) = limited(120, move || {
        let mut f = c2.connect()?;
        let s = f
            .stat(&p2)?
            .ok_or_else(|| Error::not_found(format!("{p2} isn't on the console")))?;
        let (files, bytes) = if s.is_dir {
            let t = console::remote_tree(&mut f, &p2)?;
            (
                t.iter().filter(|e| !e.is_dir).count(),
                t.iter().map(|e| e.size).sum::<u64>(),
            )
        } else {
            (1, s.size)
        };
        f.quit();
        Ok((s.is_dir, files, bytes))
    })
    .await?;
    if !req.confirm {
        return Ok(Json(
            json!({"path": path, "is_dir": is_dir, "files": files, "bytes": bytes}),
        ));
    }
    let job = st.jobs.create_queued(
        "console",
        &format!("Delete {path} from {}", c.name),
        vec![format!("console:{id}")],
    );
    let job_id = job.id;
    st.jobs.spawn(job, move |job| async move {
        job.step(format!("Deleting {path}"));
        let p = path.clone();
        tokio::task::spawn_blocking(move || -> Result<(), Error> {
            let mut f = c.connect()?;
            if is_dir {
                f.delete_tree(&p)?;
            } else {
                f.delete_file(&p)?;
            }
            f.quit();
            Ok(())
        })
        .await
        .map_err(|e| Error::backend(e.to_string()))??;
        job.log(format!("Deleted {path}"));
        Ok(())
    });
    Ok(Json(json!({"job": job_id})))
}

// ── Games on the console ─────────────────────────────────────────────────────

fn games_cache(st: &AppState, id: u32) -> std::path::PathBuf {
    st.cfg.config_dir.join(format!("console-{id}-games.json"))
}

fn load_games(st: &AppState, id: u32) -> Option<(i64, Vec<ConsoleGame>)> {
    let v: Value = serde_json::from_slice(&std::fs::read(games_cache(st, id)).ok()?).ok()?;
    Some((
        v["scanned"].as_i64()?,
        serde_json::from_value(v["games"].clone()).ok()?,
    ))
}

async fn games(State(st): S, UrlPath(id): UrlPath<u32>) -> ApiResult<Json<Value>> {
    st.consoles.get(id)?;
    Ok(Json(match load_games(&st, id) {
        Some((at, g)) => {
            json!({"scanned": at, "stale":games_cache(&st,id).with_extension("stale").exists(), "games": g})
        }
        None => json!({"scanned": null, "games": []}),
    }))
}

/// Look through the console's games folders for title folders (a job; the result is kept).
async fn scan(State(st): S, UrlPath(id): UrlPath<u32>) -> ApiResult<Json<Value>> {
    let c = st.consoles.get(id)?;
    let job = st.jobs.create_queued(
        "console",
        &format!("Scan {}", c.name),
        vec![format!("console:{id}")],
    );
    let job_id = job.id;
    let cache = games_cache(&st, id);
    let index_root = st.cfg.config_dir.clone();
    st.jobs.spawn(job, move |job| async move {
        let (j, token) = (job.clone(), job.cancel_token());
        let result = tokio::task::spawn_blocking(move || -> Result<Vec<ConsoleGame>, Error> {
            let mut f = c.connect()?;
            let cancelled = || token.is_cancelled();
            let progress = |_: f32, what: &str| j.step(what.to_string());
            let g = console::scan_games(
                &mut f,
                &c,
                &Ctl {
                    cancelled: &cancelled,
                    progress: &progress,
                },
            )?;
            if let Err(e) = console::index::refresh(
                &mut f,
                &c,
                &index_root,
                &Ctl {
                    cancelled: &cancelled,
                    progress: &progress,
                },
            ) {
                j.log(format!(
                    "Console scan succeeded, but evidence index refresh failed: {e}"
                ));
            }
            f.quit();
            Ok(g)
        })
        .await
        .map_err(|e| Error::backend(e.to_string()))
        .and_then(|r| r);
        if result.is_err() {
            mark_stale(&cache);
        }
        let games = result?;
        job.log(format!(
            "{} game folder(s) found on the console",
            games.len()
        ));
        store_games(&cache, &games);
        job.result("console_scan", json!({"games": games.len()}));
        Ok(())
    });
    Ok(Json(json!({"job": job_id})))
}

fn mark_stale(cache: &std::path::Path) {
    let _ = std::fs::write(cache.with_extension("stale"), b"1");
}
fn store_games(cache: &std::path::Path, games: &[ConsoleGame]) {
    if std::fs::write(
        cache.with_extension("tmp"),
        serde_json::to_vec(&json!({"scanned": crate::jobs::now(), "games": games}))
            .unwrap_or_default(),
    )
    .and_then(|_| std::fs::rename(cache.with_extension("tmp"), cache))
    .is_ok()
    {
        let _ = std::fs::remove_file(cache.with_extension("stale"));
    } else {
        mark_stale(cache);
    }
}

#[derive(Deserialize)]
struct CompareQuery {
    library: i64,
    #[serde(default)]
    allow_unscanned: bool,
}
async fn inventory(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Query(mut q): Query<CompareQuery>,
) -> ApiResult<Json<Value>> {
    q.allow_unscanned = true;
    compare(State(st), UrlPath(id), Query(q)).await
}

fn source_packages(
    relpath: &str,
    title_id: Option<&str>,
    lp: &library::LibPath,
) -> Result<Vec<console::Package>, Error> {
    let loc = crate::transfer::Loc::of(lp);
    let mut packages = vec![];
    let tree = loc.tree(relpath)?;
    for file in tree
        .iter()
        .filter(|f| !f.is_dir && !f.rel.contains(".data/"))
    {
        let path = format!("{relpath}/{}", file.rel);
        let header_bytes = loc.read(&path, 0, file.size.min(0x2000))?;
        if let Ok(header) = crate::xbox::stfs::parse(&header_bytes) {
            if crate::xbox::meta::content_kind(Some(header.content_type)) != "game" {
                continue;
            }
            let package_tree =
                console::deployment::selected_tree(&tree, std::slice::from_ref(&file.rel));
            let mut sizes = vec![];
            while let Some(part) = package_tree.iter().find(|e| {
                !e.is_dir
                    && e.rel.eq_ignore_ascii_case(&format!(
                        "{}.data/Data{:04}",
                        file.rel,
                        sizes.len()
                    ))
            }) {
                sizes.push(part.size);
                if sizes.len() > 10000 {
                    break;
                }
            }
            let mut problems = crate::xbox::meta::god_problem_list(
                file.size,
                Some(header.content_type),
                Some(&sizes),
                crate::xbox::meta::god_parts(&header_bytes.as_slice(), file.size),
            );
            if title_id.is_some_and(|t| !t.eq_ignore_ascii_case(&header.title_id)) {
                problems.push("Package Title ID differs from the indexed game".into());
            }
            let health = if problems.is_empty() {
                None
            } else {
                Some(problems.join("; "))
            };
            packages.push(console::Package {
                data_parts: Some(sizes.len()),
                verified_at_upload: false,
                size_confirmed: false,
                path: file.rel.clone(),
                media_id: header.media_id,
                disc: header.disc_number,
                discs: header.disc_count,
                health,
                bytes: package_tree
                    .iter()
                    .filter(|e| !e.is_dir)
                    .map(|e| e.size)
                    .sum(),
            });
        }
    }
    if packages.is_empty() {
        return Err(Error::validation(
            "No readable game packages found in the GOD source",
        ));
    }
    Ok(packages)
}

/// What a library has that the console doesn't, and the other way round, from the last scan.
async fn compare(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Query(q): Query<CompareQuery>,
) -> ApiResult<Json<Value>> {
    st.consoles.get(id)?;
    let (at, on_console) = match load_games(&st, id) {
        Some(data) => data,
        None if q.allow_unscanned => (0, vec![]),
        None => {
            return Err(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "NOT_SCANNED",
                "Scan the console first",
                true,
            ));
        }
    };
    let lib = q.library;
    // Keep filesystem and remote-agent reads outside the shared database lock.
    let (rows, libraries) = st.db.run(move |c| {
        let libraries = library::list_libraries(c)?;
        if lib != 0 && !libraries.iter().any(|l| l.id == lib) {
            return Err(Error::not_found(format!("No library #{lib}")));
        }
        let mut stmt = c.prepare(
            "SELECT i.id, i.title_id, coalesce(i.game_name, i.name), i.kind, i.size,
                    i.available, i.disc, i.relpath, i.library_id, i.media_id, i.discs,
                    i.health, l.name, i.path_id, i.name
             FROM items i JOIN libraries l ON l.id = i.library_id
             WHERE (?1=0 OR i.library_id=?1) AND i.kind IN ('iso','god','zar','zip')
               AND (i.content_type IS NULL OR i.content_type IN ('00007000','00005000','000D0000','00004000'))
             ORDER BY i.title_id,i.disc,i.relpath",
        )?;
        let rows = stmt.query_map([lib], |r| {
            let row = json!({
                "item_id": r.get::<_, i64>(0)?,
                "title_id": r.get::<_, Option<String>>(1)?.map(|t|t.to_uppercase()),
                "name": r.get::<_, String>(2)?,
                "kind": r.get::<_, String>(3)?,
                "size": r.get::<_, i64>(4)?,
                "available": r.get::<_, bool>(5)?,
                "disc": r.get::<_, Option<i64>>(6)?,
                "relpath": r.get::<_, String>(7)?,
                "library_id": r.get::<_, i64>(8)?,
                "media_id": r.get::<_, Option<String>>(9)?,
                "discs": r.get::<_, Option<i64>>(10)?,
                "health": r.get::<_, Option<String>>(11)?,
                "library_name": r.get::<_, String>(12)?,
                "member": r.get::<_, String>(14)?,
            });
            Ok((row, r.get::<_, i64>(13)?))
        })?.collect::<Result<Vec<_>, _>>()?;
        Ok((rows, libraries))
    }).await?;
    let dir = st.cfg.config_dir.clone();
    let (rows, romm) = limited(300, move || {
        let catalog = romm::Catalog::load(&dir);
        let mut matched = std::collections::HashSet::new();
        let game_paths:Vec<_>=libraries.iter().filter(|l|matches!(l.kind.as_str(),"iso"|"god"|"archive")).flat_map(|l|&l.paths).filter(|lp|lp.remote_url.is_none()).map(|lp|std::path::PathBuf::from(&lp.path)).collect();
        let paths: std::collections::HashMap<_, _> = libraries
            .into_iter()
            .flat_map(|l| l.paths)
            .map(|p| (p.id, p))
            .collect();
        let mut archives = std::collections::HashMap::new();
        let mut inventory = Vec::with_capacity(rows.len());
        for (mut row, path_id) in rows {
            if lib==0 && let (Some(cat),Some(lp))=(&catalog,paths.get(&path_id))
                && cat.supersedes(row["library_name"].as_str().unwrap_or_default(),&lp.label,lp.writable) {continue}
            if let Some(hit) = catalog.as_ref().and_then(|cat| {
                cat.find(
                    paths.get(&path_id)?,
                    row["relpath"].as_str()?,
                    row["size"].as_i64()?,
                )
            }) {
                if let Some(name) = &hit.name {
                    row["name"] = json!(name);
                }
                row["catalog_source"] = json!(hit.source);
                row["library_name"] = json!(format!(
                    "RomM · {}",
                    row["library_name"].as_str().unwrap_or_default()
                ));
                matched.insert(hit.source.item_id.clone());
            }
            if matches!(row["kind"].as_str(),Some("zar"|"zip")) && let Some(rel)=row["relpath"].as_str() {
                let key=(path_id,crate::archive::split(rel).0.to_string());
                archives.insert(key,row.get("catalog_source").is_some());
            }
            if row["kind"] == "god" && row["available"] == true {
                let lp = paths
                    .get(&path_id)
                    .ok_or_else(|| Error::not_found(format!("No folder #{path_id}")))?;
                match source_packages(
                    row["relpath"].as_str().unwrap(),
                    row["title_id"].as_str(),
                    lp,
                ) {
                    Ok(packages) => row["packages"] = json!(packages),
                    Err(error) => row["package_error"] = json!(error.to_string()),
                }
            }
            inventory.push(row);
        }
        if lib==0 && let Some(cat)=&catalog {
            for remote in cat.sources() {
                matched.insert(remote.hit.source.item_id.clone());
                if matches!(remote.item.kind.as_str(),"zar"|"zip") { archives.insert((-1,crate::archive::split(&remote.item.relpath).0.to_string()),true); }
                inventory.push(remote.row());
            }
        }
        let status = catalog.map(|c| {
            let mut v = c.status();
            v["matched"] = json!(matched.len());
            v["archives_indexed"]=json!(archives.len());
            v["archives_matched"]=json!(archives.values().filter(|&&v|v).count());
            v["indexed_root"] = json!(c.covered_by(&game_paths));
            eprintln!("{}",json!({"event":"romm_match","console":id,"library":lib,"indexed_items":inventory.len(),"matched":matched.len(),"archives_indexed":v["archives_indexed"],"archives_matched":v["archives_matched"],"roms":v["roms"],"indexed_root":v["indexed_root"]}));
            v
        });
        Ok((inventory, status))
    })
    .await?;
    let inventory_rows = rows.clone();
    let mut console_inventory = on_console.clone();
    if let Ok(Some(index)) = console::index::load(&st.cfg.config_dir, id) {
        index.mark_verified(&mut console_inventory);
    }
    let console_ids: std::collections::HashSet<String> = on_console
        .iter()
        .map(|g| g.title_id.to_uppercase())
        .collect();
    let lib_ids: std::collections::HashSet<String> = rows
        .iter()
        .map(|r| r["title_id"].as_str().unwrap_or("").to_string())
        .collect();
    let (both, only_library): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .partition(|r| console_ids.contains(r["title_id"].as_str().unwrap_or("")));
    let only_console: Vec<_> = on_console
        .into_iter()
        .filter(|g| !lib_ids.contains(&g.title_id.to_uppercase()))
        .collect();
    Ok(Json(json!({
        "scanned": at,
        "stale":games_cache(&st,id).with_extension("stale").exists(),
        "items": inventory_rows,
        "romm":romm,
        "console_games":console_inventory,
        "both": both,
        "only_library": only_library,
        "only_console": only_console,
    })))
}

// ── Sending games ────────────────────────────────────────────────────────────

#[derive(Deserialize, Serialize, Clone, Default)]
pub(super) struct SendReq {
    /// Games from libraries...
    #[serde(default)]
    pub(super) items: Vec<ItemRef>,
    #[serde(default)]
    exact_source: bool,
    /// ...or games found in a folder (a mounted USB stick, a download folder): the folder, and
    /// the ids `Import` found in it.
    folder: Option<FolderReq>,
    /// One of the console's games folders (default: its first).
    pub(super) dest: Option<String>,
    layout: Option<String>,
    source_ref: Option<console::deployment::SourceRef>,
    #[serde(default)]
    catalog_sources: std::collections::HashMap<i64, console::deployment::SourceRef>,
    checksum_readback: Option<bool>,
    #[serde(default)]
    reuse_checksums: bool,
    #[serde(default)]
    repair: bool,
    #[serde(default)]
    targets: std::collections::HashMap<i64, Vec<send::Target>>,
    #[serde(default)]
    reviewed_console: Option<(u32, String, u16)>,
    #[serde(default)]
    after_copy: console::completion::Action,
    #[serde(default)]
    artwork: artwork::Mode,
    #[serde(default)]
    retain_god: bool,
    #[serde(default)]
    packages: std::collections::HashMap<i64, Vec<String>>,
    #[serde(default)]
    replace: bool,
}

impl SendReq {
    /// Send these library games to a games folder on the console (its first if `dest` is `None`).
    pub(super) fn games(items: Vec<ItemRef>, dest: Option<String>) -> SendReq {
        SendReq {
            items,
            dest,
            ..Default::default()
        }
    }
}

#[derive(Deserialize, Serialize, Clone)]
struct FolderReq {
    path: String,
    select: Vec<String>,
}

async fn plan_for(st: &AppState, id: u32, req: &SendReq) -> ApiResult<(Console, send::Plan)> {
    let c = st.consoles.get(id)?;
    let layout = req.layout.clone().unwrap_or_else(|| "titleid".into());
    if !crate::settings::LAYOUTS.contains(&layout.as_str()) {
        return Err(ApiError::bad(format!("Unknown GOD layout '{layout}'")));
    }
    let mut items: Vec<send::SendItem> = Vec::new();
    if let Some(f) = req.folder.clone() {
        let (roots, source) = (
            st.cfg.roots.clone(),
            crate::transfer::plan::Source::Folder { path: f.path },
        );
        let resolved = st
            .db
            .run(move |c| crate::transfer::plan::resolve(c, &source, &roots))
            .await?;
        let wanted: std::collections::HashMap<_, _> = f
            .select
            .iter()
            .enumerate()
            .map(|(i, id)| (id.clone(), i))
            .collect();
        if wanted.len() != f.select.len() {
            return Err(ApiError::bad("Duplicate folder selection"));
        }
        let found = limited(300, move || {
            let all = crate::transfer::plan::discover(&resolved)?;
            Ok((all, resolved))
        })
        .await?;
        let (mut all, resolved) = found;
        for id in wanted.keys() {
            if !all.iter().any(|c| &c.id == id) {
                return Err(ApiError::bad(format!(
                    "{id} wasn't found in the folder any more. Look inside it again."
                )));
            }
        }
        all.retain(|c| wanted.contains_key(&c.id));
        all.sort_by_key(|c| wanted[&c.id]);
        for c in all {
            items.push(send::SendItem {
                romm: None,
                name: c.name,
                title_id: c.title_id,
                kind: c.kind,
                relpath: if resolved.base.is_empty() {
                    c.id
                } else {
                    format!("{}/{}", resolved.base, c.id)
                },
                size: c.size as i64,
                available: true,
                content_kind: c.content_kind,
                health: c.health,
                discs: c.discs,
                disc: c.disc,
                media_id: c.media_id,
                reused: false,
                packages: vec![],
                loc: resolved.loc.clone(),
            });
        }
    }
    if req
        .packages
        .keys()
        .any(|id| !req.items.iter().any(|r| r.item_id == *id))
    {
        return Err(ApiError::bad(
            "Package selection does not match the selected games",
        ));
    }
    let refs = req.items.clone();
    let lib_items = st
        .db
        .run(move |conn| {
            refs.iter()
                .filter(|r| r.library_id != romm::API_LIBRARY)
                .map(|r| library::get_item(conn, r.library_id, r.item_id))
                .collect::<Result<Vec<_>, _>>()
        })
        .await?;
    let catalog = romm::Catalog::load(&st.cfg.config_dir);
    let mut sources = vec![None; items.len()];
    let mut local = lib_items.into_iter();
    let mut remote = std::collections::HashMap::new();
    if req.items.iter().any(|r| r.library_id == romm::API_LIBRARY)
        && let Some(cat) = &catalog
    {
        for source in cat.sources() {
            if remote.insert(source.id, source).is_some() {
                return Err(ApiError::bad("Ambiguous RomM source ID"));
            }
        }
    }
    for r in &req.items {
        if r.library_id == romm::API_LIBRARY {
            let source = remote.remove(&r.item_id).ok_or_else(|| {
                ApiError::bad("RomM file changed. Reindex and review the selection.")
            })?;
            if req.catalog_sources.get(&r.item_id) != Some(&source.hit.source)
                || req.packages.contains_key(&r.item_id)
            {
                return Err(ApiError::bad("Invalid RomM file selection"));
            }
            sources.push(Some(source.hit));
            items.push(source.item);
            continue;
        }
        let (item, lp) = local
            .next()
            .ok_or_else(|| ApiError::bad("Missing local source"))?;
        let hit = catalog
            .as_ref()
            .and_then(|c| c.find(&lp, &item.relpath, item.size))
            .cloned();
        if let Some(expected) = req.catalog_sources.get(&item.id)
            && hit.as_ref().map(|h| &h.source) != Some(expected)
        {
            return Err(ApiError::bad(
                "The RomM match changed. Refresh the catalog and review the selection.",
            ));
        }
        sources.push(hit);
        let mut source = send::SendItem::from_library(&item, &lp);
        if item.kind == "iso"
            && !req.exact_source
            && item.title_id.is_some()
            && item.media_id.as_ref().is_some_and(|m| m != "00000000")
        {
            let identity = item.clone();
            let candidates=st.db.run(move |db| {
                let mut stmt=db.prepare("SELECT library_id,id FROM items WHERE kind='god' AND title_id=?1 AND available=1")?;
                let ids:Vec<(i64,i64)>=stmt.query_map(rusqlite::params![identity.title_id],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<Result<_,_>>()?;
                ids.into_iter().map(|(lib,id)|library::get_item(db,lib,id)).collect::<Result<Vec<_>,_>>()
            }).await?;
            let expected_media = item.media_id.clone().unwrap();
            let expected_disc = item.disc;
            let reusable = limited(300, move || {
                for (god, path) in candidates {
                    if god.health.is_some() {
                        continue;
                    }
                    let Ok(available_packages) =
                        source_packages(&god.relpath, god.title_id.as_deref(), &path)
                    else {
                        continue;
                    };
                    if let Some(package) = available_packages.into_iter().find(|p| {
                        p.media_id.eq_ignore_ascii_case(&expected_media)
                            && expected_disc.is_none_or(|d| d == p.disc as i64)
                            && p.health.is_none()
                    }) {
                        return Ok(Some((god, path, package)));
                    }
                }
                Ok(None)
            })
            .await?;
            if let Some((god, path, package)) = reusable {
                source = send::SendItem::from_library(&god, &path);
                source.reused = true;
                source.select_packages(vec![package]);
            }
        }
        let requested = req.packages.get(&item.id);
        if requested.is_some() && item.kind != "god" {
            return Err(ApiError::bad("Only GOD sources support package selection"));
        }
        if item.kind == "god" {
            let result = limited(300, move || {
                source_packages(&item.relpath, item.title_id.as_deref(), &lp)
            })
            .await;
            match (result, requested) {
                (Ok(mut packages), Some(paths)) => {
                    packages.retain(|p| paths.contains(&p.path));
                    if paths.is_empty() || packages.len() != paths.len() {
                        return Err(ApiError::bad(
                            "Selected package is unavailable or duplicated. Refresh the inventory.",
                        ));
                    }
                    source.select_packages(packages);
                }
                (Ok(packages), None) => {
                    if let Some(problem) = packages.iter().find_map(|p| p.health.clone()) {
                        source.health = Some(problem);
                    }
                }
                (Err(error), _) => source.health = Some(error.to_string()),
            }
        }
        items.push(source);
    }
    let repair = req.repair;
    let targets = req.targets.clone();
    let refs = req.items.clone();
    if req
        .reviewed_console
        .as_ref()
        .is_some_and(|(saved_id, host, port)| *saved_id != id || *host != c.host || *port != c.port)
    {
        return Err(ApiError::bad(
            "Console address changed. Verify this selection again.",
        ));
    }
    if !targets.is_empty()
        && (req.replace
            || !req.exact_source
            || req.folder.is_some()
            || req.reuse_checksums
            || req.checksum_readback != Some(true)
            || req.after_copy != console::completion::Action::None
            || targets.len() != refs.len()
            || refs
                .iter()
                .any(|r| targets.get(&r.item_id).is_none_or(Vec::is_empty)))
    {
        return Err(ApiError::bad(
            "Reviewed checks require explicit library packages, full checksums and no completion action",
        ));
    }
    if repair && req.replace {
        return Err(ApiError::bad("Choose either Repair or Replace"));
    }
    let (c2, dest, replace) = (c.clone(), req.dest.clone(), req.replace);
    let plan = limited(300, move || {
        let mut f = c2.connect()?;
        f.repair = repair;
        let mut p = send::build(
            &c2,
            &mut f,
            &items,
            &send::Options {
                dest: dest.as_deref(),
                layout: &layout,
                replace,
            },
        )?;
        if !targets.is_empty() {
            if p.entries.len() != refs.len() {
                return Err(Error::validation("Source selection changed"));
            }
            for (entry, r) in p.entries.iter_mut().zip(&refs) {
                if let Some(w) = entry.work.as_mut() {
                    w.targets = targets[&r.item_id].clone();
                    let prefix = format!("{}/", w.dest);
                    if (!w.convert && w.packages.is_empty())
                        || w.targets.iter().any(|t| !t.path.starts_with(&prefix))
                    {
                        return Err(Error::validation(
                            "Package folder differs from this plan. Check the folder layout or rescan.",
                        ));
                    }
                }
            }
        }
        // A local GOD can use artwork only when the indexed RomM title has one record.
        let by_title=catalog.as_ref().map(|cat|cat.api_titles()).unwrap_or_default();
        for (entry, hit) in p.entries.iter_mut().zip(sources) {
            if let Some(w)=entry.work.as_ref().filter(|w|w.romm.as_ref().is_some_and(|s|s.download.versioned())){
                entry.retry_bytes=w.estimated_bytes;
            }
            entry.cover_rom=entry.title_id.as_ref().and_then(|t|by_title.get(t)).copied().flatten();
            if let Some(hit) = hit {
                entry.cover_rom=hit.source.item_id.parse().ok();
                entry.catalog_source = Some(hit.source);
                if let Some(name) = hit.name {
                    entry.name = name;
                }
            }
        }
        f.quit();
        Ok(p)
    })
    .await?;
    Ok((c, plan))
}

async fn send_plan(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Json(req): Json<SendReq>,
) -> ApiResult<Json<Value>> {
    let (_, plan) = plan_for(&st, id, &req).await?;
    Ok(Json(json!(plan)))
}

async fn send_start(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Json(req): Json<SendReq>,
) -> ApiResult<Json<Value>> {
    Ok(Json(json!({"job": start_send(&st, id, req).await?})))
}

/// Plan a send to the console again and, if it is sound, run it as a job. Returns the job's id.
pub(super) async fn start_send(st: &Arc<AppState>, id: u32, req: SendReq) -> ApiResult<u64> {
    // Planned again here, so what runs is what is checked now.
    let (c, plan) = plan_for(st, id, &req).await?;
    enqueue_send(st, req, c, plan)
}

fn upload_event(
    single_item: bool,
    item: String,
    sample: console::deployment::UploadSample<'_>,
    later: u64,
) -> crate::jobs::Event {
    let remaining = sample.item_bytes.saturating_sub(sample.item_done);
    let seconds =
        |bytes: u64| (sample.rate > 0.0).then(|| (bytes as f64 / sample.rate).ceil() as u64);
    let file_seconds = seconds(sample.file_bytes.saturating_sub(sample.file_done));
    let item_seconds = seconds(remaining);
    let batch_seconds = seconds(remaining.saturating_add(later));
    let duration = |value: Option<u64>| match value {
        Some(s) if s >= 3600 => format!("{}h {}m", s / 3600, s / 60 % 60),
        Some(s) if s >= 60 => format!("{}m {}s", s / 60, s % 60),
        Some(s) => format!("{s}s"),
        None => "estimating".to_string(),
    };
    crate::jobs::Event::Upload {
        msg: format!(
            "{item} · {} · file {} · batch upload {}",
            sample.file,
            duration(file_seconds),
            duration(batch_seconds)
        ),
        item,
        file: sample.file.into(),
        file_done: sample.file_done,
        file_bytes: sample.file_bytes,
        item_done: sample.item_done,
        item_bytes: sample.item_bytes,
        rate: sample.rate,
        attempt: sample.attempt,
        file_seconds,
        item_seconds,
        batch_seconds,
        single_item,
    }
}

fn transfer_resources(id: u32, plan: &send::Plan) -> Vec<String> {
    let mut resources = vec![format!("console:{id}")];
    resources.extend(
        plan.entries
            .iter()
            .filter_map(|e| e.work.as_ref())
            .map(|w| match &w.romm {
                Some(r) => format!("romm-file:{}", r.download.file),
                None => w.src.source_resource(&w.src_rel),
            }),
    );
    if plan
        .entries
        .iter()
        .any(|e| matches!(e.kind.as_str(), "zar" | "zip"))
    {
        resources.push("archive-staging".into())
    }
    resources
}

async fn control_transfer(
    State(st): S,
    UrlPath((id, action)): UrlPath<(u64, String)>,
) -> ApiResult<Json<Value>> {
    st.jobs.control(id, &action)?;
    Ok(Json(json!({"ok":true})))
}

async fn refresh_after_transfer(
    c: &Console,
    job: &Arc<crate::jobs::Job>,
    cache: &std::path::Path,
    index_root: &std::path::Path,
) -> bool {
    let (c3, index_root) = (c.clone(), index_root.to_path_buf());
    job.step("Updating the list of games on the console");
    let index_job = job.clone();
    let mut refreshed = false;
    match tokio::task::spawn_blocking(move || {
        let mut f = c3.connect()?;
        let never = || false;
        let quiet = |_: f32, _: &str| {};
        let g = console::scan_games(
            &mut f,
            &c3,
            &Ctl {
                cancelled: &never,
                progress: &quiet,
            },
        );
        let index = console::index::refresh(
            &mut f,
            &c3,
            &index_root,
            &Ctl {
                cancelled: &never,
                progress: &quiet,
            },
        );
        if let Err(ref e) = index {
            index_job.log(format!(
                "Deployment evidence remains saved locally; console index refresh failed: {e}"
            ));
        }
        f.quit();
        g.map(|games| (games, index.is_ok()))
    })
    .await
    {
        Ok(Ok((games, index_ok))) => {
            store_games(cache, &games);
            refreshed = index_ok;
        }
        Ok(Err(e)) => job.log(format!(
            "Console inventory refresh failed. Rescan to see current disc locations. {e}"
        )),
        Err(e) => job.log(format!(
            "Console scan worker failed. Rescan to see current disc locations. {e}"
        )),
    }
    refreshed
}

fn enqueue_send(
    st: &Arc<AppState>,
    req: SendReq,
    mut c: Console,
    plan: send::Plan,
) -> ApiResult<u64> {
    let id = c.id;
    if let Some(checksum) = req.checksum_readback {
        c.transfer.checksum_readback = checksum;
    }
    if req.source_ref.is_some() && plan.entries.len() != 1 {
        return Err(ApiError::bad(
            "Supply a source reference for one source item at a time",
        ));
    }
    let artwork = req.artwork;
    if artwork != artwork::Mode::Off
        && (!plan.actions.artwork || !plan.entries.iter().any(|e| e.cover_rom.is_some()))
    {
        return Err(ApiError::bad(
            "Check the Aurora folder and RomM title matches before sending artwork",
        ));
    }
    let action = req.after_copy;
    if !plan.actions.supports(action) {
        return Err(ApiError::bad(
            "Selected action is unavailable. Check Aurora’s folder and FTP capabilities.",
        ));
    }
    let source_ref = req.source_ref.clone();
    let manifest_dir = st.cfg.config_dir.join("deployments").join(id.to_string());
    let index_root = st.cfg.config_dir.clone();
    if !plan.ok {
        let mut why = plan.problems.clone();
        for e in &plan.entries {
            why.extend(e.problems.iter().map(|p| format!("{}: {p}", e.name)));
        }
        return Err(ApiError::new(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "PLAN_HAS_PROBLEMS",
            why.join("\n"),
            true,
        ));
    }
    let title = match plan.entries.as_slice() {
        [one] => format!("Send to {}: {}", c.name, one.name),
        many => format!(
            "Send to {}: {} games / {} source items",
            c.name,
            many.iter()
                .filter_map(|e| e.title_id.as_ref())
                .collect::<std::collections::HashSet<_>>()
                .len(),
            many.len()
        ),
    };
    let resources = transfer_resources(id, &plan);
    let job = st.jobs.create_queued("console", &title, resources);
    let job_id = job.id;
    let (repair, reuse) = (req.repair, req.reuse_checksums);
    let (overwrite, cache) = (req.replace || repair, games_cache(st, id));
    let db = st.db.clone();
    let threads = st.settings.get().convert_threads as usize;
    job.enable_transfer(true);
    let retain_god = req.retain_god;
    let mut recovery = recovery::Batch::new(req, &c, &plan);
    if let Err(e) = recovery.save(&db, job_id) {
        job.log(format!("Could not save transfer recovery details: {e}"));
    }
    st.jobs.spawn(job, move |job| async move {
        eprintln!("{}",json!({"event":"console_send_started","job":job_id,"console":id,"items":plan.entries.len(),"after_copy":action,"repair":repair,"reuse_checksums":reuse,"retain_god":retain_god,"full_readback":c.transfer.checksum_readback}));
        job.step("Rechecking free space before starting the queued transfer");
        let capacity_console = c.clone();
        let capacity_dest = plan.dest.clone();
        let capacity_work: Vec<_> = plan.entries.iter().filter_map(|e| e.work.clone()).collect();
        let (mut later, estimates) = tokio::task::spawn_blocking(move || {
            let mut ftp = capacity_console.connect()?;
            ftp.job_id=Some(job_id);
            ftp.repair=repair;
            let result = (|| {
                let mut bytes = 0u64;
                let mut estimates = Vec::with_capacity(capacity_work.len());
                for work in &capacity_work {
                    let estimate = if work.convert {
                        work.estimated_bytes
                    } else {
                        console::capacity::estimate(
                            &mut ftp,
                            &work.dest,
                            &console::deployment::selected_tree(
                                &work.src.tree(&work.src_rel)?,
                                &work.packages,
                            ),
                            overwrite,
                        )?
                    };
                    estimates.push(estimate);
                    bytes = bytes
                        .checked_add(estimate)
                        .ok_or_else(|| Error::validation("Transfer size overflow"))?;
                }
                console::capacity::require(&mut ftp, &capacity_dest, bytes)?;
                Ok::<_, Error>((bytes, estimates))
            })();
            ftp.quit();
            result
        })
        .await
        .map_err(|e| Error::backend(e.to_string()))??;
        let n = plan.entries.len();
        let mut failures = Vec::new();
        let mut done = 0;
        let mut changed = false;
        let mut estimates = estimates.into_iter();
        mark_stale(&cache);
        for (i, e) in plan.entries.iter().enumerate() {
            if job.is_cancelled() {
                return Ok(());
            }
            let Some(mut w) = e.work.clone() else {
                continue;
            };
            later = later.saturating_sub(estimates.next().unwrap_or_default());
            w.temp_root = Some(console::pipeline::temp_root(&index_root));
            let entry_label = if e.selected_discs.len() > 1 {
                format!(
                    "{} (discs {})",
                    e.name,
                    e.selected_discs
                        .iter()
                        .map(u8::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            } else if let Some(d) = e.disc {
                format!("{} (disc {d})", e.name)
            } else {
                e.name.clone()
            };
            eprintln!("{}",json!({"event":"console_item_started","job":job_id,"item":i+1,"total":n,"title_id":e.title_id,"disc":e.disc,"converting":e.converts_iso}));
            job.step(format!("{} of {n}: {entry_label}", i + 1));
            let (j, token, c2, label) = (
                job.clone(),
                job.cancel_token(),
                c.clone(),
                entry_label.clone(),
            );
            let manifests = manifest_dir.clone();
            let identity = e.catalog_source.clone().or_else(||source_ref.clone());
            let res = tokio::task::spawn_blocking(move || {
                let mut f = c2.connect()?;
                f.job_id = Some(job_id);
                f.manifest_dir = Some(manifests);
                f.repair=repair; f.reuse_checksums=reuse;
                f.source_ref = identity;
                f.transfer_job=Some(j.clone());f.retain_god=retain_god;
                let cancelled = || token.is_cancelled();
                let progress = |frac: f32, what: &str| {
                    j.progress((i as f32 + frac.clamp(0.0, 1.0)) / n as f32 * 97.0);
                    if !what.is_empty() && what != label {
                        let msg = format!("{} of {n}: {label}: {what}", i + 1);
                        if what.starts_with("Uploading ") {
                            j.activity(msg);
                        } else {
                            j.step(msg);
                        }
                    }
                };
                let r = console::pipeline::run(
                    &mut f,
                    &w,
                    overwrite,
                    &Ctl {
                        cancelled: &cancelled,
                        progress: &progress,
                    },
                    threads,
                    &|sample| {
                        j.push(upload_event(
                            n == 1,
                            format!("{} of {n} · {label}", i + 1),
                            sample,
                            later,
                        ))
                    },
                );
                f.quit();
                r
            })
            .await
            .map_err(|er| Error::backend(er.to_string()))?;
            match res {
                Ok((how, copied)) => {
                    eprintln!("{}",json!({"event":"console_item_completed","job":job_id,"item":i+1,"total":n,"title_id":e.title_id,"disc":e.disc,"changed":copied}));
                    changed |= copied;
                    recovery.items[i].state = "done".into();
                    done += 1;
                    job.log(format!("{entry_label}: {how}"));
                }
                Err(_) if job.is_cancelled() => return Ok(()),
                Err(er) => {
                    eprintln!("{}",json!({"event":"console_item_failed","job":job_id,"item":i+1,"error_code":er.to_box_error().error}));
                    recovery.items[i].state = "failed".into();
                    recovery.items[i].error = Some(er.to_string());
                    job.log(format!("{entry_label} failed: {er}"));
                    failures.push(format!("{entry_label}: {er}"));
                }
            }
            if let Err(e) = recovery.save(&db, job_id) {
                job.log(format!("Could not checkpoint transfer progress: {e}"));
            }
        }
        job.enable_transfer(false);
        let mut refreshed=refresh_after_transfer(&c,&job,&cache,&index_root).await;
        let mut dashboard="not requested";
        let mut outcome = "none";
        if action.eligible(done,n,changed,refreshed,job.is_cancelled()) {
            let token = job.cancel_token();
            let target=c.clone();
            match tokio::task::spawn_blocking(move || action.request(&target, || token.is_cancelled())).await {
                Ok(Ok(())) => { outcome="accepted"; job.log(format!("Console accepted {action:?}")); }
                result => {
                    outcome="unconfirmed";
                    job.log(format!("Warning: {action:?} was not confirmed. Check the console before taking any further action. No automatic retry. {result:?}"));
                }
            }
            job.step("Waiting for FTP after the dashboard action");
            mark_stale(&cache);
            dashboard=console::completion::wait_ready(&c,job.cancel_token(),Duration::from_secs(90)).await;
            refreshed=dashboard=="FTP ready" && refresh_after_transfer(&c,&job,&cache,&index_root).await;
            job.log(format!("Dashboard check · {dashboard}. Inventory refreshed · {refreshed}"));
        } else if action != console::completion::Action::None {
            outcome="skipped";
            job.log(format!("Skipped {action:?}. Requires a changed, successful batch and completed inventory refresh."));
        }
        let covers=if artwork!=artwork::Mode::Off && dashboard!="timeout" {
            artwork::sync(&job,&c,&index_root,artwork,recovery.selected()).await
        }else{vec![]};
        recovery.record_covers(&covers);
        if artwork!=artwork::Mode::Off && let Err(e)=recovery.save(&db,job_id){job.log(format!("Could not checkpoint artwork: {e}"));}
        eprintln!("{}",json!({"event":"console_send_finished","job":job_id,"done":done,"failed":failures.len(),"refreshed":refreshed,"action_result":outcome}));
        job.result(
            "console_send",
            json!({"done": done, "failed": failures.len(), "total": n, "after_copy":action, "action_result":outcome,"dashboard":dashboard,"refreshed":refreshed,"artwork":covers}),
        );
        if failures.is_empty() {
            Ok(())
        } else {
            Err(Error::backend(format!(
                "{} of {n} failed:\n{}",
                failures.len(),
                failures.join("\n")
            )))
        }
    });
    Ok(job_id)
}

// ── Fetching from the console ────────────────────────────────────────────────

#[derive(Deserialize)]
struct FetchReq {
    /// A file or folder on the console.
    path: String,
    library_id: i64,
    path_id: i64,
    /// Where inside that library folder to put it (default: its name).
    rel: Option<String>,
}

/// Copy a folder or file from the console into a library folder on this server.
async fn fetch(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Json(req): Json<FetchReq>,
) -> ApiResult<Json<Value>> {
    let c = st.consoles.get(id)?;
    let path = valid_target(&req.path)?;
    let (lib, pid) = (req.library_id, req.path_id);
    let lp = st
        .db
        .run(move |conn| library::get_path(conn, lib, pid))
        .await?;
    if lp.is_remote() {
        return Err(ApiError::bad(
            "Fetching straight into a drive on another computer isn't supported: choose a folder on this server, then send it on",
        ));
    }
    if !lp.writable {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "READ_ONLY",
            "That library folder is read-only. Turn on Writable for it first.",
            true,
        ));
    }
    let rel = req
        .rel
        .clone()
        .filter(|r| !r.trim().is_empty())
        .unwrap_or_else(|| ftp::file_name(&path).to_string());
    crate::fsops::join_rel(std::path::Path::new("/"), &rel)?;
    let job = st.jobs.create_queued(
        "console",
        &format!("Copy {} from {}", ftp::file_name(&path), c.name),
        vec![format!("console:{id}"), format!("dest:{pid}")],
    );
    let job_id = job.id;
    let db = st.db.clone();
    st.jobs.spawn(job, move |job| async move {
        let (j, token) = (job.clone(), job.cancel_token());
        let (p2, root, r2) = (
            path.clone(),
            std::path::PathBuf::from(&lp.path),
            rel.clone(),
        );
        let sent = tokio::task::spawn_blocking(move || {
            let mut f = c.connect()?;
            let cancelled = || token.is_cancelled();
            let progress = |frac: f32, what: &str| {
                j.progress(frac * 95.0);
                if !what.is_empty() {
                    j.step(format!("Copying {what}"));
                }
            };
            let r = console::fetch_tree(
                &mut f,
                &p2,
                &root,
                &r2,
                &Ctl {
                    cancelled: &cancelled,
                    progress: &progress,
                },
            );
            f.quit();
            r
        })
        .await
        .map_err(|e| Error::backend(e.to_string()))??;
        job.log(format!(
            "{} file(s) copied, {} already there",
            sent.files, sent.skipped
        ));
        if let Ok(lib) = db.run(move |c| library::get_library(c, lib)).await {
            job.step("Updating the library");
            library::scan::scan_library(db.clone(), job.clone(), lib).await?;
        }
        Ok(())
    });
    Ok(Json(json!({"job": job_id})))
}

// ── Mock mode ────────────────────────────────────────────────────────────────

/// With `--mock`: start a pretend Aurora on a sample folder and add it as a console.
pub fn start_mock(st: &AppState) -> Result<(), Error> {
    let root = st.cfg.config_dir.join("mock-console");
    console::seed_mock(&root)?;
    let srv = fake::start(&root, "xbox", "xbox")?;
    let port = srv.addr.port();
    let existing = st
        .consoles
        .all()
        .into_iter()
        .find(|c| c.name == "Mock Xbox 360");
    st.consoles.put(Console {
        id: existing.map(|c| c.id).unwrap_or(0),
        name: "Mock Xbox 360".into(),
        host: "127.0.0.1".into(),
        port,
        ..Default::default()
    })?;
    Ok(())
}

/// Exercise every operation RustyBox needs on the console, in a throwaway folder it cleans up.
async fn selftest(State(st): S, UrlPath(id): UrlPath<u32>) -> ApiResult<Json<Value>> {
    let c = st.consoles.get(id)?;
    let job = st.jobs.create_queued(
        "console",
        &format!("Self-test of {}", c.name),
        vec![format!("console:{id}")],
    );
    let job_id = job.id;
    let root = st.cfg.config_dir.clone();
    st.jobs.spawn(job, move |job| async move {
        job.step("Testing the connection and every file operation");
        let token = job.cancel_token();
        let steps = tokio::task::spawn_blocking(move || -> Result<Vec<console::TestStep>, Error> {
            let mut steps = console::selftest(&c);
            console::index::record_selftest(&root, c.id, &steps)?;
            let result = c.connect().and_then(|mut ftp| {
                let result = console::index::refresh(&mut ftp, &c, &root, &Ctl {cancelled:&||token.is_cancelled(),progress:&|_,_|{}});
                ftp.quit();
                result
            });
            steps.push(console::TestStep {name:"Save capability and deployment index".into(),required:false,ms:0,ok:result.is_ok(),detail:match result {Ok(i)=>format!("{}; {} deployment records, {} file checks",console::index::remote_path(&c),i.deployments.len(),i.confirmations.len()),Err(e)=>e.to_string()}});
            console::index::record_selftest(&root,c.id,&steps)?;
            Ok(steps)
        })
            .await
            .map_err(|e| Error::backend(e.to_string()))??;
        let bad = steps.iter().filter(|s| s.required && !s.ok).count();
        for s in &steps {
            job.log(format!(
                "{} {} ({} ms): {}",
                if s.ok { "✓" } else if !s.required { "optional" } else { "✗" },
                s.name,
                s.ms,
                s.detail
            ));
        }
        job.result("selftest", json!({"steps": steps, "failed": bad, "optional_failed": steps.iter().filter(|s| !s.required && !s.ok).count()}));
        if bad == 0 {
            Ok(())
        } else {
            Err(Error::backend(format!(
                "{bad} of {} checks failed. The log shows which, and what the console said.",
                steps.len()
            )))
        }
    });
    Ok(Json(json!({"job": job_id})))
}

#[cfg(test)]
mod eta_tests {
    use super::*;
    #[test]
    fn upload_estimates_use_remaining_bytes_and_wait_for_a_rate() {
        let sample = |rate| console::deployment::UploadSample {
            file: "Data0002",
            file_done: 90,
            file_bytes: 100,
            item_done: 290,
            item_bytes: 400,
            rate,
            attempt: 2,
        };
        let eta = |rate| {
            serde_json::to_value(upload_event(false, "disc".into(), sample(rate), 600)).unwrap()
        };
        let e = eta(20.0);
        assert_eq!(e["file_seconds"], 1);
        assert_eq!(e["item_seconds"], 6);
        assert_eq!(e["batch_seconds"], 36);
        assert!(eta(0.0)["batch_seconds"].is_null());
    }
}
