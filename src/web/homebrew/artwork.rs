//! Application artwork. Catalogs are read-only, and the client never chooses a destination file.
use super::*;
use crate::web::{
    assets::Assets,
    console::artwork::{decode, encode_image},
};

pub(super) const MAX_IMAGE: usize = 8 * 1024 * 1024;
const OMNI: &str = "/Hdd1/Apps/Omni360";
const STOCK: &str = include_str!("../../../web/app-covers/catalog.json");

fn app_name(path: &str) -> Option<&str> {
    let tail = path.strip_prefix("/Hdd1/")?;
    let (kind, name) = tail.split_once('/')?;
    (matches!(kind, "Apps" | "Emulators" | "Tools" | "Dashboards")
        && !name.contains('/')
        && relative(name).is_ok()
        && !path.eq_ignore_ascii_case(catalog::STAGED_MANAGER))
    .then_some(name)
}
pub(super) fn applications(inv: &Inventory) -> Vec<&str> {
    inv.paths
        .iter()
        .filter(|(path, e)| {
            app_name(path).is_some()
                && matches!(
                    e.as_str(),
                    "Folder present" | "Reviewed by RustyBox" | "default.xex"
                )
        })
        .map(|(p, _)| p.as_str())
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    console_id: u32,
    folder: String,
    stock: Option<String>,
    aurora: bool,
    omni: bool,
    revision: Option<String>,
}

pub(super) async fn start(
    State(st): S,
    Query(req): Query<Request>,
    headers: axum::http::HeaderMap,
    bytes: axum::body::Bytes,
) -> ApiResult<Json<Value>> {
    if headers.get("content-type").and_then(|v| v.to_str().ok()) != Some("application/octet-stream")
        || app_name(&req.folder).is_none()
        || !(req.aurora || req.omni)
        || req.stock.is_some() != bytes.is_empty()
    {
        return Err(ApiError::bad(
            "Select one application, an image and a dashboard",
        ));
    }
    let c = st.consoles.get(req.console_id)?;
    let root = st.cfg.config_dir.join("homebrew");
    let label = if req.revision.is_some() {
        "Apply application artwork"
    } else {
        "Review application artwork"
    };
    let job = st
        .jobs
        .create(
            "console",
            label,
            vec!["homebrew".into(), format!("console:{}", c.id)],
        )
        .map_err(|j| ApiError::busy(&j))?;
    let id = job.id;
    st.jobs.spawn(job, move |job| async move {
        tokio::task::spawn_blocking(move || {
            let inv: Inventory = load(&root.join(format!("{}.json", identity(&c))))?;
            let mut ftp = c.connect()?;
            run(&mut ftp, &c, &inv, &req, &bytes, &job)
        })
        .await
        .map_err(|_| Error::backend("Application artwork interrupted"))?
    });
    Ok(Json(json!({"job":id})))
}

#[derive(Deserialize)]
struct Entry {
    id: String,
}

fn picture(stock: Option<&str>, data: &[u8]) -> Result<image::DynamicImage, Error> {
    let image = if let Some(key) = stock {
        if !serde_json::from_str::<Vec<Entry>>(STOCK)?
            .iter()
            .any(|e| e.id == key)
        {
            return Err(Error::validation("Unknown stock cover"));
        }
        let asset = Assets::get(&format!("app-covers/{key}.webp"))
            .ok_or_else(|| Error::backend("Missing bundled cover"))?;
        decode(&asset.data)?
    } else {
        if data.len() > MAX_IMAGE {
            return Err(Error::validation("Use a cover up to 8 MiB"));
        }
        decode(data)?
    };
    if image.width() < 16 || image.height() < 16 {
        return Err(Error::validation("Cover is too small"));
    }
    Ok(image)
}

// Omni360 uses the ASCII, case-insensitive FNV-1a folder name on its Apps and Emulators shelves.
fn omni_key(name: &str) -> u32 {
    let hash = name.bytes().fold(2166136261_u32, |h, b| {
        (h ^ u32::from(b.to_ascii_lowercase())).wrapping_mul(16777619)
    });
    0xeb000000 | (hash & 0x00ffffff)
}
fn omni_png(img: &image::DynamicImage) -> Result<Vec<u8>, Error> {
    let front = if img.width() * 10 >= img.height() * 14 {
        let w = img.width() * 420 / 900;
        img.crop_imm(img.width() - w, 0, w, img.height())
    } else {
        img.clone()
    };
    let mut png = std::io::Cursor::new(Vec::new());
    front
        .resize_exact(418, 512, image::imageops::FilterType::Lanczos3)
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|_| Error::backend("Could not encode cover"))?;
    Ok(png.into_inner())
}

