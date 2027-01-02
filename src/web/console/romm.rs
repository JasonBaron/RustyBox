//! Read-only RomM 5 catalog for API and mounted sources. A catalog path is
//! only a lookup key. It never becomes a source path for filesystem operations.
use super::*;
use console::deployment::SourceRef;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};

static REFRESH: Mutex<()> = Mutex::new(());
const LIMIT: u64 = 16 * 1024 * 1024;
const CACHE: &str = "romm-catalog.json";

use crate::romm::{Config, Download};
mod api;
pub(super) mod upload;
pub(super) use api::{API_LIBRARY, cover, fetch_cover};
use api::{Details, scan};
#[derive(Deserialize)]
struct Platform {
    id: u64,
    fs_slug: String,
    slug: Option<String>,
}
#[derive(Deserialize)]
struct Page {
    items: Vec<Rom>,
    total: usize,
}
#[derive(Deserialize)]
struct Rom {
    id: u64,
    platform_id: u64,
    name: Option<String>,
    full_path: String,
    fs_size_bytes: u64,
    missing_from_fs: bool,
    files: Vec<File>,
    #[serde(flatten)]
    details: Details,
}
#[derive(Deserialize)]
struct File {
    id: u64,
    rom_id: u64,
    full_path: String,
    file_size_bytes: u64,
    last_modified: Option<String>,
    sha1_hash: Option<String>,
    sha256_hash: Option<String>,
    category: Option<String>,
    missing_from_fs: bool,
}
#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Match {
    pub name: Option<String>,
    pub source: SourceRef,
    bytes: u64,
    #[serde(default)]
    remote: Option<Download>,
    #[serde(default)]
    discs: Vec<crate::archive::Disc>,
    #[serde(default)]
    unavailable: bool,
}
#[derive(Serialize, Deserialize, Default)]
pub(in crate::web) struct Catalog {
    #[serde(default)]
    api: bool,
    #[serde(default)]
    platform: u64,
    #[serde(default)]
    details: HashMap<u64, Details>,
    key: String,
    root: PathBuf,
    synced: u64,
    roms: usize,
    entries: HashMap<String, Option<Match>>,
    #[serde(default)]
    mount: Option<Mount>,
}
/// A bounded metadata-only inventory on explicit refresh. Never extract archives,
/// follow symlinks, or open anything named by an API response.
#[derive(Default, Serialize, Deserialize)]
struct Mount {
    iso: usize,
    zar: usize,
    zip: usize,
    partial: bool,
}
impl Mount {
    fn inspect(root: &Path) -> Self {
        let mut result = Self::default();
        let mut todo = vec![root.to_owned()];
        let mut budget = 50000;
        let start = std::time::Instant::now();
        while let Some(dir) = todo.pop() {
            let Ok(entries) = dir.read_dir() else {
                result.partial = true;
                continue;
            };
            for entry in entries {
                if budget == 0 || start.elapsed().as_secs() >= 10 {
                    result.partial = true;
                    return result;
                }
                budget -= 1;
                let Ok(entry) = entry else {
                    result.partial = true;
                    continue;
                };
                let Ok(kind) = entry.file_type() else {
                    result.partial = true;
                    continue;
                };
                if kind.is_dir() {
                    todo.push(entry.path());
                    continue;
                }
                if !kind.is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if crate::library::disc_image_name(&name) {
                    result.iso += 1;
                } else if name.ends_with(".zar") {
                    result.zar += 1;
                } else if name.ends_with(".zip") {
                    result.zip += 1;
                }
            }
        }
        result
    }
}

impl Catalog {
    // Hide rows left behind by the automatic shared-drive scanner in
    // combined views. Explicit local libraries remain available.
    pub(in crate::web) fn supersedes(&self, lib: &str, label: &str, writable: bool) -> bool {
        self.api && !writable && lib == "RomM Xbox 360 archives" && label == "RomM"
    }
    pub fn covered_by(&self, paths: &[PathBuf]) -> bool {
        paths
            .iter()
            .any(|p| self.root.starts_with(p) || p.starts_with(&self.root))
    }

