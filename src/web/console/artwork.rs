//! RomM front covers to Aurora 0.7b GC assets. Never create GameData records.
use super::*;
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Mode {
    #[default]
    Off,
    Missing,
    Replace,
}

const HEADER: usize = 2048;
const SIZE: usize = HEADER + 1024 * 640;

pub(in crate::web) fn decode(data: &[u8]) -> Result<image::DynamicImage, Error> {
    use image::ImageReader;
    let mut reader = ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|_| Error::validation("Invalid or oversized cover"))
}

fn encode(data: &[u8]) -> Result<Vec<u8>, Error> {
    Ok(encode_image(&decode(data)?))
}

pub(in crate::web) fn encode_image(img: &image::DynamicImage) -> Vec<u8> {
    use image::{Rgba, RgbaImage, imageops};
    let mut canvas = RgbaImage::from_pixel(1024, 640, Rgba([20, 22, 26, 255]));
    // Keep the front on the right. Preserve both faces of an existing full wrap.
    let width = if img.width() * 10 >= img.height() * 14 {
        900
    } else {
        420
    };
    let fit = img.resize(width, 600, imageops::FilterType::Lanczos3);
    imageops::overlay(
        &mut canvas,
        &fit,
        (900 - width + (width - fit.width()) / 2).into(),
        ((600 - fit.height()) / 2).into(),
    );
    // RXEA v1, four texture descriptors. Slot 2 is the 900x600 linear
    // cover with a 1024 pixel pitch. Never serialize a runtime pointer.
    let mut out = vec![0u8; SIZE];
    for (offset, words) in [
        (0, &[0x52584541u32, 1, 0xa0000, 4, 0][..]),
        (
            20 + 2 * 64,
            &[
                0, 0xa0000, 0, 3, 1, 0, 0, 0, 0xffff0000, 0xffff0000, 0x08000002, 0x54, 0x004ae383,
                0x00000d10, 0, 0xa00,
            ][..],
        ),
    ] {
        for (dst, word) in out[offset..].as_chunks_mut::<4>().0.iter_mut().zip(words) {
            dst.copy_from_slice(&word.to_be_bytes());
        }
    }
    texpresso::Format::Bc3.compress(
        canvas.as_raw(),
        1024,
        640,
        texpresso::Params {
            algorithm: texpresso::Algorithm::RangeFit,
            ..Default::default()
        },
        &mut out[HEADER..],
    );
    for pair in out[HEADER..].as_chunks_mut::<2>().0 {
        pair.swap(0, 1);
    }
    out
}

// None means every matching record already has a cover and no write is needed.
fn folder(ftp: &mut Ftp, c: &Console, tid: &str, mode: Mode) -> Result<Option<String>, Error> {
    let root = ftp_path(&c.aurora_path);
    if root == "/"
        || tid.len() != 8
        || tid == "00000000"
        || !tid.bytes().all(|b| b.is_ascii_hexdigit())
        || !ftp
            .stat(&format!("{root}/Aurora.xex"))?
            .is_some_and(|e| !e.is_dir && e.size > 0)
    {
        return Err(Error::validation(
            "Check the configured Aurora folder and title ID",
        ));
    }
    let data = format!("{root}/Data/GameData");
    let matches: Vec<_> = ftp
        .list(&data)?
        .into_iter()
        .filter(|e| {
            e.is_dir
                && e.name.split_once('_').is_some_and(|(id, key)| {
                    id.eq_ignore_ascii_case(tid)
                        && key.len() == 8
                        && key.bytes().all(|b| b.is_ascii_hexdigit())
                })
        })
        .map(|e| format!("{data}/{}", e.name))
        .collect();
    match matches.as_slice() {
        [] => Err(Error::validation(
            "Run a content scan in Aurora, then retry artwork",
        )),
        [only] => Ok(Some(only.clone())),
        _ => {
            // Never pick a folder or change a file when records are ambiguous.
            if mode == Mode::Missing {
                for dir in &matches {
                    if !ftp
                        .stat(&format!("{dir}/GC{tid}.asset"))?
                        .is_some_and(|e| !e.is_dir && e.size > 0)
                    {
                        return Err(Error::validation(
                            "Multiple Aurora records and at least one missing or empty cover. No cover changed",
                        ));
                    }
                }
                return Ok(None);
            }
            Err(Error::validation(
                "Multiple Aurora records match this title. No cover changed",
            ))
        }
    }
}

