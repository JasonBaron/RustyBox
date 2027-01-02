//! Read-only discovery and reviewed package installs. Never execute package code.
use super::{ApiError, ApiResult, AppState, S};
use crate::{
    console::{
        Console,
        ftp::{self, Ftp, ftp_path},
        paths,
    },
    error::Error,
    fsops,
    jobs::Job,
};
use axum::{
    Json, Router,
    extract::{Query, State},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path, sync::Arc};

mod artwork;
mod catalog;
pub(super) use catalog::{aurora, newer};
mod install;
mod package;
mod roms;
use catalog::{Catalog, Item};
const LIMIT: usize = 128 * 1024 * 1024;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/homebrew/artwork",
            axum::routing::post(artwork::start)
                .layer(axum::extract::DefaultBodyLimit::max(artwork::MAX_IMAGE)),
        )
        .route("/api/homebrew/romm", get(roms::browse))
        .route("/api/homebrew", get(list).post(start))
        .route(
            "/api/homebrew/import",
            axum::routing::post(upload).layer(axum::extract::DefaultBodyLimit::max(LIMIT)),
        )
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn title_id(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn relative(s: &str) -> Result<(), Error> {
    if s.is_empty()
        || s.contains('\\')
        || s.split('/')
            .any(|p| p.is_empty() || p == ".." || p == "." || p.trim() != p)
    {
        return Err(Error::validation("Invalid package path"));
    }
    paths::validate(&format!("/Hdd1/{s}"))
}
fn check(job: &Job) -> Result<(), Error> {
    if job.is_cancelled() {
        Err(Error::backend("Cancelled"))
    } else {
        Ok(())
    }
}
fn save(path: &Path, v: &impl Serialize) -> Result<(), Error> {
    fsops::write_private(path, &serde_json::to_vec(v)?)
}
fn load<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T, Error> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}
fn local_bytes(path: &Path, limit: usize) -> Result<Vec<u8>, Error> {
    let m = path.symlink_metadata()?;
    if !m.is_file() || m.len() == 0 || m.len() > limit as u64 {
        return Err(Error::validation(
            "Only regular nonempty package files within the size limit are accepted",
        ));
    }
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let mut b = vec![];
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut b)?;
    if b.len() != m.len() as usize {
        return Err(Error::conflict("File changed while reading"));
    }
    Ok(b)
}
#[derive(Default, Serialize, Deserialize)]
struct Inventory {
    scanned: u64,
    paths: BTreeMap<String, String>,
    #[serde(default)]
    hashes: BTreeMap<String, String>,
    #[serde(default)]
    versions: BTreeMap<String, String>,
}
#[derive(Serialize, Deserialize)]
struct Receipt {
    version: String,
    digest: String,
    target: String,
    when: u64,
    source: String,
}
type Receipts = BTreeMap<String, Receipt>;
pub(super) fn identity(c: &Console) -> String {
    sha(format!("{}:{}:{}:{}", c.id, c.host, c.port, c.aurora_path).as_bytes())
}

