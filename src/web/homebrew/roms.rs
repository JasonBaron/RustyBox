//! Cartridge ROMs are separate from the Xbox 360 ISO/GOD pipeline.
use super::*;
use crate::console::pipeline::{Scratch, temp_root};
use crate::romm::{Config, Download, Selection};

#[derive(Deserialize)]
pub(super) struct Browse {
    platform: Option<u64>,
    offset: Option<usize>,
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
}
fn cartridge(ext: &str) -> bool {
    matches!(
        ext,
        "nes"
            | "sfc"
            | "smc"
            | "gb"
            | "gbc"
            | "gba"
            | "gen"
            | "md"
            | "sms"
            | "gg"
            | "32x"
            | "n64"
            | "z64"
            | "v64"
            | "pce"
            | "ngp"
            | "ngc"
            | "ws"
            | "wsc"
            | "a26"
            | "a78"
            | "lnx"
            | "col"
            | "nds"
    )
}
fn supported(d: &Download) -> bool {
    let ext = extension(&d.path);
    d.bytes > 0 && d.bytes <= LIMIT as u64 && (cartridge(&ext) || ext == "zip")
}
fn config() -> Result<Config, Error> {
    Config::env()
        .filter(|c| c.api)
        .ok_or_else(|| Error::validation("Configure RomM API mode in Settings first."))
}

fn platforms(cfg: &Config, agent: &ureq::Agent) -> Result<Vec<Value>, Error> {
    let visible: Vec<Value> = cfg.get(agent, "platforms")?;
    Ok(visible
        .iter()
        .filter_map(|p| {
            if p["missing_from_fs"] == true || p["rom_count"] == 0 {
                return None;
            }
            let id = p["id"].as_u64()?;
            let name = p["name"].as_str().or_else(|| p["fs_slug"].as_str())?;
            if ["fs_slug", "slug"].iter().any(|k| {
                p[*k]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("xbox360"))
            }) {
                return None;
            }
            Some(json!({"id":id,"name":name,"count":p["rom_count"].as_u64()}))
        })
        .collect())
}

pub(super) async fn browse(Query(q): Query<Browse>) -> ApiResult<Json<Value>> {
    let result = tokio::task::spawn_blocking(move || {
        let cfg = config()?;
        let agent = crate::romm::agent();
        let Some(platform) = q.platform else {
            return Ok::<_, Error>(json!({"platforms":platforms(&cfg,&agent)?}));
        };
        let offset = q.offset.unwrap_or_default();
        let route = format!(
            concat!(
                "roms?platform_ids={}&limit=50&offset={}&with_files=true&with_total=true",
                "&with_provider_metadata=false&with_char_index=false&with_rom_id_index=false"
            ),
            platform, offset
        );
        let page: Value = cfg.get(&agent, &route)?;
        page_rows(platform, &page)
    })
    .await
    .map_err(|_| ApiError::bad("Could not read RomM"))??;
    Ok(Json(result))
}

fn page_rows(platform: u64, page: &Value) -> Result<Value, Error> {
    let entries = page["items"]
        .as_array()
        .ok_or_else(|| Error::validation("Invalid RomM page"))?;
    let mut rows = vec![];
    for rom in entries {
        if rom["platform_id"] != platform || rom["missing_from_fs"] != false {
            continue;
        }
        let Some(id) = rom["id"].as_u64() else {
            continue;
        };
        for f in rom["files"].as_array().into_iter().flatten() {
            if f["rom_id"] != id
                || f["missing_from_fs"] != false
                || f["category"].as_str().is_some_and(|s| s != "game")
            {
                continue;
            }
            let (Some(file), Some(path), Some(bytes)) = (
                f["id"].as_u64(),
                f["full_path"].as_str(),
                f["file_size_bytes"].as_u64(),
            ) else {
                continue;
            };
            let d = Download {
                rom: id,
                file,
                platform,
                path: path.into(),
                bytes,
                modified: f["last_modified"].as_str().map(String::from),
                sha1: f["sha1_hash"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(String::from),
                sha256: f["sha256_hash"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(String::from),
            };
            if supported(&d) {
                rows.push(json!({"name":rom["name"],"download":d}))
            }
        }
    }
    Ok(json!({"total":page["total"],"count":entries.len(),"items":rows}))
}

#[derive(Deserialize)]
pub(super) struct Batch {
    pub folder: String,
    pub files: Vec<Download>,
}

fn payload(d: &Download, bytes: Vec<u8>) -> Result<(String, Vec<u8>), Error> {
    let mut ext = extension(&d.path);
    let data = if ext == "zip" {
        use std::io::{Cursor, Read};
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|_| Error::validation("Unreadable RomM ZIP"))?;
        if zip.len() > 256 {
            return Err(Error::validation("Too many entries for a cartridge ZIP"));
        }
        let mut found = None;
        for i in 0..zip.len() {
            let f = zip
                .by_index(i)
                .map_err(|_| Error::validation("Unreadable ZIP member"))?;
            let entry_ext = extension(
                &f.name()
                    .map_err(|_| Error::validation("Invalid ZIP entry name"))?,
            );
            if f.is_dir() || !cartridge(&entry_ext) {
                continue;
            }
            if found.is_some()
                || f.is_symlink()
                || f.enclosed_name().is_none()
                || f.size() == 0
                || f.size() > LIMIT as u64
            {
                return Err(Error::validation(
                    "Choose a ZIP with one safe cartridge ROM under 128 MiB",
                ));
            }
            ext = entry_ext;
            let len = f.size();
            let mut b = Vec::new();
            f.take(len + 1).read_to_end(&mut b)?;
            if b.len() as u64 != len {
                return Err(Error::validation("ZIP length mismatch"));
            }
            found = Some(b);
        }
        found.ok_or_else(|| Error::validation(format!("No supported cartridge ROM inside {}. Choose a ZIP with one supported cartridge file.", d.path)))?
    } else if cartridge(&ext) {
        bytes
    } else {
        return Err(Error::validation("Unsupported cartridge format"));
    };
    let raw = d
        .path
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .rsplit_once('.')
        .map_or("", |(stem, _)| stem);
    let name: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || " -_()".contains(c) {
                c
            } else {
                ' '
            }
        })
        .collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let tail = format!(" - {}.{ext}", d.file);
    let short = name.get(..42 - tail.len()).unwrap_or(&name).trim();
    Ok((
        format!(
            "Roms/{}{tail}",
            if short.is_empty() { "Game" } else { short }
        ),
        data,
    ))
}