fn install(
    ftp: &mut Ftp,
    dir: &str,
    tid: &str,
    mode: Mode,
    job: u64,
    bytes: impl FnOnce() -> Result<Vec<u8>, Error>,
    cancel: impl Fn() -> bool,
) -> Result<String, Error> {
    let dest = format!("{dir}/GC{tid}.asset");
    let tmp = format!("{dir}/rb{tid}-{job:x}.tmp");
    let bak = format!("{dir}/rb{tid}-{job:x}.bak");
    let existing = ftp.stat(&dest)?;
    if existing.is_some() && mode != Mode::Replace {
        return Ok("Kept existing cover".into());
    }
    if existing.as_ref().is_some_and(|e| e.is_dir)
        || ftp.stat(&tmp)?.is_some()
        || ftp.stat(&bak)?.is_some()
    {
        return Err(Error::validation("Artwork path conflict"));
    }
    let asset = bytes()?;
    if existing
        .as_ref()
        .is_some_and(|e| e.size == asset.len() as u64)
        && ftp.read(&dest, 0, SIZE as u64 + 1)? == asset
    {
        return Ok("Cover already matches RomM".into());
    }
    if cancel() {
        return Err(Error::validation("Cancelled"));
    }
    console::capacity::require(ftp, dir, SIZE as u64)?;
    ftp.store_start(&tmp)?;
    let result = (|| {
        if let Err(e) = ftp.store_write(&asset) {
            ftp.store_abort();
            return Err(e);
        }
        ftp.store_finish()?;
        if ftp.read(&tmp, 0, SIZE as u64 + 1)? != asset {
            return Err(Error::backend("Cover readback mismatch"));
        }
        if cancel()
            || ftp.stat(&dest)?.map(|e| (e.size, e.is_dir))
                != existing.as_ref().map(|e| (e.size, e.is_dir))
        {
            return Err(Error::validation(
                "Cancelled or cover changed during staging",
            ));
        }
        if existing.is_some() {
            ftp.rename(&dest, &bak)?;
        }
        if let Err(e) = ftp.rename(&tmp, &dest) {
            if existing.is_some() && ftp.rename(&bak, &dest).is_err() {
                return Err(Error::backend(format!(
                    "Cover promotion failed. Restore previous cover from {bak}"
                )));
            }
            return Err(e);
        }
        Ok(if existing.is_some() {
            format!("Updated cover. Previous cover saved at {bak}")
        } else {
            "Added cover".into()
        })
    })();
    if result.is_err() {
        let _ = ftp.delete_file(&tmp);
    }
    result
}

pub(super) type Selection = BTreeMap<String, Option<u64>>;

pub(super) fn add_match(titles: &mut Selection, tid: &str, rom: u64) {
    titles
        .entry(tid.to_ascii_uppercase())
        .and_modify(|v| {
            if *v != Some(rom) {
                *v = None
            }
        })
        .or_insert(Some(rom));
}

#[derive(Serialize)]
struct Candidate {
    title_id: String,
    name: String,
    skip: Option<&'static str>,
    #[serde(skip)]
    rom: Option<u64>,
}

#[derive(Serialize)]
struct Review {
    revision: String,
    games: Vec<Candidate>,
}

async fn plan(st: &Arc<AppState>, c: &Console) -> ApiResult<Review> {
    use sha1::{Digest, Sha1};
    let st = st.clone();
    let c = c.clone();
    Ok(limited(30, move || {
        if games_cache(&st, c.id).with_extension("stale").exists() {
            return Err(Error::conflict("Rescan the Xbox before syncing artwork"));
        }
        let (scanned, games) =
            load_games(&st, c.id).ok_or_else(|| Error::validation("Scan the Xbox first"))?;
        let catalog = romm::Catalog::load(&st.cfg.config_dir).ok_or_else(|| {
            Error::validation("Refresh RomM and index its files in Settings first")
        })?;
        let titles = catalog.artwork_titles(&st.db)?;
        let mut installed = BTreeMap::new();
        for game in games.into_iter().filter(|g| !g.packages.is_empty()) {
            installed
                .entry(game.title_id.to_ascii_uppercase())
                .or_insert(game.name);
        }
        // Bind the review to the actual endpoint, catalog and title mappings.
        // No FTP path or RomM ID is accepted from the client.
        let identity = json!([
            c.id,
            c.host,
            c.port,
            c.aurora_path,
            c.game_paths,
            scanned,
            installed.keys().collect::<Vec<_>>(),
            catalog.snapshot(),
            titles
        ]);
        let revision = format!("{:x}", Sha1::digest(identity.to_string()));
        let mut games = vec![];
        for (title_id, name) in installed {
            let (rom, skip) = match titles.get(&title_id) {
                None => (None, Some("No indexed RomM match")),
                Some(None) => (None, Some("Multiple RomM matches")),
                Some(Some(id)) if !catalog.has_cover(*id) => (None, Some("No cover in RomM")),
                Some(Some(id)) => (Some(*id), None),
            };
            games.push(Candidate {
                title_id,
                name,
                rom,
                skip,
            });
        }
        games.sort_by_cached_key(|g| (g.skip.is_some(), g.name.to_lowercase()));
        Ok(Review { revision, games })
    })
    .await?)
}