fn scan(ftp: &mut Ftp, c: &Console, job: &Job) -> Result<Inventory, Error> {
    let mut roots = vec![];
    for root in [
        "Apps",
        "Homebrew",
        "Emulators",
        "Ports",
        "Mods",
        "Dashboards",
        "Tools",
        "Trainers",
        "Plugins",
        "Arisen Studio/Mods",
        "Arisen Studio/Homebrew",
    ] {
        roots.push(format!("/Hdd1/{root}"));
    }
    if let Ok(a) = catalog::aurora(c) {
        for sub in [
            "Plugins",
            "Skins",
            "User/Trainers",
            "User/Scripts/Utility",
            "User/Scripts/Content/Filters",
            "User/Scripts/Content/Sorts",
            "User/Scripts/Content/Subtitles",
        ] {
            roots.push(format!("{a}/{sub}"))
        }
    }
    let mut paths = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    let mut versions = BTreeMap::new();
    for path in roots {
        check(job)?;
        job.activity(format!("Checking {path}"));
        let entries = match ftp.list(&path) {
            Ok(entries) => entries,
            Err(Error::NotFound(_)) => continue,
            Err(e) => return Err(e),
        };
        for entry in entries {
            if relative(&entry.name).is_err() || entry.name.contains('/') {
                continue;
            }
            check(job)?;
            let dest = format!("{path}/{}", entry.name);
            let evidence = if entry.is_dir
                && (dest.eq_ignore_ascii_case(catalog::INSTALLED_MANAGER)
                    || dest.eq_ignore_ascii_case(catalog::STAGED_MANAGER))
            {
                let installed = dest.eq_ignore_ascii_case(catalog::INSTALLED_MANAGER);
                let name = if installed {
                    "default.xex"
                } else {
                    "AnyLink360_Manager.xex"
                };
                if !ftp
                    .stat(&format!("{dest}/{name}"))?
                    .is_some_and(|e| !e.is_dir && e.size > 0)
                {
                    continue;
                }
                name.into()
            } else if entry.is_dir && path.ends_with("/Utility") {
                let main = format!("{dest}/Main.lua");
                match ftp.stat(&main)? {
                    Some(e) if !e.is_dir && e.size > 0 && e.size < 1024 * 1024 => {
                        let b = ftp.read(&main, 0, e.size + 1)?;
                        hashes.insert(dest.to_ascii_lowercase(), catalog::lua_hash(&b));
                        let text = String::from_utf8_lossy(&b);
                        versions.insert(
                            dest.to_ascii_lowercase(),
                            catalog::lua_field(&text, "scriptVersion").to_owned(),
                        );
                        format!(
                            "Main.lua · {} · SHA-256 {}",
                            catalog::lua_field(&text, "scriptVersion"),
                            &sha(&b)[..12]
                        )
                    }
                    _ => "Folder without Main.lua".into(),
                }
            } else if !entry.is_dir
                && path.contains("/User/Scripts/Content/")
                && dest.to_ascii_lowercase().ends_with(".lua")
                && entry.size > 0
                && entry.size <= 1024 * 1024
            {
                let bytes = ftp.read(&dest, 0, entry.size + 1)?;
                hashes.insert(dest.to_ascii_lowercase(), catalog::lua_hash(&bytes));
                format!("SHA-256 {}", &sha(&bytes)[..12])
            } else if entry.is_dir {
                "Folder present".into()
            } else {
                format!("{} bytes", entry.size)
            };
            paths.insert(dest, evidence);
        }
    }
    job.step(format!(
        "Found {} files and folders across package locations",
        paths.len()
    ));
    Ok(Inventory {
        paths,
        hashes,
        versions,
        scanned: now(),
    })
}
#[derive(Deserialize)]
struct Scope {
    console_id: Option<u32>,
}
async fn list(State(st): S, Query(q): Query<Scope>) -> ApiResult<Json<Value>> {
    let console = q.console_id.map(|id| st.consoles.get(id)).transpose()?;
    let root = st.cfg.config_dir.join("homebrew");
    let result = tokio::task::spawn_blocking(move || listing(&root, console.as_ref()))
        .await
        .map_err(|_| ApiError::bad("Catalog interrupted"))??;
    Ok(Json(result))
}
fn listing(root: &Path, console: Option<&Console>) -> Result<Value, Error> {
    let mut cat: Catalog = load(&root.join("catalog.json"))?;
    catalog::extras(&mut cat);
    let (inv, receipts) = if let Some(c) = &console {
        let key = identity(c);
        (
            load::<Inventory>(&root.join(format!("{key}.json")))?,
            load::<Receipts>(&root.join(format!("installed-{key}.json")))?,
        )
    } else {
        (Inventory::default(), Receipts::new())
    };
    let emulators: Vec<_> = inv
        .paths
        .iter()
        .filter_map(|(p, e)| {
            p.strip_prefix("/Hdd1/Emulators/").filter(|name| {
                !name.contains('/') && (e == "Folder present" || e == "Reviewed by RustyBox")
            })
        })
        .collect();
    let series: Vec<_> = inv
        .paths
        .keys()
        .filter(|p| {
            catalog::SERIES_PATHS
                .iter()
                .any(|v| v.eq_ignore_ascii_case(p))
        })
        .map(String::as_str)
        .collect();
    let target_for = |i: &Item, c: &Console| {
        if i.manager()
            && inv.paths.iter().any(|(p, e)| {
                p.eq_ignore_ascii_case(catalog::INSTALLED_MANAGER) && e == "default.xex"
            })
        {
            Ok(catalog::INSTALLED_MANAGER.into())
        } else if i.series() {
            catalog::series_path(&series)
        } else {
            i.target(c)
        }
    };
    let mut rows = vec![];
    let mut other = inv.paths.clone();
    let mut counts = BTreeMap::new();
    for i in &cat.items {
        if let Some(c) = &console
            && let Ok(t) = target_for(i, c)
        {
            *counts.entry(t.to_lowercase()).or_insert(0) += 1
        }
    }
    for i in cat.items {
        let target = console.as_ref().map(|c| target_for(&i, c)).transpose();
        let mut problem = target
            .as_ref()
            .err()
            .map(ToString::to_string)
            .unwrap_or_else(|| i.blocked.clone());
        let dest = target.ok().flatten().unwrap_or_default();
        let found = inv
            .paths
            .iter()
            .find(|(p, _)| p.eq_ignore_ascii_case(&dest));
        if let Some((p, _)) = found {
            other.remove(p);
        }
        let receipt = receipts.get(&i.id);
        let shared = counts
            .get(&dest.to_lowercase())
            .copied()
            .unwrap_or_default()
            > 1;
        let newer = inv
            .versions
            .get(&dest.to_ascii_lowercase())
            .is_some_and(|v| catalog::newer(v, &i.version));
        let state = if i.manager() && dest == catalog::INSTALLED_MANAGER {
            problem = "Follow the AnyLink360 upgrade guide for the installed version".into();
            "Detected"
        } else if i.manager() && found.is_some() {
            "Staged"
        } else if newer {
            "Newer installed"
        } else if !problem.is_empty() {
            "Manual"
        } else if found.is_none() {
            if inv.scanned == 0 {
                "Not scanned"
            } else {
                "Missing"
            }
        } else if i.unity() && !i.main_hash.is_empty() {
            match inv.hashes.get(&dest.to_ascii_lowercase()) {
                Some(h) if h == &i.main_hash => "Script matches",
                Some(_) => "Script differs",
                None => "Check files",
            }
        } else if let Some(r) = receipt {
            if !i.version.is_empty() && !r.version.is_empty() && i.version != r.version {
                "Version changed"
            } else {
                "Installed"
            }
        } else if shared {
            "Check variant"
        } else {
            "Detected"
        };
        let local = if i.source == "Local package" {
            true
        } else {
            !i.unity()
                && !i.filename().is_empty()
                && root.join("import").join(i.filename()).is_file()
        };
        rows.push(json!({
                "id":i.id, "category":i.category, "source":i.source,
                "title":i.title, "version":i.version,"description":i.description,
                "problem":problem, "filename":if i.unity(){""}else{i.filename()},
                "url":if (i.manager() && i.source!="Local package") || i.bundled_series() || i.omni() || i.url.starts_with("https://consolemods.org/wiki/images/"){i.url.as_str()}else{""},
                "local":local, "target":dest, "state":state, "receipt":receipt,
                "evidence":found.map(|(_,v)|v), "shared":shared
            }));
    }
    Ok(
        json!({"applications":artwork::applications(&inv),"emulators":emulators,"items":rows,"notices":cat.notices,"refreshed":cat.refreshed,"scanned":inv.scanned,"other":other}),
    )
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Refresh,
    Scan,
    Review,
    Apply,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: Action,
    console_id: Option<u32>,
    item: Option<String>,
    revision: Option<String>,
    roms: Option<roms::Batch>,
}