    fn add(&mut self, rom: &Rom, slug: &str) {
        if rom.missing_from_fs {
            return;
        }
        let prefix = format!("roms/{slug}/");
        let Some(base) = rom.full_path.strip_prefix(&prefix) else {
            return;
        };
        if !safe(base) {
            return;
        }
        self.details.insert(rom.id, rom.details.clone());
        let mut insert = |path: &str, bytes: u64, file: Option<&File>| {
            let id = file.map(|f| f.id);
            if bytes == 0
                || !safe(path)
                || (!crate::library::disc_image_name(path)
                    && crate::archive::kind(path).is_none()
                    && id.is_some())
            {
                return;
            }
            let hit = Match {
                name: rom
                    .name
                    .as_ref()
                    .filter(|s| !s.trim().is_empty() && s.len() <= 512)
                    .cloned(),
                source: SourceRef {
                    provider: "romm".into(),
                    item_id: rom.id.to_string(),
                    file_id: id.map(|v| v.to_string()),
                },
                bytes,
                discs: vec![],
                unavailable: false,
                remote: file.filter(|_| self.api).map(|f| Download {
                    rom: rom.id,
                    file: f.id,
                    platform: rom.platform_id,
                    path: f.full_path.clone(),
                    bytes,
                    modified: f.last_modified.clone(),
                    sha1: f.sha1_hash.clone().filter(|s| !s.is_empty()),
                    sha256: f.sha256_hash.clone().filter(|s| !s.is_empty()),
                }),
            };
            self.entries
                .entry(path.into())
                .and_modify(|prev| *prev = None)
                .or_insert(Some(hit));
        };
        if (!crate::library::disc_image_name(base) && crate::archive::kind(base).is_none())
            || rom.files.is_empty()
        {
            insert(base, rom.fs_size_bytes, None);
        }
        for file in &rom.files {
            if file.missing_from_fs
                || file.rom_id != rom.id
                || file.category.as_deref().is_some_and(|s| s != "game")
                || file.file_size_bytes > 64 * 1024 * 1024 * 1024
            {
                continue;
            }
            let Some(path) = file.full_path.strip_prefix(&prefix) else {
                continue;
            };
            if path == base || path.strip_prefix(base).is_some_and(|s| s.starts_with('/')) {
                insert(path, file.file_size_bytes, Some(file));
            }
        }
    }
    fn fetch(config: &Config) -> Result<Self, Error> {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(20))
            .build();
        let platforms: Vec<Platform> = config.get(&agent, "platforms")?;
        let found: Vec<_> = platforms
            .iter()
            .filter(|p| {
                p.fs_slug.eq_ignore_ascii_case("xbox360") || p.slug.as_deref() == Some("xbox360")
            })
            .collect();
        let [platform] = found.as_slice() else {
            return Err(Error::validation(
                "Expected one visible Xbox 360 platform in RomM",
            ));
        };
        let mut catalog = Catalog {
            key: config.key(),
            api: config.api,
            platform: platform.id,
            root: config.root.clone(),
            ..Default::default()
        };
        let mut ids = HashSet::new();
        let mut total = None;
        let start = std::time::Instant::now();
        loop {
            let page:Page=config.get(&agent,&format!("roms?platform_ids={}&limit=50&offset={}&with_files=true&with_total=true&with_provider_metadata=false&with_char_index=false&with_rom_id_index=false",platform.id,ids.len()))?;
            if page.total > 20000
                || total.is_some_and(|v| v != page.total)
                || page.items.len() + ids.len() > page.total
                || (page.items.is_empty() && ids.len() < page.total)
                || start.elapsed().as_secs() > 120
            {
                return Err(Error::backend(
                    "Incomplete or oversized RomM catalog. Previous snapshot retained.",
                ));
            }
            total = Some(page.total);
            for rom in page.items {
                if rom.platform_id != platform.id || !ids.insert(rom.id) {
                    return Err(Error::backend(
                        "RomM returned an unexpected platform or duplicate ROM. Refresh again.",
                    ));
                }
                catalog.add(&rom, &platform.fs_slug);
                if catalog.entries.len() > 30000 {
                    return Err(Error::backend("RomM catalog has too many files"));
                }
            }
            if ids.len() == page.total {
                break;
            }
        }
        catalog.roms = ids.len();
        catalog.synced = crate::jobs::now();
        Ok(catalog)
    }
    pub fn load(dir: &Path) -> Option<Self> {
        let cfg = Config::env()?;
        let path = dir.join(CACHE);
        if path.metadata().ok()?.len() > LIMIT {
            return None;
        }
        let cat: Self = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        (cat.key == cfg.key() && cat.api == cfg.api && (cat.api || cat.root == cfg.root))
            .then_some(cat)
    }
    pub(super) fn find(&self, lp: &library::LibPath, rel: &str, bytes: i64) -> Option<&Match> {
        if self.api || lp.remote_url.is_some() || !safe(rel) {
            return None;
        }
        let full = Path::new(&lp.path).join(crate::archive::split(rel).0);
        let key = full.strip_prefix(&self.root).ok()?.to_str()?;
        let hit = self.entries.get(key)?.as_ref()?;
        (Some(hit.bytes) == u64::try_from(bytes).ok()).then_some(hit)
    }
    // Multiple discs/files of the same RomM record share artwork. Two
    // different RomM records for a title require a user-selected source.
    pub(super) fn api_titles(&self) -> artwork::Selection {
        let mut titles = artwork::Selection::new();
        for hit in self.entries.values().flatten() {
            if let Some(remote) = &hit.remote {
                for disc in &hit.discs {
                    artwork::add_match(&mut titles, &disc.meta.title_id, remote.rom);
                }
            }
        }
        titles
    }

    pub(super) fn artwork_titles(&self, db: &crate::db::Db) -> Result<artwork::Selection, Error> {
        if self.api {
            return Ok(self.api_titles());
        }
        // Match mounted archives through the same indexed path/size check as
        // the inventory. Never mount or open a game image to sync a cover.
        db.with(|conn|{
            let paths:HashMap<_,_>=library::list_libraries(conn)?.into_iter().flat_map(|lib|lib.paths).map(|p|(p.id,p)).collect();
            let mut stmt=conn.prepare("SELECT path_id,title_id,relpath,size FROM items WHERE title_id IS NOT NULL AND available=1 AND kind IN ('iso','zar','zip','god')")?;
            let mut rows=stmt.query([])?;
            let mut titles=artwork::Selection::new();
            while let Some(row)=rows.next()?{
                if let Some(lp)=paths.get(&row.get::<_,i64>(0)?)
                    && let Some(hit)=self.find(lp,&row.get::<_,String>(2)?,row.get(3)?)
                    && let Ok(id)=hit.source.item_id.parse::<u64>(){
                    artwork::add_match(&mut titles,&row.get::<_,String>(1)?,id);
                }
            }
            Ok(titles)
        })
    }
    pub(super) fn has_cover(&self, id: u64) -> bool {
        self.details
            .get(&id)
            .and_then(|d| d.cover_path(self.platform, id, true))
            .is_some()
    }
    pub(super) fn snapshot(&self) -> (&str, u64) {
        (&self.key, self.synced)
    }

    fn settings_status(&self) -> Value {
        let mut status = self.status();
        let mut paths: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, h)| h.as_ref().is_some_and(|hit| hit.unavailable))
            .map(|(p, _)| p)
            .collect();
        paths.sort_unstable();
        status["unavailable_paths"] = json!(paths);
        status
    }

    pub fn status(&self) -> Value {
        let files = self
            .entries
            .values()
            .flatten()
            .filter(|hit| hit.remote.is_some())
            .count();
        let indexed = self
            .entries
            .values()
            .flatten()
            .filter(|hit| !hit.discs.is_empty())
            .count();
        let unavailable = self
            .entries
            .values()
            .flatten()
            .filter(|h| h.unavailable)
            .count();
        json!({"configured":true,"api":self.api,"unavailable":unavailable,"files":files,"indexed":indexed,"synced":self.synced,"roms":self.roms,"root":self.root,"mount":self.mount,
            "ambiguous":self.entries.values().filter(|v| v.is_none()).count()})
    }
}
fn safe(path: &str) -> bool {
    path.len() <= 2048
        && !path.contains(['\\', '\0'])
        && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
}
pub(super) async fn status(State(st): S) -> Json<Value> {
    Json(
        Catalog::load(&st.cfg.config_dir)
            .map(|c| c.settings_status())
            .unwrap_or_else(|| json!({"configured":Config::env().is_some(),"api":Config::env().is_some_and(|c|c.api)})),
    )
}
/// Explicitly opt in to a read-only local scan. A catalog refresh alone never
/// creates libraries and no remote path is accepted from the browser.
#[derive(Deserialize)]
pub(super) struct ScanOptions {
    #[serde(default)]
    quick: bool,
}
pub(super) async fn archives(
    State(st): S,
    Query(opts): Query<ScanOptions>,
) -> ApiResult<Json<Value>> {
    let cfg = Config::env().ok_or_else(|| ApiError::bad("Configure RomM first"))?;
    if cfg.api {
        let dir = st.cfg.config_dir.clone();
        let job = st
            .jobs
            .create_queued("scan", "Index RomM API games", vec!["romm-scan".into()]);
        let id = job.id;
        st.jobs.spawn(job, move |job| async move {
            tokio::task::spawn_blocking(move || scan(&dir, &cfg, &job, opts.quick))
                .await
                .map_err(|_| Error::backend("RomM indexing interrupted"))?
        });
        return Ok(Json(json!({"job":id})));
    }
    let root =
        super::super::libraries::validate_path(&st.cfg.roots, &cfg.root.to_string_lossy()).await?;
    let lib =
        st.db
            .run(move |db| {
                if let Some(lib) = library::list_libraries(db)?.into_iter().find(|l| {
                    l.kind == "archive" && l.paths.iter().any(|p| Path::new(&p.path) == root)
                }) {
                    return Ok(lib);
                }
                let p = library::NewPath {
                    path: root.to_string_lossy().to_string(),
                    label: "RomM".into(),
                    writable: false,
                    remote: None,
                    role: String::new(),
                };
                let id =
                    library::create_library(db, "RomM Xbox 360 archives", "archive", &[(root, p)])?;
                library::get_library(db, id)
            })
            .await?;
    let id = lib.id;
    let job = super::super::libraries::start_scan(&st, lib).map_err(|b| ApiError::busy(&b))?;
    Ok(Json(json!({"job":job,"library":id})))
}