pub(super) async fn review(State(st): S, UrlPath(id): UrlPath<u32>) -> ApiResult<Json<Value>> {
    let c = st.consoles.get(id)?;
    Ok(Json(json!(plan(&st, &c).await?)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    revision: String,
    titles: Vec<String>,
    mode: Mode,
}

pub(super) async fn start(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Json(req): Json<Request>,
) -> ApiResult<Json<Value>> {
    if req.mode == Mode::Off || req.titles.is_empty() {
        return Err(ApiError::bad("Select installed games and a cover policy"));
    }
    let c = st.consoles.get(id)?;
    let reviewed = plan(&st, &c).await?;
    if reviewed.revision != req.revision {
        return Err(ApiError::bad(
            "Inventory, console or RomM changed. Review artwork again.",
        ));
    }
    let mut eligible: Selection = reviewed
        .games
        .into_iter()
        .filter(|g| g.rom.is_some())
        .map(|g| (g.title_id, g.rom))
        .collect();
    let mut selected = Selection::new();
    for tid in req.titles {
        let rom = eligible.remove(&tid).ok_or_else(|| {
            ApiError::bad("Invalid, duplicate or unmatched title. Review artwork again.")
        })?;
        selected.insert(tid, rom);
    }
    let root = st.cfg.config_dir.clone();
    let job = st
        .jobs
        .create(
            "console",
            &format!("Sync RomM artwork to {} ({})", c.name, selected.len()),
            vec![format!("console:{id}")],
        )
        .map_err(|j| ApiError::busy(&j))?;
    let job_id = job.id;
    st.jobs.spawn(job, move |job| async move {
        job.step("Confirming installed games on the Xbox");
        let target = c.clone();
        let token = job.cancel_token();
        let installed = tokio::task::spawn_blocking(move || {
            let mut ftp = target.connect()?;
            let result = console::scan_games(
                &mut ftp,
                &target,
                &Ctl {
                    cancelled: &|| token.is_cancelled(),
                    progress: &|_, _| {},
                },
            );
            ftp.quit();
            result
        })
        .await
        .map_err(|_| Error::backend("Xbox inventory check interrupted"))??;
        if selected.keys().any(|tid| {
            !installed.iter().any(|g| {
                !g.packages.is_empty() && g.title_id.eq_ignore_ascii_case(tid)
            })
        }) {
            return Err(Error::conflict(
                "A selected game is no longer installed. Rescan before syncing covers.",
            ));
        }
        let rows = sync(&job, &c, &root, req.mode, selected).await;
        let failed = rows.iter().filter(|r| r["ok"] != true).count();
        job.result("covers", json!({"artwork":rows}));
        if failed > 0 {
            return Err(Error::backend(format!(
                "{failed} cover(s) could not be synced. Check the title results and retry from Console."
            )));
        }
        Ok(())
    });
    Ok(Json(json!({"job":job_id})))
}

pub(super) async fn sync(
    job: &Arc<crate::jobs::Job>,
    c: &Console,
    root: &Path,
    mode: Mode,
    selected: Selection,
) -> Vec<Value> {
    let mut rows = vec![];
    let total = selected.len();
    let initial = job.summary().pct;
    for (tid, id) in selected {
        if job.is_cancelled() {
            break;
        }
        job.step(format!(
            "Aurora cover {} of {total} · {tid}",
            rows.len() + 1
        ));
        let (console, dir, key, j) = (c.clone(), root.to_owned(), tid.clone(), job.clone());
        let r = tokio::task::spawn_blocking(move || {
            let id = id.ok_or_else(|| Error::validation("No unique RomM cover match"))?;
            let mut ftp = console.connect()?;
            let Some(folder) = folder(&mut ftp, &console, &key, mode)? else {
                ftp.quit();
                return Ok("Kept existing covers on all matching Aurora records".into());
            };
            let result = install(
                &mut ftp,
                &folder,
                &key,
                mode,
                j.id,
                || encode(&romm::fetch_cover(&dir, id, true)?.1),
                || j.is_cancelled(),
            );
            ftp.quit();
            result
        })
        .await;
        let (ok, message) = match r {
            Ok(Ok(s)) => (true, s),
            Ok(Err(e)) => (false, e.to_string()),
            Err(_) => (false, "Artwork worker interrupted".into()),
        };
        job.log(format!("{tid} · {message}"));
        rows.push(json!({"title_id":tid,"ok":ok,"message":message}));
        job.progress(initial + rows.len() as f32 * (99.0 - initial) / total as f32);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_cover_per_unique_title() {
        let mut map = Selection::new();
        add_match(&mut map, "abcde001", 3);
        add_match(&mut map, "ABCDE001", 3);
        assert_eq!(map.len(), 1);
        assert_eq!(map["ABCDE001"], Some(3));
        add_match(&mut map, "ABCDE001", 4);
        add_match(&mut map, "ABCDE001", 3);
        assert_eq!(map["ABCDE001"], None);
    }
    #[test]
    fn aurora_front_cover() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(7, 10, image::Rgba([230u8, 20, 30, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let mut asset = encode(bytes.get_ref()).unwrap();
        assert_eq!(asset.len(), SIZE);
        assert_eq!(&asset[..16], b"RXEA\0\0\0\x01\0\x0a\0\0\0\0\0\x04");
        assert_eq!(&asset[196..200], &0x004ae383u32.to_be_bytes());
        for p in asset[HEADER..].as_chunks_mut::<2>().0 {
            p.swap(0, 1);
        }
        let mut pixels = vec![0; 1024 * 640 * 4];
        texpresso::Format::Bc3.decompress(&asset[HEADER..], 1024, 640, &mut pixels);
        assert!(pixels[4 * (1024 * 300 + 700)] > 210 && pixels[4 * (1024 * 300 + 250)] < 40);
        assert!(encode(b"not a picture").is_err());
    }

    #[test]
    fn preserve_replace_and_ambiguous_folders() {
        let root = std::env::temp_dir().join(format!("rb-cover-{}", std::process::id()));
        let data = root.join("Game/Data/GameData");
        let dir = data.join("1234abcd_00000021");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(root.join("Game/Aurora.xex"), b"test").unwrap();
        let dest = dir.join("GC1234ABCD.asset");
        std::fs::write(&dest, b"previous").unwrap();
        let f = fake::start(&root, "xbox", "xbox").unwrap();
        let c = Console {
            host: "127.0.0.1".into(),
            port: f.addr.port(),
            aurora_path: "Game".into(),
            ..Default::default()
        };
        let mut ftp = c.connect().unwrap();
        let tid = "1234ABCD";
        let path = folder(&mut ftp, &c, tid, Mode::Missing).unwrap().unwrap();
        install(
            &mut ftp,
            &path,
            tid,
            Mode::Missing,
            1,
            || panic!(),
            || false,
        )
        .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"previous");
        install(
            &mut ftp,
            &path,
            tid,
            Mode::Replace,
            2,
            || Ok(b"new".to_vec()),
            || false,
        )
        .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        assert_eq!(
            std::fs::read(dir.join("rb1234ABCD-2.bak")).unwrap(),
            b"previous"
        );
        std::fs::create_dir(data.join("1234ABCD_00000022")).unwrap();
        let other = data.join("1234ABCD_00000022/GC1234ABCD.asset");
        assert!(folder(&mut ftp, &c, tid, Mode::Missing).is_err());
        std::fs::write(&other, b"").unwrap();
        assert!(folder(&mut ftp, &c, tid, Mode::Missing).is_err());
        std::fs::write(&other, b"custom").unwrap();
        assert_eq!(folder(&mut ftp, &c, tid, Mode::Missing).unwrap(), None);
        assert!(folder(&mut ftp, &c, tid, Mode::Replace).is_err());
        assert_eq!(std::fs::read(&other).unwrap(), b"custom");
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        ftp.quit();
        std::fs::remove_dir_all(&root).unwrap();
    }
}