async fn start(State(st): S, Json(req): Json<Request>) -> ApiResult<Json<Value>> {
    let mut resources = vec!["homebrew".to_string()];
    let c = if matches!(req.action, Action::Refresh) {
        None
    } else {
        let id = req
            .console_id
            .ok_or_else(|| ApiError::bad("Select a console"))?;
        resources.push(format!("console:{id}"));
        Some(st.consoles.get(id)?)
    };
    let dir = st.cfg.config_dir.join("homebrew");
    if req.roms.is_some() && !matches!(req.action, Action::Apply | Action::Review) {
        return Err(ApiError::bad("Review or apply a ROM batch"));
    }
    let title = match req.action {
        Action::Review if req.roms.is_some() => "Review RomM emulator games",
        Action::Apply if req.roms.is_some() => "Copy RomM emulator games",
        Action::Refresh => "Refresh homebrew catalogs",
        Action::Scan => "Scan installed homebrew",
        Action::Review => "Review homebrew files",
        Action::Apply => "Install reviewed homebrew files",
    };
    if matches!(req.action, Action::Apply) && req.revision.as_ref().is_none_or(|r| r.len() != 64) {
        return Err(ApiError::bad("Review changes before installing"));
    }
    let job = st
        .jobs
        .create("console", title, resources)
        .map_err(|j| ApiError::busy(&j))?;
    let id = job.id;
    st.jobs.spawn(job, move |job| async move {
        tokio::task::spawn_blocking(move || run(&dir, c, req, &job))
            .await
            .map_err(|_| Error::backend("Homebrew operation interrupted"))?
    });
    Ok(Json(json!({"job":id})))
}
fn run(root: &Path, c: Option<Console>, req: Request, job: &Job) -> Result<(), Error> {
    let import = root.join("import");
    fs::create_dir_all(&import)?;
    if import.is_symlink() {
        return Err(Error::validation("Use a real import directory"));
    }
    let Some(c) = c else {
        return catalog::refresh(root, job);
    };
    let key = identity(&c);
    let inventory = root.join(format!("{key}.json"));
    if matches!(req.action, Action::Scan) {
        let mut ftp = c.connect()?;
        let snapshot = scan(&mut ftp, &c, job)?;
        ftp.quit();
        return save(&inventory, &snapshot);
    }
    let review = matches!(req.action, Action::Review);
    if let Some(batch) = req.roms {
        return roms::run(
            root,
            &c,
            batch,
            if review { None } else { req.revision },
            job,
        );
    }
    let mut catalog: Catalog = load(&root.join("catalog.json"))?;
    catalog::extras(&mut catalog);
    let item = catalog
        .items
        .into_iter()
        .find(|i| Some(&i.id) == req.item.as_ref())
        .ok_or_else(|| Error::validation("Select a catalog entry"))?;
    item.target(&c)?;
    job.step(format!("Checking {} on {}", item.title, c.name));
    let (bytes, source) = catalog::package(root, &item, review)?;
    let digest = sha(&bytes);
    let files = package::unpack(root, &item, &bytes)?;
    drop(bytes);
    check(job)?;
    let mut ftp = c.connect()?;
    let plan = install::plan(&mut ftp, &c, &item, &files, source, digest, job)?;
    if review {
        job.step(format!(
            "{} · {} files reviewed, {} replacements",
            item.title,
            files.len(),
            plan.replacements
        ));
        job.result("homebrew_review", json!(plan));
    } else {
        if req.revision.as_deref() != Some(&plan.revision) {
            return Err(Error::conflict(
                "Package, console or installed files changed. Review again.",
            ));
        }
        let records = root.join(format!("installed-{key}.json"));
        let mut receipts: Receipts = load(&records)?;
        receipts.retain(|_, r| !r.target.eq_ignore_ascii_case(&plan.destination));
        receipts.insert(
            item.id.clone(),
            Receipt {
                target: plan.destination.clone(),
                version: if plan.source == "Local file" {
                    String::new()
                } else {
                    item.version.clone()
                },
                digest: plan.digest.clone(),
                source: plan.source.clone(),
                when: now(),
            },
        );
        install::apply(&mut ftp, &plan, &files, job, || save(&records, &receipts))?;
        let mut snapshot: Inventory = load(&inventory).unwrap_or_default();
        snapshot
            .paths
            .insert(plan.destination.clone(), "Reviewed by RustyBox".into());
        if item.category == "Utility" {
            snapshot
                .versions
                .remove(&plan.destination.to_ascii_lowercase());
            snapshot
                .hashes
                .remove(&plan.destination.to_ascii_lowercase());
        }
        if item.unity() {
            snapshot
                .versions
                .insert(plan.destination.to_ascii_lowercase(), item.version.clone());
            snapshot
                .hashes
                .insert(plan.destination.to_ascii_lowercase(), item.main_hash);
        }
        if save(&inventory, &snapshot).is_err() {
            job.log("Rescan installed files to update the list")
        }
        job.step(format!(
            "{} · {} files written · {} settings preserved",
            item.title,
            plan.changes
                .iter()
                .filter(|v| matches!(v.action, "Add" | "Replace"))
                .count(),
            plan.changes
                .iter()
                .filter(|v| v.action == "Preserve")
                .count()
        ));
    }
    ftp.quit();
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    category: String,
    name: String,
    replace: Option<bool>,
}

