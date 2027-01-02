//! Read an extracted Xbox 360 disc without modifying its original folder.
use super::*;
use crate::{
    console::pipeline::Scratch,
    convert::{god, image},
    library::health,
    xbox::xex,
};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    source: String,
    path_id: Option<i64>,
    #[serde(default)]
    romm: bool,
    reviewed: Option<Plan>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Plan {
    source: String,
    title_id: String,
    media_id: String,
    disc: u8,
    files: usize,
    bytes: u64,
    required: u64,
    output: Option<PathBuf>,
    romm_iso: Option<String>,
    platform: Option<u64>,
    console: String,
}

struct Import {
    c: Console,
    source: String,
    local: Option<library::Library>,
    root: PathBuf,
    romm: bool,
}

fn listing(ftp: &mut Ftp, source: &str) -> Result<Vec<(String, u64)>, Error> {
    let mut pending = vec![String::new()];
    let mut paths = HashSet::new();
    let mut files = Vec::new();
    while let Some(dir) = pending.pop() {
        for e in ftp.list(&format!("{source}/{dir}"))? {
            if e.name.is_empty() || e.name.contains(['/', '\\']) || e.name == "." || e.name == ".."
            {
                return Err(Error::validation("Unsafe filename in Xbox folder"));
            }
            let rel = format!("{dir}{}", e.name);
            console::paths::validate(&format!("{source}/{rel}"))?;
            if !paths.insert(rel.to_ascii_lowercase()) || paths.len() > 100_000 {
                return Err(Error::validation(
                    "Duplicate or excessive Xbox folder entries",
                ));
            }
            if e.is_dir {
                pending.push(format!("{rel}/"))
            } else {
                files.push((rel, e.size));
            }
        }
    }
    files.sort_unstable();
    Ok(files)
}

fn inspect(ftp: &mut Ftp, source: &str) -> Result<(xex::ExecInfo, Vec<(String, u64)>), Error> {
    let files = listing(ftp, source)?;
    let (name, size) = files
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("default.xex"))
        .ok_or_else(|| Error::validation("Choose the game folder containing default.xex"))?;
    let data = ftp.read(&format!("{source}/{name}"), 0, (*size).min(65536))?;
    let info = xex::parse(&data).map_err(Error::validation)?;
    if info.title_id == "00000000" || info.title_id.starts_with("FFFE") {
        return Err(Error::validation(
            "Select an extracted Xbox 360 game, not a system application",
        ));
    }
    Ok((info, files))
}

impl Import {
    fn plan(&self, st: &AppState) -> Result<Plan, Error> {
        let mut ftp = self.c.connect()?;
        let (info, files) = inspect(&mut ftp, &self.source)?;
        ftp.quit();
        let bytes = files
            .iter()
            .try_fold(0_u64, |n, f| n.checked_add(f.1))
            .filter(|v| *v > 0 && *v <= 16 * 1024 * 1024 * 1024)
            .ok_or_else(|| {
                Error::validation("Expected one non-empty Xbox 360 disc under 16 GiB")
            })?;
        let iso = format!(
            "{}-{}-disc{}.iso",
            info.title_id, info.media_id, info.disc_number
        );
        let output = self.local.as_ref().map(|lib| {
            self.root.join(if lib.kind == "god" {
                &info.title_id
            } else {
                &iso
            })
        });
        if let Some(p) = &output
            && fs::symlink_metadata(p).is_ok()
        {
            return Err(Error::conflict(
                "Local output already exists. No files will be overwritten.",
            ));
        }
        let required = bytes * 3 + 512 * 1024 * 1024;
        // The default scratch folder may only be created when the first job runs.
        let volume = if self.local.is_none() && !self.root.exists() {
            self.root.parent().unwrap_or(&self.root)
        } else {
            &self.root
        };
        let space = health::check_blocking(volume);
        if !space.online
            || space.free < required
            || space
                .max_file
                .is_some_and(|limit| limit < bytes + 256 * 1024 * 1024)
        {
            return Err(Error::validation(
                "The selected storage cannot fit the staged folder, ISO and output",
            ));
        }
        let platform = if self.romm {
            Some(romm::upload::target(st, &info.title_id, &iso)?)
        } else {
            None
        };
        Ok(Plan {
            source: self.source.clone(),
            title_id: info.title_id,
            media_id: info.media_id,
            disc: info.disc_number,
            files: files.len(),
            bytes,
            required,
            output,
            romm_iso: self.romm.then_some(iso),
            platform,
            console: format!("{}:{}", self.c.host, self.c.port),
        })
    }
}

