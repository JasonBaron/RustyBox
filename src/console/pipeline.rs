//! Just-in-time conversion. Sources remain in their authoritative library; only scratch
//! artifacts are disposable.
use super::{ftp::Ftp, send::Work};
use crate::{
    convert::{Ctl, god},
    error::Error,
    transfer::Loc,
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
const MARKER: &str = ".rustybox-conversion-v1";
pub(crate) const MAX_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

pub fn temp_root(config: &Path) -> PathBuf {
    std::env::var_os("RUSTYBOX_TEMP_DIR")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| config.join("conversion-temp"))
}

// Never infer ownership from a directory name alone. Keep the marker locked
// throughout conversion, even across another instance's cleanup pass.
pub(crate) struct Scratch(pub(crate) PathBuf, #[allow(dead_code)] fs::File);
impl Scratch {
    pub(crate) fn new(root: &Path) -> Result<Self, Error> {
        fs::create_dir_all(root)?;
        let name = format!(
            "send-{}-{}-{}",
            crate::jobs::now(),
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = root.join(&name);
        fs::create_dir(&path)?;
        let result = (|| -> std::io::Result<fs::File> {
            let mut marker = fs::File::create_new(path.join(MARKER))?;
            marker.lock()?;
            marker.write_all(name.as_bytes())?;
            marker.sync_all()?;
            Ok(marker)
        })();
        match result {
            Ok(marker) => Ok(Self(path, marker)),
            Err(e) => {
                let _ = fs::remove_dir_all(path);
                Err(e.into())
            }
        }
    }
    pub(crate) fn cleanup(&mut self) -> std::io::Result<()> {
        fs::remove_dir_all(&self.0)?;
        self.0.clear();
        Ok(())
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = self.cleanup();
        }
    }
}

pub fn clean_abandoned(root: &Path) -> std::io::Result<usize> {
    let entries = match fs::read_dir(root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        result => result?,
    };
    let mut removed = 0;
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(rest) = name.strip_prefix("send-") else {
            continue;
        };
        if rest.split('-').count() != 3 || !rest.split('-').all(|s| s.parse::<u64>().is_ok()) {
            continue;
        }
        let marker = entry.path().join(MARKER);
        let Ok(meta) = fs::symlink_metadata(&marker) else {
            continue;
        };
        if !meta.is_file()
            || meta.len() != name.len() as u64
            || meta.modified()?.elapsed().unwrap_or_default() < MAX_AGE
        {
            continue;
        }
        let Ok(mut file) = fs::OpenOptions::new().read(true).write(true).open(&marker) else {
            continue;
        };
        if file.try_lock().is_err() {
            continue;
        }
        let mut contents = String::new();
        if std::io::Read::read_to_string(&mut file, &mut contents).is_err() || contents != name {
            continue;
        }
        fs::remove_dir_all(entry.path())?;
        removed += 1;
    }
    Ok(removed)
}