fn read_file(ftp: &mut Ftp, path: &str, max: u64) -> Result<Option<Vec<u8>>, Error> {
    let Some(info) = ftp.stat(path)? else {
        return Ok(None);
    };
    if info.is_dir || info.size > max {
        return Err(Error::conflict(format!("Unexpected file at {path}")));
    }
    let data = ftp.read(path, 0, info.size + 1)?;
    if data.len() as u64 != info.size {
        return Err(Error::conflict("Incomplete FTP read"));
    }
    Ok(Some(data))
}

// Several applications share title ID zero. Never fall back to matching a title ID or substring.
fn record(bytes: &[u8], folder: &str, executables: &[String]) -> Result<(u32, u32), Error> {
    if !bytes.starts_with(b"SQLite format 3\0") {
        return Err(Error::validation("Invalid Aurora catalog"));
    }
    let mut db = rusqlite::Connection::open_in_memory()?;
    db.deserialize_read_exact("main", bytes, bytes.len(), true)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
    let path = folder
        .strip_prefix("/Hdd1")
        .ok_or_else(|| Error::validation("Invalid app path"))?
        .replace('/', "\\");
    let mut q = db.prepare(
        "SELECT Id,TitleId,Executable FROM ContentItems WHERE Directory=?1 COLLATE NOCASE LIMIT 2",
    )?;
    let mut rows = q.query([path])?;
    let error = || {
        Error::validation(
            "Expected a single Aurora record for this app. Check scan folders and rescan in Aurora.",
        )
    };
    let r = rows.next()?.ok_or_else(error)?;
    let id = r.get::<_, u32>(0)?;
    let tid = r.get::<_, i64>(1)?;
    let exe = r.get::<_, String>(2)?;
    if id == 0
        || !(i32::MIN as i64..=u32::MAX as i64).contains(&tid)
        || !executables.iter().any(|x| x.eq_ignore_ascii_case(&exe))
        || rows.next()?.is_some()
    {
        return Err(error());
    }
    Ok((id, tid as u32))
}

struct Change {
    dest: String,
    original: Option<Vec<u8>>,
    image: Vec<u8>,
}
impl Change {
    fn new(ftp: &mut Ftp, dest: String, image: Vec<u8>) -> Result<Self, Error> {
        paths::validate(&dest)?;
        let original = read_file(ftp, &dest, MAX_IMAGE as u64)?;
        Ok(Self {
            dest,
            original,
            image,
        })
    }
    fn matches(&self) -> bool {
        self.original.as_ref() == Some(&self.image)
    }
    fn summary(&self) -> Value {
        let action = if self.matches() {
            "Skip"
        } else if self.original.is_some() {
            "Replace"
        } else {
            "Add"
        };
        json!({"path":self.dest,"action":action,"bytes":self.image.len(),"before":self.original.as_ref().map(|b|sha(b)),"after":sha(&self.image)})
    }
    fn apply(&self, ftp: &mut Ftp, job: &Job) -> Result<(), Error> {
        if self.matches() {
            return Ok(());
        }
        check(job)?;
        let dir = ftp::parent(&self.dest);
        let bak = format!("{dir}/rb-app-{:x}.bak", job.id);
        let tmp = paths::temporary(&self.dest);
        crate::console::capacity::require(ftp, &dir, self.image.len() as u64)?;
        if dir == format!("{OMNI}/CustomCovers") && ftp.stat(&dir)?.is_none() {
            ftp.mkdir_new(&dir)?
        }
        if ftp.stat(&tmp)?.is_some() || ftp.stat(&bak)?.is_some() {
            return Err(Error::conflict("Artwork staging path already exists"));
        }
        ftp.store_start(&tmp)?;
        let staged = (|| {
            if let Err(e) = ftp.store_write(&self.image) {
                ftp.store_abort();
                return Err(e);
            }
            ftp.store_finish()?;
            if read_file(ftp, &tmp, MAX_IMAGE as u64)?.as_ref() != Some(&self.image) {
                return Err(Error::backend("Staged cover verification failed"));
            }
            if read_file(ftp, &self.dest, MAX_IMAGE as u64)? != self.original {
                return Err(Error::conflict("Artwork changed during upload"));
            }
            check(job)
        })();
        if let Err(e) = staged {
            let _ = ftp.delete_file(&tmp);
            return Err(e);
        }
        if self.original.is_some() {
            ftp.rename(&self.dest, &bak)?;
            job.log(format!("Original cover saved at {bak}"));
        }
        if let Err(e) = ftp.rename(&tmp, &self.dest) {
            if self.original.is_some() && ftp.rename(&bak, &self.dest).is_err() {
                return Err(Error::backend(format!("Restore prior artwork from {bak}")));
            }
            let _ = ftp.delete_file(&tmp);
            return Err(e);
        }
        if read_file(ftp, &self.dest, MAX_IMAGE as u64)?.as_ref() != Some(&self.image) {
            return Err(Error::backend(format!(
                "Check the uploaded cover at {}",
                self.dest
            )));
        }
        job.log(format!(
            "Verified {} · SHA-256 {}",
            self.dest,
            sha(&self.image)
        ));
        Ok(())
    }
}