pub(super) async fn refresh(State(st): S) -> ApiResult<Json<Value>> {
    let config = Config::env().ok_or_else(|| {
        ApiError::bad(
            "Check RUSTYBOX_ROMM_URL, RUSTYBOX_ROMM_TOKEN and RUSTYBOX_ROMM_MODE (api or mount)",
        )
    })?;
    let dir = st.cfg.config_dir.clone();
    let value = tokio::task::spawn_blocking(move || -> Result<Value, Error> {
        let _lock = REFRESH
            .try_lock()
            .map_err(|_| Error::conflict("A RomM refresh is already running"))?;
        eprintln!("{}",json!({"event":"romm_refresh_started"}));
        let mut catalog = Catalog::fetch(&config).inspect_err(|e|{
            eprintln!("{}",json!({"event":"romm_refresh_failed","error_code":e.to_box_error().error,"reason":e.to_string()}));
        })?;
        if config.api {
            catalog.reuse(Catalog::load(&dir));
        } else if library::validate_path(&st.cfg.roots,&config.root.to_string_lossy()).is_ok() {
            catalog.mount=Some(Mount::inspect(&config.root));
        }
        catalog.save(&dir)?;
        eprintln!("{}",json!({"event":"romm_refresh_completed","roms":catalog.roms,"paths":catalog.entries.len(),"mount":catalog.mount}));
        Ok(catalog.settings_status())
    })
    .await
    .map_err(|_| ApiError::bad("RomM refresh did not finish"))??;
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    #[test]
    fn mounted_archives_are_not_deployable_iso_files() {
        let root = std::env::temp_dir().join(format!("rustybox_mount_test_{}", std::process::id()));
        std::fs::create_dir_all(root.join("folder")).unwrap();
        for rel in [
            "folder/Disc 1.ZAR",
            "Game.zip",
            "Game.iso",
            "d.xiso",
            "cover.png",
        ] {
            std::fs::write(root.join(rel), b"test").unwrap();
        }
        let stats = Mount::inspect(&root);
        assert_eq!(
            (stats.zar, stats.zip, stats.iso, stats.partial),
            (1, 1, 2, false)
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn read_only_catalog_uses_paged_exact_paths_and_never_saves_credentials() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let cfg = Config {
            base: format!("http://{}", listener.local_addr().unwrap()),
            root: "/data/library".into(),
            token: "mock-key".into(),
            api: false,
        };
        let task = std::thread::spawn(move || {
            for n in 0..3 {
                let (mut conn, _) = listener.accept().unwrap();
                let lines: Vec<_> = BufReader::new(&conn)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|s| !s.is_empty())
                    .collect();
                assert!(
                    lines
                        .iter()
                        .any(|l| l.eq_ignore_ascii_case("authorization: bearer mock-key"))
                );
                let body=if n==0 {
                    assert!(lines[0].starts_with("GET /api/platforms "));
                    json!([{"id":17,"fs_slug":"xbox360"}])
                } else {
                    assert!(lines[0].starts_with("GET /api/roms?platform_ids=17&"));
                    assert!(lines[0].contains(&format!("offset={}&with_files=true",n-1)));
                    json!({"total":2,"items":[{"id":n,"platform_id":17,"name":"Example","missing_from_fs":false,
                        "fs_size_bytes":45,"full_path":format!("roms/xbox360/Game{n}"),
                        "files":[{"id":n+10,"rom_id":n,"full_path":format!("roms/xbox360/Game{n}/Disc.iso"),"missing_from_fs":false,"file_size_bytes":45},
                            {"id":25,"rom_id":n,"full_path":format!("roms/xbox360/Game{n}/../Disc.iso"),"missing_from_fs":false,"file_size_bytes":45}]}]})
                }.to_string();
                write!(
                    conn,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
            }
        });
        let catalog = Catalog::fetch(&cfg).unwrap();
        task.join().unwrap();
        let lp = library::LibPath {
            id: 1,
            library_id: 2,
            path: "/data/library".into(),
            label: String::new(),
            writable: false,
            priority: 0,
            last_scan: None,
            remote_url: None,
            remote_token: None,
            remote_subdir: None,
            role: String::new(),
        };
        assert_eq!(catalog.roms, 2);
        assert_eq!(
            catalog
                .find(&lp, "Game2/Disc.iso", 45)
                .unwrap()
                .source
                .file_id
                .as_deref(),
            Some("12")
        );
        assert!(catalog.find(&lp, "Disc.iso", 45).is_none());
        assert!(catalog.find(&lp, "Game1/Disc.iso", 44).is_none());
        assert!(catalog.find(&lp, "Game2/../Disc.iso", 45).is_none());
        assert!(
            !serde_json::to_string(&catalog)
                .unwrap()
                .contains("mock-key")
        );
    }
}