// Only versioned RomM API files are eligible. Paths always come from the
// current plan. The receipt cannot direct a read, upload or deletion.
const RECEIPT: &str = ".rustybox-retry";
fn retry_key(w: &Work) -> Option<String> {
    use sha2::{Digest, Sha256};
    let sel = w.romm.as_ref()?;
    let tid = w.expected_title_id.as_deref()?;
    if !super::is_title_id(tid)
        || (sel.download.modified.as_deref().unwrap_or("").is_empty()
            && sel.download.sha1.is_none())
    {
        return None;
    }
    let identity = serde_json::json!([
        sel.key,
        sel.download,
        sel.member,
        tid,
        w.expected_disc,
        w.expected_media_id,
        w.dest
    ]);
    Some(
        Sha256::digest(identity.to_string())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

fn proof(dir: &Path, ctl: &Ctl) -> Result<(String, u64), Error> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut todo = vec![dir.to_owned()];
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut buf = vec![0; 1024 * 1024];
    while let Some(path) = todo.pop() {
        ctl.check()?;
        let meta = fs::symlink_metadata(&path)?;
        let name = path
            .strip_prefix(dir)
            .unwrap()
            .as_os_str()
            .as_encoded_bytes();
        hash.update((name.len() as u64).to_be_bytes());
        hash.update(name);
        if meta.is_dir() {
            hash.update([0]);
            let mut children = fs::read_dir(&path)?
                .map(|e| e.map(|x| x.path()))
                .collect::<Result<Vec<_>, _>>()?;
            children.sort();
            todo.extend(children);
        } else if meta.is_file() {
            hash.update([1]);
            hash.update(meta.len().to_be_bytes());
            let mut f = fs::File::open(&path)?;
            loop {
                ctl.check()?;
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                size += n as u64;
                hash.update(&buf[..n]);
            }
        } else {
            return Err(Error::validation("Unexpected retry file type"));
        }
    }
    Ok((
        hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
        size,
    ))
}
fn retained(root: &Path, key: &str, ctl: &Ctl) -> Result<Option<Scratch>, Error> {
    let Ok(entries) = fs::read_dir(root) else {
        return Ok(None);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !entry.file_type()?.is_dir()
            || !name.strip_prefix("send-").is_some_and(|v| {
                v.split('-').count() == 3 && v.split('-').all(|s| s.parse::<u64>().is_ok())
            })
        {
            continue;
        }
        let marker = path.join(MARKER);
        let receipt = path.join(RECEIPT);
        if !fs::symlink_metadata(&marker).is_ok_and(|m| {
            m.is_file()
                && m.len() == name.len() as u64
                && m.modified()
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age < MAX_AGE)
        }) || !fs::symlink_metadata(&receipt).is_ok_and(|m| m.is_file() && m.len() == 129)
        {
            continue;
        }
        let Ok(lock) = fs::OpenOptions::new().read(true).write(true).open(&marker) else {
            continue;
        };
        if lock.try_lock().is_err() || fs::read_to_string(&marker).ok().as_deref() != Some(name) {
            continue;
        }
        let Ok(record) = fs::read_to_string(receipt) else {
            continue;
        };
        let Some((identity, digest)) = record.split_once(' ') else {
            continue;
        };
        if identity != key {
            continue;
        }
        (ctl.progress)(0.0, "Checking retained GOD files");
        if proof(&path.join("god"), ctl).is_ok_and(|(d, _)| d == digest) {
            return Ok(Some(Scratch(path, lock)));
        }
        ctl.check()?;
        (ctl.progress)(0.0, "Retained files changed. Converting again");
    }
    Ok(None)
}
impl Scratch {
    fn preserve(&mut self, ftp: &Ftp) {
        if let Some(j) = &ftp.transfer_job {
            let expires = self
                .1
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .unwrap_or_default()
                + MAX_AGE;
            j.log(format!(
                "Retained verified GOD for retry until Unix time {}",
                expires.as_secs()
            ));
            eprintln!(
                "{}",
                serde_json::json!({"event":"god_retained","job":ftp.job_id,"expires":expires.as_secs()})
            );
            j.result("retained", serde_json::json!({"expires":expires.as_secs()}));
        }
        self.0.clear();
    }
}