fn convert(
    ftp: &mut Ftp,
    plan: &Plan,
    scratch: &Path,
    god_output: bool,
    threads: usize,
    ctl: &Ctl,
) -> Result<PathBuf, Error> {
    let (info, files) = inspect(ftp, &plan.source)?;
    if info.title_id != plan.title_id
        || info.media_id != plan.media_id
        || info.disc_number != plan.disc
        || files.len() != plan.files
        || files.iter().try_fold(0u64, |s, x| s.checked_add(x.1)) != Some(plan.bytes)
    {
        return Err(Error::conflict("The source changed. Review a new plan."));
    }
    let game = scratch.join("game");
    fs::create_dir(&game)?;
    let mut done = 0;
    let mut last = std::time::Instant::now();
    for (rel, size) in &files {
        ctl.check()?;
        let p = crate::fsops::join_rel(&game, rel)?;
        fs::create_dir_all(p.parent().unwrap())?;
        let mut writer = fs::File::create_new(p)?;
        let n = ftp.read_to(
            &format!("{}/{rel}", plan.source),
            0,
            &mut writer,
            &mut |n| {
                ctl.check()?;
                if n > *size {
                    return Err(Error::conflict("Xbox file grew during transfer"));
                }
                if last.elapsed() >= Duration::from_millis(250) {
                    (ctl.progress)(
                        (done + n) as f32 / plan.bytes as f32 * 0.35,
                        "Reading Xbox folder",
                    );
                    last = std::time::Instant::now();
                }
                Ok(())
            },
        )?;
        writer.flush()?;
        if n != *size {
            return Err(Error::conflict("Xbox file size changed during transfer"));
        }
        done += n;
    }
    if listing(ftp, &plan.source)? != files {
        return Err(Error::conflict("Xbox folder changed during transfer"));
    }
    let iso = scratch.join("disc.iso");
    let pack = |p: f32, _: &str| (ctl.progress)(0.35 + p * 0.25, "Rebuilding ISO");
    image::pack(
        &game,
        &iso,
        &Ctl {
            cancelled: ctl.cancelled,
            progress: &pack,
        },
    )?;
    let (title, media, content, _) = god::inspect_iso(&iso)?;
    if title != plan.title_id || media != plan.media_id || content as u32 != 0x7000 {
        return Err(Error::validation(
            "Rebuilt ISO does not match the reviewed Xbox 360 game",
        ));
    }
    if god_output {
        let stage = scratch.join("god");
        let build = |p: f32, s: &str| (ctl.progress)(0.6 + p * 0.2, s);
        let result = god::iso_to_god(
            &god::IsoToGod {
                iso: &iso,
                stage: &stage,
                threads,
                trim: true,
            },
            &Ctl {
                cancelled: ctl.cancelled,
                progress: &build,
            },
        )?;
        let h = crate::xbox::stfs::parse(&fs::read(&result.container)?).map_err(Error::backend)?;
        if h.title_id != title
            || h.media_id != media
            || h.disc_number != plan.disc
            || god::data_parts(&result.container)?.is_empty()
        {
            return Err(Error::conflict(
                "Generated GOD did not pass the title and disc checks",
            ));
        }
    }
    Ok(iso)
}

async fn resolve(st: &AppState, id: u32, req: Request) -> ApiResult<Import> {
    let source = valid_target(&req.source)?;
    console::paths::validate(&source)?;
    if source.matches('/').count() < 3 {
        return Err(ApiError::bad(
            "Select an extracted game folder inside a games directory",
        ));
    }
    let (local, root) = if let Some(pid) = req.path_id {
        let (lp, lib) = st
            .db
            .run(move |db| {
                let lp = library::path_by_id(db, pid)?;
                let lib = library::get_library(db, lp.library_id)?;
                Ok((lp, lib))
            })
            .await?;
        if lp.is_remote()
            || !lp.writable
            || !lp.role.is_empty()
            || !matches!(lib.kind.as_str(), "god" | "iso")
        {
            return Err(ApiError::bad("Choose a writable local GOD or ISO library"));
        }
        let root = tokio::fs::canonicalize(&lp.path)
            .await
            .map_err(|_| ApiError::bad("Library folder is offline"))?;
        if !library::is_within_roots(&st.cfg.roots, &root) {
            return Err(ApiError::bad("Library is outside allowed roots"));
        }
        (Some(lib), root)
    } else {
        if !req.romm {
            return Err(ApiError::bad("Select a destination"));
        }
        (None, console::pipeline::temp_root(&st.cfg.config_dir))
    };
    Ok(Import {
        c: st.consoles.get(id)?,
        source,
        local,
        root,
        romm: req.romm,
    })
}