// Imports are data, never a path or URL supplied by a browser. Use an explicit
// binary content type so a cross-site HTML form cannot stage a package.
async fn upload(
    State(st): S,
    Query(q): Query<Import>,
    headers: axum::http::HeaderMap,
    bytes: axum::body::Bytes,
) -> ApiResult<Json<Value>> {
    if headers.get("content-type").and_then(|h| h.to_str().ok()) != Some("application/octet-stream")
        || q.name.contains(['/', '\\'])
        || q.name.trim() != q.name
        || q.name.len() > 160
    {
        return Err(ApiError::bad("Invalid import name or content type"));
    }
    let root = st.cfg.config_dir.join("homebrew/import");
    let file = match q.category.as_str() {
        "Menu" => {
            let menu = q
                .name
                .strip_prefix("ConsoleModsRepo_")
                .and_then(|s| s.strip_suffix(".ini"))
                .filter(|s| {
                    matches!(
                        *s,
                        "Apps"
                            | "Dashboards"
                            | "Emulators"
                            | "Homebrew"
                            | "Other"
                            | "LIVE"
                            | "Scripts"
                    )
                })
                .ok_or_else(|| ApiError::bad("Choose a ConsoleModsRepo_<menu>.ini file"))?;
            if bytes.len() > 1024 * 1024 {
                return Err(ApiError::bad("Menu exceeds 1 MiB"));
            }
            catalog::parse(menu, "Local INI", &bytes)?;
            root.join(q.name)
        }
        "Skins" => {
            relative(&q.name)?;
            if !q.name.to_ascii_lowercase().ends_with(".xzp")
                || q.name.eq_ignore_ascii_case("Default.xzp")
                || !bytes.starts_with(b"XUIZ")
                || bytes.len() < 8
            {
                return Err(ApiError::bad(
                    "Choose a custom XUIZ .xzp skin. Default.xzp is protected.",
                ));
            }
            root.join("Skins").join(q.name)
        }
        category => {
            if category == "Trainers" && !title_id(q.name.rsplit_once('.').map_or("", |(s, _)| s)) {
                return Err(ApiError::bad(
                    "Name trainer archives using the eight-digit title ID, such as 545407F2.7z",
                ));
            }
            let lower = q.name.to_ascii_lowercase();
            let manager = category == "Apps"
                && lower == "anylink360_manager.xex"
                && bytes.starts_with(b"XEX2")
                && bytes.len() >= 24;
            let zip = catalog::accepts_zip(category)
                && lower.ends_with(".zip")
                && bytes.starts_with(b"PK\x03\x04");
            if !(manager
                || zip
                || (bytes.starts_with(b"7z\xbc\xaf\x27\x1c") && lower.ends_with(".7z")))
            {
                return Err(ApiError::bad(
                    "Choose a supported package and matching file type",
                ));
            }
            if category == "Catalog" {
                let cat: Catalog = load(&st.cfg.config_dir.join("homebrew/catalog.json"))?;
                if !cat.items.iter().any(|i| {
                    !i.unity()
                        && i.source != "Local package"
                        && i.blocked.is_empty()
                        && i.filename() == q.name
                }) {
                    return Err(ApiError::bad(
                        "Filename does not match a supported catalog download. Choose an install category instead.",
                    ));
                }
                root.join(q.name)
            } else {
                if !matches!(
                    category,
                    "Apps"
                        | "Dashboards"
                        | "Emulators"
                        | "Homebrew"
                        | "Ports"
                        | "Plugins"
                        | "Utility"
                        | "Mods"
                        | "Trainers"
                ) {
                    return Err(ApiError::bad("Unknown package type"));
                }
                relative(q.name.rsplit_once('.').unwrap().0)?;
                root.join(category).join(q.name)
            }
        }
    };
    let j = st
        .jobs
        .create("console", "Import homebrew file", vec!["homebrew".into()])
        .map_err(|j| ApiError::busy(&j))?;
    let id = j.id;
    st.jobs.spawn(j, move |job| async move {
        tokio::task::spawn_blocking(move || {
            let parent = file.parent().unwrap();
            if root.is_symlink() || parent.is_symlink() {
                return Err(Error::validation("Linked imports are unsupported"));
            }
            fs::create_dir_all(parent)?;
            if file.exists() && !q.replace.unwrap_or(false) {
                return Err(Error::conflict(
                    "File already cached. Select Replace cached file to update it.",
                ));
            }
            check(&job)?;
            job.log(format!("Local SHA-256 · {}", sha(&bytes)));
            fsops::write_private(&file, &bytes)?;
            if !matches!(q.category.as_str(), "Catalog" | "Menu") {
                let path = root.parent().unwrap().join("catalog.json");
                let mut cat: Catalog = load(&path)?;
                catalog::imports(root.parent().unwrap(), &mut cat)?;
                save(&path, &cat)?;
                job.step("Imported package. Review the destination in Homebrew.");
            } else {
                job.step("Saved to the import folder. Refresh catalogs to discover new entries.");
            }
            Ok(())
        })
        .await
        .map_err(|_| Error::backend("Import interrupted"))?
    });
    Ok(Json(json!({"job":id})))
}

#[cfg(test)]
mod tests;