pub(super) fn run(
    root: &Path,
    c: &Console,
    batch: Batch,
    revision: Option<String>,
    job: &Job,
) -> Result<(), Error> {
    let folder = batch.folder;
    relative(&folder)?;
    if folder.contains('/') || batch.files.is_empty() || batch.files.len() > 50 {
        return Err(Error::validation(
            "Choose one emulator and 1 to 50 RomM files",
        ));
    }
    let cfg = config()?;
    let key = cfg.key();
    let mut files = package::Files::new();
    let mut remaining = LIMIT;
    let mut total = 0;
    let platform = batch.files[0].platform;
    for d in &batch.files {
        if !supported(d) || d.platform != platform {
            return Err(Error::validation(
                "Choose one platform and supported ROM files",
            ));
        }
        total += d.bytes;
    }
    if total > LIMIT as u64 {
        return Err(Error::validation("Choose up to 128 MiB per batch"));
    }

    if !platforms(&cfg, &crate::romm::agent())?
        .iter()
        .any(|p| p["id"] == platform)
    {
        return Err(Error::validation(
            "Select an available RomM cartridge platform",
        ));
    }
    let item = Item {
        id: "romm".into(),
        category: "Emulators".into(),
        folder: folder.clone(),
        source: "RomM".into(),
        title: folder,
        version: String::new(),
        description: String::new(),
        url: String::new(),
        blocked: String::new(),
        prefix: String::new(),
        digest: String::new(),
        main_hash: String::new(),
    };
    let target = item.target(c)?;
    for (n, d) in batch.files.into_iter().enumerate() {
        check(job)?;
        job.step(format!(
            "Reading RomM file {} · {}",
            n + 1,
            d.path.rsplit('/').next().unwrap_or_default()
        ));
        let scratch = Scratch::new(&temp_root(root))?;
        let sel = Selection {
            download: d,
            key: key.clone(),
            image_bound: 0,
            member: None,
        };
        let path = sel.stage(
            &scratch.0,
            &crate::convert::Ctl {
                cancelled: &|| job.is_cancelled(),
                progress: &|_, _| {},
            },
        )?;
        let (name, bytes) = payload(&sel.download, fs::read(scratch.0.join(path))?)?;
        remaining = remaining
            .checked_sub(bytes.len())
            .ok_or_else(|| Error::validation("Expanded ROMs exceed 128 MiB"))?;
        if files.insert(name, bytes).is_some() {
            return Err(Error::validation("Duplicate ROM selection"));
        }
    }
    let manifest: Vec<_> = files.iter().map(|(name, data)| (name, sha(data))).collect();
    let digest = sha(&serde_json::to_vec(&manifest)?);
    let mut ftp = c.connect()?;
    if !ftp.stat(&target)?.is_some_and(|e| e.is_dir) {
        return Err(Error::validation("Install the selected emulator first"));
    }
    let plan = install::plan(&mut ftp, c, &item, &files, "RomM API".into(), digest, job)?;
    if let Some(expected) = revision {
        if expected != plan.revision {
            return Err(Error::conflict("RomM files or Xbox changed. Review again."));
        }
        install::apply(&mut ftp, &plan, &files, job, || Ok(()))?;
        job.step(format!(
            "{} ROM files reviewed · {} bytes copied",
            files.len(),
            plan.upload
        ));
    } else {
        job.result("homebrew_review", json!(plan));
    }
    ftp.quit();
    Ok(())
}