fn run(
    ftp: &mut Ftp,
    c: &Console,
    inv: &Inventory,
    r: &Request,
    bytes: &[u8],
    job: &Job,
) -> Result<(), Error> {
    let folders = applications(inv);
    let name = app_name(&r.folder)
        .filter(|_| folders.contains(&r.folder.as_str()))
        .ok_or_else(|| Error::validation("Scan installed applications first"))?;
    job.step(format!("Checking {name}"));
    let exes: Vec<_> = ftp
        .list(&r.folder)?
        .into_iter()
        .filter(|e| !e.is_dir && e.size > 0 && e.name.to_ascii_lowercase().ends_with(".xex"))
        .map(|e| e.name)
        .collect();
    if exes.is_empty() {
        return Err(Error::validation(
            "No application executable in this folder",
        ));
    }
    let img = picture(r.stock.as_deref(), bytes)?;
    let mut changes = Vec::new();
    if r.aurora {
        let base = aurora(c)?;
        let db = read_file(
            ftp,
            &format!("{base}/Data/Databases/content.db"),
            32 * 1024 * 1024,
        )?
        .ok_or_else(|| Error::validation("Check the Aurora folder in Console settings"))?;
        let (id, tid) = record(&db, &r.folder, &exes)?;
        let dir = format!("{base}/Data/GameData/{tid:08X}_{id:08X}");
        if !ftp.stat(&dir)?.is_some_and(|e| e.is_dir) {
            return Err(Error::validation(
                "Scan this app in Aurora before adding its cover",
            ));
        }
        changes.push(Change::new(
            ftp,
            format!("{dir}/GC{tid:08X}.asset"),
            encode_image(&img),
        )?);
    }
    if r.omni {
        let key = omni_key(name);
        if folders
            .iter()
            .filter_map(|p| app_name(p))
            .filter(|s| omni_key(s) == key)
            .count()
            != 1
        {
            return Err(Error::conflict(
                "Multiple folders share an Omni360 cover key",
            ));
        }
        if !ftp
            .stat(&format!("{OMNI}/Omni360.xex"))?
            .is_some_and(|e| !e.is_dir && e.size > 0)
        {
            return Err(Error::validation(
                "Omni360 was not found in Hdd1/Apps/Omni360",
            ));
        }
        let prefix = format!("{OMNI}/CustomCovers/{key:08X}");
        for ext in ["bin", "jpg", "jpeg"] {
            if ftp.stat(&format!("{prefix}.{ext}"))?.is_some() {
                return Err(Error::conflict(format!(
                    "Existing .{ext} override takes priority. Back it up and remove it first."
                )));
            }
        }
        changes.push(Change::new(ftp, format!("{prefix}.png"), omni_png(&img)?)?);
    }
    let plan: Vec<_> = changes.iter().map(Change::summary).collect();
    let revision = sha(&serde_json::to_vec(&(identity(c), &r.folder, &plan))?);
    if let Some(reviewed) = &r.revision {
        if reviewed != &revision {
            return Err(Error::conflict("Artwork or target changed. Review again."));
        }
        for change in &changes {
            change.apply(ftp, job)?
        }
        job.step(format!(
            "{name} · {} covers written and verified · {} unchanged",
            changes.iter().filter(|x| !x.matches()).count(),
            changes.iter().filter(|x| x.matches()).count()
        ));
    } else {
        job.result(
            "artwork_review",
            json!({"revision":revision,"changes":plan}),
        );
        job.step("Review application covers")
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        console::fake,
        jobs::{Event, Jobs},
    };

    #[test]
    fn known_names_and_input_limits() {
        assert_eq!(omni_key("Tube360"), 0xebe8ce12);
        assert_eq!(omni_key("AnyLink 360 Manager"), 0xebcd9be9);
        assert_eq!(omni_key("ffplay"), 0xeb3be10b);
        assert_eq!(app_name("/Hdd1/Apps/FFPlay"), Some("FFPlay"));
        for path in [
            "/Hdd1/Apps/..",
            "/Hdd1/GOD/FFPlay",
            "/Hdd1/Apps/App/sub",
            "/Hdd1/Apps/AnyLink360_Manager",
            "/Hdd1/Apps/bad\\path",
        ] {
            assert!(app_name(path).is_none())
        }
        assert!(picture(Some("../assets"), &[]).is_err());
        assert!(picture(None, b"garbage").is_err());
        assert!(record(b"not a db", "/Hdd1/Apps/FFPlay", &[]).is_err());
        let items: Vec<Entry> = serde_json::from_str(STOCK).unwrap();
        let mut ids = std::collections::HashSet::new();
        for entry in items {
            assert!(ids.insert(entry.id.clone()));
            let img = picture(Some(&entry.id), &[]).unwrap();
            assert_eq!((img.width(), img.height()), (900, 600));
        }
    }

    #[test]
    fn both_dashboards_and_second_pass() {
        let dir = std::env::temp_dir().join(format!("application-covers-{}", std::process::id()));
        let root = dir.join("Hdd1");
        let om = root.join("Apps/Omni360");
        let app = root.join("Apps/FFPlay");
        let data = root.join("Aurora/Data");
        let record_dir = data.join("GameData/00000000_00000003");
        for folder in [&om, &app, &record_dir, &data.join("Databases")] {
            fs::create_dir_all(folder).unwrap()
        }
        fs::write(om.join("Omni360.xex"), "exe").unwrap();
        fs::write(app.join("default.xex"), "exe").unwrap();
        let db = rusqlite::Connection::open(data.join("Databases/content.db")).unwrap();
        db.execute_batch("CREATE TABLE ContentItems(Id INTEGER,TitleId INTEGER,Directory TEXT,Executable TEXT);
 INSERT INTO ContentItems VALUES(3,0,'\\apps\\ffplay','default.xex'),(54,0,'\\apps\\xenonnow','default.xex');").unwrap();
        let dest = record_dir.join("GC00000000.asset");
        fs::write(&dest, "original").unwrap();
        let server = fake::start(&dir, "xbox", "xbox").unwrap();
        let mut c = Console {
            host: "127.0.0.1".into(),
            port: server.addr.port(),
            ..Default::default()
        };
        c.transfer.allow_unknown_space = true;
        let mut ftp = c.connect().unwrap();
        let job = Jobs::default()
            .create("console", "review", vec![])
            .ok()
            .unwrap();
        let inv = scan(&mut ftp, &c, &job).unwrap();
        let mut r = Request {
            console_id: 0,
            folder: "/Hdd1/Apps/FFPlay".into(),
            stock: Some("ffplay".into()),
            aurora: true,
            omni: true,
            revision: None,
        };
        let review = || {
            job.events_since(0)
                .0
                .into_iter()
                .rev()
                .find_map(|e| match e {
                    Event::Result { data, .. } => Some(data),
                    _ => None,
                })
                .unwrap()
        };
        run(&mut ftp, &c, &inv, &r, &[], &job).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"original");
        let first = review();
        assert_eq!(first["changes"][0]["action"], "Replace");
        assert_eq!(first["changes"][1]["action"], "Add");
        r.revision = Some(first["revision"].as_str().unwrap().into());
        fs::write(&dest, b"modified").unwrap();
        assert!(run(&mut ftp, &c, &inv, &r, &[], &job).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"modified");
        fs::write(&dest, b"original").unwrap();
        run(&mut ftp, &c, &inv, &r, &[], &job).unwrap();
        assert_eq!(
            fs::read(record_dir.join(format!("rb-app-{:x}.bak", job.id))).unwrap(),
            b"original"
        );
        let asset = fs::read(&dest).unwrap();
        assert!(asset.starts_with(b"RXEA") && asset.len() == 657408);
        let custom = fs::read(om.join("CustomCovers/EB3BE10B.png")).unwrap();
        let img = picture(None, &custom).unwrap();
        assert_eq!((img.width(), img.height()), (418, 512));
        r.revision = None;
        run(&mut ftp, &c, &inv, &r, &[], &job).unwrap();
        assert!(
            review()["changes"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v["action"] == "Skip")
        );
        // Use the verified PNG as a portrait input, independently of the stock catalog.
        r.stock = None;
        r.aurora = false;
        let alternate = omni_png(&picture(Some("tube360"), &[]).unwrap()).unwrap();
        run(&mut ftp, &c, &inv, &r, &alternate, &job).unwrap();
        assert_eq!(review()["changes"][0]["action"], "Replace");
        r.revision = Some(review()["revision"].as_str().unwrap().into());
        run(&mut ftp, &c, &inv, &r, &alternate, &job).unwrap();
        assert_eq!(
            fs::read(om.join("CustomCovers/EB3BE10B.png")).unwrap(),
            alternate
        );
        assert_eq!(fs::read(&dest).unwrap(), asset);
        r.stock = Some("ffplay".into());
        r.aurora = true;
        r.revision = None;
        db.execute_batch("INSERT INTO ContentItems VALUES(4,0,'\\apps\\ffplay','default.xex')")
            .unwrap();
        assert!(run(&mut ftp, &c, &inv, &r, &[], &job).is_err());
        drop(db);
        ftp.quit();
        fs::remove_dir_all(dir).unwrap();
    }
}