pub(super) async fn preview(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Json(req): Json<Request>,
) -> ApiResult<Json<Value>> {
    let import = resolve(&st, id, req).await?;
    let plan = limited(120, move || import.plan(&st)).await?;
    Ok(Json(json!(plan)))
}

pub(super) async fn start(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Json(req): Json<Request>,
) -> ApiResult<Json<Value>> {
    let reviewed = req
        .reviewed
        .clone()
        .ok_or_else(|| ApiError::bad("Review the import plan first"))?;
    let import = resolve(&st, id, req.clone()).await?;
    let mut locks = vec![
        format!("console:{id}"),
        format!("path:{}", import.root.display()),
    ];
    if let Some(pid) = req.path_id {
        locks.push(format!("dest:{pid}"))
    }
    if req.romm {
        locks.push("romm-upload".into())
    }
    let job = st
        .jobs
        .create_queued("convert", "Import Xbox game folder", locks);
    let job_id = job.id;
    let state = st.clone();
    st.jobs.spawn(job, move |job| async move {
        let latest = resolve(&state, id, req)
            .await
            .map_err(|_| Error::conflict("Review the import destination again"))?;
        if latest.root != import.root || latest.c != import.c {
            return Err(Error::conflict("Console or destination changed"));
        }
        let local = latest.local.clone();
        let worker = job.clone();
        let db = state.db.clone();
        let published = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let saved = published.clone();
        let result = tokio::task::spawn_blocking(move || {
            let plan = latest.plan(&state)?;
            if plan != reviewed {
                return Err(Error::conflict("Import plan changed. Review it again."));
            }
            let token = worker.cancel_token();
            let progress = |p: f32, s: &str| {
                worker.progress(p * 100.0);
                worker.step(s.to_owned());
            };
            let ctl = Ctl {
                cancelled: &|| token.is_cancelled(),
                progress: &progress,
            };
            ctl.check()?;
            let stage = latest.root.join(".rustybox-staging");
            if stage.is_symlink() {
                return Err(Error::validation("Unsafe staging folder"));
            }
            let scratch = Scratch::new(&stage)?;
            let mut ftp = latest.c.connect()?;
            let god = latest.local.as_ref().is_some_and(|lib| lib.kind == "god");
            let iso = convert(
                &mut ftp,
                &plan,
                &scratch.0,
                god,
                state.settings.get().convert_threads as usize,
                &ctl,
            )?;
            ftp.quit();
            ctl.check()?;
            if let Some(dest) = &plan.output {
                if fs::symlink_metadata(dest).is_ok() {
                    return Err(Error::conflict("Destination appeared during import"));
                }
                if god {
                    fs::rename(scratch.0.join("god").join(&plan.title_id), dest)?;
                } else {
                    fs::hard_link(&iso, dest)?;
                }
                saved.store(true, std::sync::atomic::Ordering::Release);
                crate::perms::own_tree(dest);
                worker.log(format!(
                    "Saved {}. The original Xbox folder was left in place.",
                    dest.display()
                ));
            }
            if let Some(filename) = &plan.romm_iso {
                let platform = romm::upload::target(&state, &plan.title_id, filename)?;
                if Some(platform) != plan.platform {
                    return Err(Error::conflict("RomM platform changed"));
                }
                let cfg = crate::romm::Config::env()
                    .ok_or_else(|| Error::validation("RomM unavailable"))?;
                let uploading = |p: f32, s: &str| (ctl.progress)(0.8 + p * 0.19, s);
                romm::upload::store(
                    &cfg,
                    platform,
                    filename,
                    &iso,
                    &Ctl {
                        cancelled: ctl.cancelled,
                        progress: &uploading,
                    },
                )?;
                worker.log(format!(
                    "RomM accepted {filename}. Scan RomM and refresh the catalog."
                ));
            }
            Ok::<_, Error>(())
        })
        .await
        .map_err(|e| Error::backend(e.to_string()))?;
        if let Some(lib) = local
            && published.load(std::sync::atomic::Ordering::Acquire)
        {
            library::scan::scan_library(db, job, lib).await?;
        }
        result
    });
    Ok(Json(json!({"job":job_id})))
}