pub fn estimate(source_bytes: u64) -> u64 {
    source_bytes
        .saturating_add(source_bytes / 32)
        .saturating_add(16 * 1024 * 1024)
}
pub fn run(
    ftp: &mut Ftp,
    work: &Work,
    overwrite: bool,
    ctl: &Ctl,
    threads: usize,
    report: &dyn Fn(super::deployment::UploadSample<'_>),
) -> Result<(String, bool), Error> {
    let (note, changed) = prepared(ftp, work, ctl, threads, |f, w, c| {
        super::send::run_entry(f, w, overwrite, c, report)
    })?;
    Ok((
        if work.convert {
            format!("Converted ISO temporarily; {note}; disposable conversion output cleaned up")
        } else {
            note
        },
        changed,
    ))
}

/// Both operations get exactly the same validated, temporary GOD tree. The
/// read-only callback never enters the uploader or old-copy cleanup path.
pub fn prepared<T>(
    ftp: &mut Ftp,
    work: &Work,
    ctl: &Ctl,
    threads: usize,
    operation: impl FnOnce(&mut Ftp, &Work, &Ctl) -> Result<T, Error>,
) -> Result<T, Error> {
    if !work.convert {
        return operation(ftp, work, ctl);
    }
    ctl.check()?;
    // Keep downloaded bytes separate from extraction output. Both scratch
    // guards clean up on cancellation, validation failure and FTP errors.
    let key = if ftp.retain_god {
        retry_key(work)
    } else {
        None
    };
    if let (Some(k), Some(root), Some(sel)) = (&key, &work.temp_root, &work.romm)
        && let Some(mut cached) = retained(root, k, ctl)?
    {
        let result = (|| {
            sel.revalidate()?;
            ctl.check()?;
            ftp.reconnect()?;
            let mut converted = work.clone();
            converted.src = Loc::Local(cached.0.join("god"));
            converted.src_rel = work.expected_title_id.clone().unwrap();
            converted.romm = None;
            converted.convert = false;
            converted.packages.clear();
            eprintln!(
                "{}",
                serde_json::json!({"event":"god_reused","job":ftp.job_id})
            );
            (ctl.progress)(0.0, "Reusing verified GOD from the previous transfer");
            operation(ftp, &converted, ctl)
        })();
        if result.is_err() {
            cached.preserve(ftp);
        }
        return result;
    }
    let mut staged = work.clone();
    let mut download = None;
    let remote = work.romm.is_some();
    if let Some(selection) = staged.romm.take() {
        let root = work
            .temp_root
            .as_deref()
            .ok_or_else(|| Error::backend("Missing temporary storage"))?;
        let input = Scratch::new(root)?;
        let free = crate::library::health::space(&input.0)
            .ok_or_else(|| Error::backend("Cannot measure RomM scratch space"))?
            .1;
        if free < selection.required() {
            return Err(Error::validation(format!(
                "RomM staging needs {} bytes including reserve, {free} available",
                selection.required()
            )));
        }
        eprintln!(
            "{}",
            serde_json::json!({"event":"romm_download_started","job":ftp.job_id,"file":selection.download.file,"bytes":selection.download.bytes})
        );
        staged.src_rel = selection.stage(
            &input.0,
            &Ctl {
                cancelled: ctl.cancelled,
                progress: &|frac, msg| (ctl.progress)(frac * 0.10, msg),
            },
        )?;
        eprintln!(
            "{}",
            serde_json::json!({"event":"romm_download_completed","job":ftp.job_id,"bytes":selection.download.bytes})
        );
        staged.src = Loc::Local(input.0.clone());
        download = Some(input);
        ctl.check()?;
    }
    let work = &staged;
    let progress =
        |frac: f32, msg: &str| (ctl.progress)(if remote { 0.1 + frac * 0.9 } else { frac }, msg);
    let ctl = &Ctl {
        cancelled: ctl.cancelled,
        progress: &progress,
    };
    let archive = if work.archive {
        let Loc::Local(root) = &work.src else {
            return Err(Error::validation("Archives must be on a local mount"));
        };
        let source = crate::archive::Source::open(root, &work.src_rel, work.source_bytes)?;
        if estimate(source.image_bound) != work.estimated_bytes {
            return Err(Error::conflict(
                "Archive changed. Review the deployment again.",
            ));
        }
        if let Some(temp) = &work.temp_root {
            let existing = temp
                .ancestors()
                .find(|p| p.exists())
                .ok_or_else(|| Error::validation("Invalid temporary directory"))?;
            if existing.canonicalize()?.starts_with(root.canonicalize()?) {
                return Err(Error::validation(
                    "Temporary storage must be outside the archive library",
                ));
            }
        }
        Some(source)
    } else {
        None
    };
    let mut scratch = Scratch::new(
        work.temp_root
            .as_deref()
            .ok_or_else(|| Error::backend("No conversion scratch directory configured"))?,
    )?;
    let staged_source = work.src.local_path(&work.src_rel);
    let required = work
        .estimated_bytes
        .saturating_add(if let Some(a) = &archive {
            a.image_bound
        } else if staged_source.is_none() {
            work.source_bytes
        } else {
            0
        })
        .saturating_add(1024 * 1024 * 1024);
    let free = crate::library::health::space(&scratch.0)
        .ok_or_else(|| Error::backend("Cannot measure conversion scratch free space"))?
        .1;
    if free < required {
        return Err(Error::validation(format!(
            "Conversion scratch needs {required} bytes including reserve; {free} available"
        )));
    }
    let iso = if let Some(source) = archive {
        eprintln!(
            "{}",
            serde_json::json!({"event":"archive_stage_started","job":ftp.job_id,"scratch_required":required})
        );
        let iso = source.stage(&scratch.0, ctl)?;
        eprintln!(
            "{}",
            serde_json::json!({"event":"archive_stage_verified","job":ftp.job_id,"image_bytes":iso.metadata()?.len()})
        );
        iso
    } else if let Some(path) = staged_source {
        path
    } else {
        let path = scratch.0.join("source.iso");
        let mut file = fs::File::create(&path)?;
        let mut offset = 0;
        while offset < work.source_bytes {
            ctl.check()?;
            let count = (work.source_bytes - offset).min(1024 * 1024);
            let data = work.src.read(&work.src_rel, offset, count)?;
            if data.len() as u64 != count {
                return Err(Error::backend(
                    "Remote source ended early while staging ISO",
                ));
            }
            file.write_all(&data)?;
            offset += count;
            (ctl.progress)(
                offset as f32 / work.source_bytes.max(1) as f32 * 0.15,
                "Staging source image in temporary storage",
            );
        }
        file.sync_all()?;
        path
    };
    let (title, media, content, _) = god::inspect_iso(&iso)?;
    if !crate::transfer::run::GAME_CONTENT.contains(&format!("{:08X}", content as u32).as_str()) {
        return Err(Error::validation(
            "This ISO is not a playable game content type; review installation content separately",
        ));
    }
    if work
        .expected_media_id
        .as_ref()
        .is_some_and(|m| !m.eq_ignore_ascii_case(&media))
    {
        return Err(Error::conflict("ISO Media ID changed since planning"));
    }
    if work
        .expected_title_id
        .as_ref()
        .is_some_and(|expected| !expected.eq_ignore_ascii_case(&title))
    {
        return Err(Error::conflict("ISO Title ID changed since planning"));
    }
    let conversion_start = std::time::Instant::now();
    eprintln!(
        "{}",
        serde_json::json!({"event":"god_conversion_started","job":ftp.job_id,"title_id":title,"media_id":media,"archive":work.archive,"remote":remote})
    );
    let convert_progress = |fraction: f32, step: &str| {
        (ctl.progress)(
            0.15 + fraction * 0.4,
            &format!("Converting ISO to GOD: {step}"),
        )
    };
    let result = god::iso_to_god(
        &god::IsoToGod {
            iso: &iso,
            stage: &scratch.0.join("god"),
            threads,
            trim: true,
        },
        &Ctl {
            cancelled: ctl.cancelled,
            progress: &convert_progress,
        },
    )?;
    let header = crate::xbox::stfs::parse(&fs::read(&result.container)?).map_err(Error::backend)?;
    if work
        .expected_disc
        .is_some_and(|d| d != header.disc_number as i64)
    {
        return Err(Error::conflict("ISO disc number changed since planning"));
    }
    if god::data_parts(&result.container)?.is_empty() {
        return Err(Error::backend("Conversion produced no GOD data parts"));
    }
    ctl.check()?;
    eprintln!(
        "{}",
        serde_json::json!({"event":"god_conversion_verified","job":ftp.job_id,"title_id":title,"elapsed_seconds":conversion_start.elapsed().as_secs()})
    );
    if work.archive {
        fs::remove_file(&iso)?;
    }
    if let Some(mut input) = download {
        input.cleanup()?;
    }
    if let Some(k) = &key {
        (ctl.progress)(0.55, "Verifying temporary GOD for retry");
        let (digest, bytes) = proof(&scratch.0.join("god"), ctl)?;
        fs::write(scratch.0.join(RECEIPT), format!("{k} {digest}"))?;
        scratch.1.set_modified(std::time::SystemTime::now())?;
        (ctl.progress)(
            0.55,
            &format!(
                "Verified {bytes} temporary GOD bytes. Retain for 24 hours only if transfer fails"
            ),
        );
    }
    let outcome = (|| {
        if remote || work.archive {
            ftp.reconnect()?;
            ctl.check()?;
        }
        let mut converted = work.clone();
        converted.src = Loc::Local(scratch.0.join("god"));
        converted.src_rel = result.title_id;
        converted.convert = false;
        converted.packages.clear();
        let send_progress =
            |fraction: f32, step: &str| (ctl.progress)(0.55 + fraction * 0.45, step);
        operation(
            ftp,
            &converted,
            &Ctl {
                cancelled: ctl.cancelled,
                progress: &send_progress,
            },
        )
    })();
    if outcome.is_err() && key.is_some() {
        scratch.preserve(ftp);
        return outcome;
    }
    let outcome = outcome?;
    scratch
        .cleanup()
        .map_err(|e| Error::backend(format!("Scratch cleanup failed: {e}")))?;
    if work.archive {
        eprintln!(
            "{}",
            serde_json::json!({"event":"archive_cleanup_complete","job":ftp.job_id})
        );
    }
    // Scratch Drop cleans only this job's owned directory, including a staged remote ISO.
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::{Console, fake};
    fn ctl<T>(f: impl FnOnce(&Ctl) -> T) -> T {
        f(&Ctl {
            cancelled: &|| false,
            progress: &|_, _| {},
        })
    }
    #[test]
    fn retry_requires_an_unlocked_unchanged_owned_tree() {
        let root = std::env::temp_dir().join(format!("rb-retry-{}", std::process::id()));
        let mut scratch = Scratch::new(&root).unwrap();
        let god = scratch.0.join("god");
        fs::create_dir(&god).unwrap();
        fs::write(god.join("test"), b"data").unwrap();
        let key = "a".repeat(64);
        let (digest, size) = ctl(|c| proof(&god, c)).unwrap();
        assert_eq!(size, 4);
        fs::write(scratch.0.join(RECEIPT), format!("{key} {digest}")).unwrap();
        assert!(ctl(|c| retained(&root, &key, c)).unwrap().is_none());
        scratch.0.clear();
        drop(scratch);
        let mut reuse = ctl(|c| retained(&root, &key, c)).unwrap().unwrap();
        reuse.0.clear();
        drop(reuse);
        fs::write(god.join("test"), b"else").unwrap();
        assert!(ctl(|c| retained(&root, &key, c)).unwrap().is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cleanup_requires_old_matching_marker_and_an_unlocked_directory() {
        let root = std::env::temp_dir().join(format!("rustybox_sweep_{}", std::process::id()));
        let mut live = Scratch::new(&root).unwrap();
        let mut stale = Scratch::new(&root).unwrap();
        let recent = Scratch::new(&root).unwrap();
        let unowned = root.join("send-1-2-3");
        fs::create_dir_all(&unowned).unwrap();
        fs::write(unowned.join("keep"), b"library").unwrap();
        std::os::unix::fs::symlink(&unowned, root.join("send-1-2-4")).unwrap();
        for file in [&live.1, &stale.1] {
            file.set_modified(std::time::SystemTime::UNIX_EPOCH)
                .unwrap();
        }
        let orphan = std::mem::take(&mut stale.0);
        drop(stale);
        assert_eq!(clean_abandoned(&root).unwrap(), 1);
        assert!(!orphan.exists());
        assert!(live.0.exists() && recent.0.exists() && unowned.join("keep").exists());
        live.cleanup().unwrap();
        drop(recent);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn two_iso_discs_deploy_to_one_title_without_persistent_god_copies() {
        let root = std::env::temp_dir().join(format!("rustybox_pipeline_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("server/Hdd1")).unwrap();
        fs::create_dir_all(root.join("sources")).unwrap();
        let server = fake::start(&root.join("server"), "xbox", "xbox").unwrap();
        let c = Console {
            host: "127.0.0.1".into(),
            port: server.addr.port(),
            ..Default::default()
        };
        let mut ftp = c.connect().unwrap();
        let tid = 0x4D530805;
        for disc in [1, 2] {
            let bytes = crate::xbox::xiso::build_simple_disc(&crate::xbox::xex::build(
                0x11223300 + disc as u32,
                tid,
                disc,
                2,
            ));
            let name = format!("disc{disc}.iso");
            fs::write(root.join("sources").join(&name), &bytes).unwrap();
            let work = Work {
                romm: None,
                src: Loc::Local(root.join("sources")),
                src_rel: name.clone(),
                dest: "/Hdd1/Games/4D530805".into(),
                removals: vec![],
                convert: true,
                archive: false,
                source_bytes: bytes.len() as u64,
                estimated_bytes: estimate(bytes.len() as u64),
                expected_title_id: Some(format!("{tid:08X}")),
                expected_media_id: Some(format!("{:08X}", 0x11223300 + disc as u32)),
                expected_disc: Some(disc as i64),
                temp_root: Some(root.join("scratch")),
                packages: vec![],
                targets: vec![],
            };
            ctl(|ctl| run(&mut ftp, &work, false, ctl, 1, &|_| {})).unwrap();
            assert_eq!(fs::read(root.join("sources").join(name)).unwrap(), bytes);
            assert_eq!(fs::read_dir(root.join("scratch")).unwrap().count(), 0);
        }
        let games = ctl(|ctl| crate::console::scan_games(&mut ftp, &c, ctl)).unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].packages.len(), 2);
        let mut discs: Vec<_> = games[0].packages.iter().map(|p| p.disc).collect();
        discs.sort();
        assert_eq!(discs, vec![1, 2]);
    }
    #[test]
    fn selected_package_leaves_other_discs_untouched() {
        let root =
            std::env::temp_dir().join(format!("rustybox_package_selection_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for name in ["A", "B"] {
            fs::create_dir_all(root.join(format!("source/00007000/{name}.data"))).unwrap();
            fs::write(root.join(format!("source/00007000/{name}")), b"header").unwrap();
            fs::write(
                root.join(format!("source/00007000/{name}.data/Data0000")),
                b"body",
            )
            .unwrap();
        }
        fs::create_dir_all(root.join("server/Hdd1")).unwrap();
        let server = fake::start(&root.join("server"), "xbox", "xbox").unwrap();
        let c = Console {
            host: "127.0.0.1".into(),
            port: server.addr.port(),
            ..Default::default()
        };
        let mut ftp = c.connect().unwrap();
        ctl(|ctl| {
            crate::console::deployment::send_selected(
                &mut ftp,
                &Loc::Local(root.join("source")),
                "",
                "/Hdd1/Games/12345678",
                crate::console::deployment::SendOptions {
                    overwrite: false,
                    packages: &["00007000/A".into()],
                },
                ctl,
                None,
            )
        })
        .unwrap();
        assert!(
            root.join("server/Hdd1/Games/12345678/00007000/A.data/Data0000")
                .exists()
        );
        assert!(!root.join("server/Hdd1/Games/12345678/00007000/B").exists());
    }
}
