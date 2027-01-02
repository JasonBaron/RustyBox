//! Deployment evidence uses stable source IDs. FTP never receives RomM credentials.
use super::{
    Sent, checksums,
    ftp::{Ftp, ftp_path},
    paths,
};
use crate::{convert::Ctl, error::Error, transfer::Loc, xbox::xiso::audit::hex};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SourceRef {
    pub provider: String,
    pub item_id: String,
    pub file_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRecord {
    pub source: String,
    #[serde(default)]
    pub source_ref: Option<SourceRef>,
    #[serde(default)]
    pub recorded_at_ns: u64,
    pub destination: String,
    pub bytes: u64,
    /// Only present when reading a historical v1 manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sha1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sha256: Option<String>,
    #[serde(default)]
    pub source_crc32: Option<String>,
    #[serde(default)]
    pub verification_method: Option<String>,
    pub verification: String,
    pub attempts: u32,
    #[serde(default)]
    pub resumed_bytes: u64,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub source_ref: Option<SourceRef>,
    pub destination: String,
    pub state: String,
    pub updated: u64,
    pub files: Vec<FileRecord>,
}
fn record_time() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .min(u64::MAX as u128) as u64
}
fn save(path: &Option<PathBuf>, m: &mut Manifest) -> Result<(), Error> {
    m.updated = crate::jobs::now();
    for file in &mut m.files {
        if file.recorded_at_ns == 0 {
            file.recorded_at_ns = record_time();
        }
    }
    if let Some(path) = path {
        std::fs::create_dir_all(path.parent().unwrap())?;
        let temp = path.with_extension("tmp");
        let mut f = std::fs::File::create(&temp)?;
        f.write_all(&serde_json::to_vec_pretty(m)?)?;
        f.sync_all()?;
        std::fs::rename(temp, path)?;
    }
    Ok(())
}
fn source_hash(src: &Loc, path: &str, bytes: u64, ctl: &Ctl) -> Result<(Sha256, u32), Error> {
    let mut crc = crc32fast::Hasher::new();
    let mut hash = Sha256::new();
    let mut off = 0;
    while off < bytes {
        ctl.check()?;
        let len = (bytes - off).min(1024 * 1024);
        let data = src.read(path, off, len)?;
        if data.len() as u64 != len {
            return Err(Error::backend(format!(
                "Source ended early: {path} at {off}"
            )));
        }
        hash.update(&data);
        crc.update(&data);
        off += len;
    }
    Ok((hash, crc.finalize()))
}
struct HashWriter(Sha256);
impl Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
// Structured events intentionally omit paths, raw FTP replies and provider URLs.
struct Meter {
    start: Instant,
    last: Instant,
}
impl Meter {
    fn new() -> Self {
        let start = Instant::now();
        Self { start, last: start }
    }
    fn tick(&mut self, job: Option<u64>, phase: &str, done: u64, total: u64) {
        if self.last.elapsed() < Duration::from_secs(15) {
            return;
        }
        self.last = Instant::now();
        eprintln!(
            "{}",
            serde_json::json!({"event":"ftp_progress","job":job,"phase":phase,"bytes":done,"total_bytes":total,"elapsed_seconds":self.start.elapsed().as_secs(),"bytes_per_second":done/self.start.elapsed().as_secs().max(1)})
        );
    }
}
fn verify(
    ftp: &mut Ftp,
    path: &str,
    bytes: u64,
    (hash, crc): (&str, u32),
    require_checksum: bool,
    force_readback: bool,
    ctl: &Ctl,
) -> Result<(&'static str, &'static str), Error> {
    let stat = ftp.stat(path)?;
    if !stat.is_some_and(|s| !s.is_dir && s.size == bytes) {
        return Err(Error::coded(
            502,
            "FTP_TRANSIENT",
            format!("Size verification failed: {path}, expected {bytes} bytes"),
        ));
    }
    if !force_readback && let Some(remote_crc) = ftp.remote_crc32(path)? {
        if remote_crc != crc {
            return Err(Error::coded(
                409,
                "CHECKSUM_MISMATCH",
                format!("CRC32 verification failed: {path}"),
            ));
        }
        return Ok(("checksum_verified", "ftp_xcrc"));
    }
    if require_checksum || force_readback {
        let mut writer = HashWriter(Sha256::new());
        let job = ftp.job_id;
        let mut meter = Meter::new();
        eprintln!(
            "{}",
            serde_json::json!({"event":"ftp_readback_started","job":job,"bytes":bytes})
        );
        let n = ftp.read_to(path, 0, &mut writer, &mut |done| {
            meter.tick(job, "readback", done, bytes);
            ctl.check()
        })?;
        if n != bytes || hex(&writer.0.finalize()) != hash {
            return Err(Error::coded(
                409,
                "CHECKSUM_MISMATCH",
                format!("Checksum verification failed: {path}"),
            ));
        }
        return Ok(("checksum_verified", "sha256_readback"));
    }
    Ok(("size_checked", "ftp_listing"))
}

pub fn selected_tree(
    tree: &[crate::transfer::loc::TreeEntry],
    packages: &[String],
) -> Vec<crate::transfer::loc::TreeEntry> {
    if packages.is_empty() {
        return tree.to_vec();
    }
    tree.iter()
        .filter(|e| {
            packages.iter().any(|p| {
                e.rel == *p
                    || e.rel.starts_with(&format!("{p}.data/"))
                    || e.rel == format!("{p}.data")
                    || (e.is_dir && p.starts_with(&format!("{}/", e.rel)))
            })
        })
        .cloned()
        .collect()
}

#[derive(Default, Serialize)]
pub struct Audit {
    pub destination: String,
    pub verified: usize,
    pub missing: Vec<String>,
    pub different: Vec<String>,
    pub upload_bytes: u64,
    pub checked_bytes: u64,
}

/// Derive the comparison set only from selected local packages. A receipt
/// cannot add files, redirect reads or satisfy a fresh verification.
pub fn audit(
    ftp: &mut Ftp,
    src: &Loc,
    base: &str,
    dest: &str,
    packages: &[String],
    save_index: bool,
    ctl: &Ctl,
) -> Result<Audit, Error> {
    let tree = selected_tree(&src.tree(base)?, packages);
    paths::preflight(dest, &tree)?;
    let dest = ftp_path(dest);
    let files: Vec<_> = tree.iter().filter(|f| !f.is_dir).collect();
    if files.is_empty()
        || !super::is_title_id(super::ftp::file_name(&dest))
        || files.iter().any(|f| {
            !f.rel.split_once('/').is_some_and(|(dir, _)| {
                crate::transfer::run::GAME_CONTENT
                    .iter()
                    .any(|c| dir.eq_ignore_ascii_case(c))
            })
        })
    {
        return Err(Error::validation(
            "Select healthy game packages for verification",
        ));
    }
    let mut result = Audit {
        destination: dest.clone(),
        ..Default::default()
    };
    let mut cache = checksums::Cache::open(ftp, &dest, save_index)?;
    for (i, file) in files.iter().enumerate() {
        ctl.check()?;
        eprintln!(
            "{}",
            serde_json::json!({"event":"ftp_audit_file","job":ftp.job_id,"file":i+1,"total":files.len(),"bytes":file.size,"verified":result.verified,"missing":result.missing.len(),"different":result.different.len()})
        );
        let rel = &file.rel;
        let path = format!("{dest}/{rel}");
        (ctl.progress)(i as f32 / files.len() as f32, &format!("Verifying {path}"));
        match ftp.stat(&path)? {
            None => result.missing.push(rel.clone()),
            Some(s) if s.is_dir || s.name != super::ftp::file_name(&path) => {
                return Err(Error::conflict(format!("Unexpected destination at {path}")));
            }
            Some(s) if s.size != file.size => result.different.push(rel.clone()),
            Some(_) => {
                let from = format!("{}/{rel}", base.trim_end_matches('/'));
                let stamp = checksums::stamp(src, &from, file.size);
                let (hash, crc) = source_hash(src, &from, file.size, ctl)?;
                let hash = hex(&hash.finalize());
                let check = verify(ftp, &path, file.size, (&hash, crc), true, true, ctl);
                if stamp != checksums::stamp(src, &from, file.size) {
                    return Err(Error::conflict(format!(
                        "Source changed while checking {from}"
                    )));
                }
                result.checked_bytes += file.size;
                match check {
                    Ok((_, method)) => {
                        result.verified += 1;
                        if save_index {
                            cache.record(rel, file.size, &hash, crc, method, stamp)?;
                        }
                        continue;
                    }
                    Err(Error::Coded { code, .. }) if code == "CHECKSUM_MISMATCH" => {
                        result.different.push(rel.clone())
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        if save_index {
            cache.forget(rel)?;
        }
        result.upload_bytes += file.size;
    }
    ctl.check()?;
    if save_index {
        cache.publish(ftp)?;
    }
    Ok(result)
}

pub struct UploadSample<'a> {
    pub file: &'a str,
    pub file_done: u64,
    pub file_bytes: u64,
    pub item_done: u64,
    pub item_bytes: u64,
    pub rate: f64,
    pub attempt: u32,
}

pub fn send(
    ftp: &mut Ftp,
    src: &Loc,
    src_rel: &str,
    dest: &str,
    overwrite: bool,
    ctl: &Ctl,
) -> Result<Sent, Error> {
    send_selected(
        ftp,
        src,
        src_rel,
        dest,
        SendOptions {
            overwrite,
            ..Default::default()
        },
        ctl,
        None,
    )
}
#[derive(Default)]
pub struct SendOptions<'a> {
    pub overwrite: bool,
    pub packages: &'a [String],
}
pub fn send_selected(
    ftp: &mut Ftp,
    src: &Loc,
    src_rel: &str,
    dest: &str,
    SendOptions {
        overwrite,
        packages,
    }: SendOptions<'_>,
    ctl: &Ctl,
    report: Option<&dyn Fn(UploadSample<'_>)>,
) -> Result<Sent, Error> {
    let source_tree = src.tree(src_rel)?;
    let tree = selected_tree(&source_tree, packages);

    paths::preflight(dest, &tree)?;
    ctl.check()?;
    let dest = ftp_path(dest);
    let file = tree.len() == 1 && tree[0].rel.is_empty();
    let mut files: Vec<_> = tree.iter().filter(|e| !e.is_dir).collect();
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    if files.is_empty() {
        return Err(Error::validation("The source contains no deployable files"));
    }
    let game_file = |rel: &str| {
        rel.split_once('/').is_some_and(|(dir, _)| {
            crate::transfer::run::GAME_CONTENT
                .iter()
                .any(|c| dir.eq_ignore_ascii_case(c))
        })
    };
    let title = !file
        && super::is_title_id(super::ftp::file_name(&dest))
        && files.iter().any(|f| game_file(&f.rel));
    if title
        && tree
            .iter()
            .any(|e| checksums::reserved(e.rel.split('/').next().unwrap_or("")))
    {
        return Err(Error::conflict(
            "The source contains a reserved title checksum filename",
        ));
    }
    let mut cache = checksums::Cache::open(ftp, &dest, title)?;
    let total: u64 = files.iter().map(|e| e.size).sum();
    let upload_bytes = super::capacity::estimate(ftp, &dest, &tree, overwrite)?;
    super::capacity::require(ftp, &dest, upload_bytes)?;
    eprintln!(
        "{}",
        serde_json::json!({"event":"ftp_transfer_started","job":ftp.job_id,"files":files.len(),"source_bytes":total,"upload_bytes":upload_bytes,"overwrite":overwrite})
    );
    let mut manifest = Manifest {
        version: 2,
        source_ref: ftp.source_ref.clone(),
        destination: dest.clone(),
        state: "incomplete".into(),
        updated: 0,
        files: files
            .iter()
            .map(|e| FileRecord {
                source_ref: ftp.source_ref.clone(),
                recorded_at_ns: 0,
                source: if file {
                    src_rel.to_string()
                } else {
                    format!("{}/{rel}", src_rel.trim_end_matches('/'), rel = e.rel)
                },
                destination: if file {
                    dest.clone()
                } else {
                    format!("{dest}/{}", e.rel)
                },
                bytes: e.size,
                source_sha1: None,
                source_sha256: None,
                source_crc32: None,
                verification_method: None,
                verification: "pending".into(),
                attempts: 0,
                resumed_bytes: 0,
                error: None,
            })
            .collect(),
    };
    let mut identity = format!("{dest}\0{}", src.describe(src_rel));
    for package in packages {
        identity.push('\0');
        identity.push_str(package);
    }
    let key = hex(&Sha256::digest(identity.as_bytes()));
    let manifest_path = ftp
        .manifest_dir
        .as_ref()
        .map(|d| d.join(format!("{key}.json")));
    save(&manifest_path, &mut manifest)?;
    let mut out = Sent::default();
    let mut source_hits = 0;
    let mut done = 0u64;
    let started = Instant::now();
    let mut sent_this_run = 0u64;
    let result = (|| -> Result<(), Error> {
        for index in 0..manifest.files.len() {
            ctl.check()?;
            if ftp.transfer_job.as_ref().is_some_and(|j| j.file_boundary()) {
                ctl.check()?;
                (ctl.progress)(
                    done as f32 / total.max(1) as f32,
                    "Reconnecting and checking files before resume",
                );
                ftp.reconnect()?;
                let current = selected_tree(&src.tree(src_rel)?, packages);
                if current.len() != tree.len()
                    || tree.iter().any(|e| {
                        !current
                            .iter()
                            .any(|v| v.rel == e.rel && v.is_dir == e.is_dir && v.size == e.size)
                    })
                {
                    return Err(Error::conflict(
                        "Source changed while paused. Review the transfer again",
                    ));
                }
                for prev in &manifest.files[..index] {
                    ctl.check()?;
                    let (sha, crc) = source_hash(src, &prev.source, prev.bytes, ctl)?;
                    let hash = hex(&sha.finalize());
                    if prev.source_sha256.as_ref() != Some(&hash) {
                        return Err(Error::conflict(
                            "A completed source file changed while paused",
                        ));
                    }
                    verify(
                        ftp,
                        &prev.destination,
                        prev.bytes,
                        (&hash, crc),
                        true,
                        ftp.options.checksum_readback,
                        ctl,
                    )?;
                }
                cache = checksums::Cache::open(ftp, &dest, title)?;
                let remaining = super::capacity::estimate(ftp, &dest, &tree, overwrite)?;
                super::capacity::require(ftp, &dest, remaining)?;
            }
            let record = &manifest.files[index];
            let (from, remote, bytes) = (
                record.source.clone(),
                record.destination.clone(),
                record.bytes,
            );
            let rel = &files[index].rel;
            let overwrite = overwrite && (!ftp.repair || (title && game_file(rel)));
            let stamp = checksums::stamp(src, &from, bytes);
            let cached = if ftp.options.checksum_readback {
                None
            } else {
                cache.hashes(rel, &stamp, bytes)
            };
            let file_start = Instant::now();
            eprintln!(
                "{}",
                serde_json::json!({"event":"ftp_file_started","job":ftp.job_id,"file":index+1,"total":files.len(),"bytes":bytes,"source_cached":cached.is_some()})
            );
            let (hash, crc) = if let Some(pair) = cached {
                source_hits += 1;
                (ctl.progress)(
                    done as f32 / total.max(1) as f32,
                    &format!("Using saved source checksum for {rel}"),
                );
                pair
            } else {
                (ctl.progress)(
                    done as f32 / total.max(1) as f32,
                    &format!("Hashing {from}"),
                );
                let (sha, crc) = source_hash(src, &from, bytes, ctl)?;
                (hex(&sha.finalize()), crc)
            };
            if stamp != checksums::stamp(src, &from, bytes) {
                return Err(Error::conflict(format!(
                    "Source changed while hashing {from}"
                )));
            }
            manifest.files[index].source_sha256 = Some(hash.clone());
            manifest.files[index].source_crc32 = Some(format!("{crc:08X}"));
            let mut success = false;
            for attempt in 0..=ftp.options.retries {
                ctl.check()?;
                manifest.files[index].attempts = attempt + 1;
                manifest.files[index].recorded_at_ns = record_time();
                save(&manifest_path, &mut manifest)?;
                let attempt_result = (|| -> Result<(bool, &str, &str), Error> {
                    if attempt > 0 {
                        eprintln!(
                            "{}",
                            serde_json::json!({"event":"ftp_retry","job":ftp.job_id,"file":index+1,"attempt":attempt+1})
                        );
                        ftp.reconnect()?;
                    }
                    let existing = ftp.stat(&remote)?;
                    if let Some(existing) = existing {
                        if existing.is_dir {
                            return Err(Error::conflict(format!(
                                "A directory occupies file destination {remote}"
                            )));
                        }
                        if existing.name != super::ftp::file_name(&remote) {
                            return Err(Error::conflict(format!(
                                "Case-insensitive destination collision at {remote}: {}",
                                existing.name
                            )));
                        }
                        if existing.size == bytes {
                            // Only explicit fast mode accepts historical verification. The
                            // current source, private record, receipt and live size must agree.
                            if ftp.reuse_checksums
                                && !ftp.options.checksum_readback
                                && cache.matches(rel, bytes, &hash, crc)
                            {
                                if ftp
                                    .stat(&format!("{}.old", paths::temporary(&remote)))?
                                    .is_some()
                                {
                                    return Err(Error::conflict(format!(
                                        "Replacement backup remains for {remote}"
                                    )));
                                }
                                return Ok((true, "checksum_verified", "saved_index"));
                            }
                            match verify(
                                ftp,
                                &remote,
                                bytes,
                                (&hash, crc),
                                true,
                                ftp.options.checksum_readback,
                                ctl,
                            ) {
                                Ok((level, method)) => {
                                    let backup = format!("{}.old", paths::temporary(&remote));
                                    if ftp.stat(&backup)?.is_some() {
                                        return Err(Error::conflict(format!(
                                            "Replacement backup remains at {backup}; review it before continuing"
                                        )));
                                    }
                                    return Ok((true, level, method));
                                }
                                Err(Error::Coded { code, .. })
                                    if code == "CHECKSUM_MISMATCH" && overwrite => {}
                                Err(e) => return Err(e),
                            }
                        } else if !overwrite {
                            return Err(Error::coded(
                                409,
                                "EXISTS",
                                format!("{remote} exists with a different size"),
                            ));
                        }
                    }
                    cache.invalidate(rel)?;
                    let temp = paths::temporary(&remote);
                    let mut off = 0;
                    let mut uploaded_hash = Sha256::new();
                    let mut ready = false;
                    let mut recovery = "new";
                    if let Some(part) = ftp.stat(&temp)? {
                        recovery = "invalid_length";
                        if part.is_dir || part.name != super::ftp::file_name(&temp) {
                            return Err(Error::conflict(format!(
                                "Unexpected temporary path {temp}"
                            )));
                        }
                        if part.size > 0 && part.size <= bytes {
                            let (prefix, prefix_crc) = source_hash(src, &from, part.size, ctl)?;
                            let prefix_hash = hex(&prefix.clone().finalize());
                            match verify(
                                ftp,
                                &temp,
                                part.size,
                                (&prefix_hash, prefix_crc),
                                true,
                                ftp.options.checksum_readback,
                                ctl,
                            ) {
                                Ok(_) => {
                                    ctl.check()?;
                                    ready = part.size == bytes;
                                    if ready || ftp.append_start(&temp)? {
                                        recovery =
                                            if ready { "complete_partial" } else { "append" };
                                        uploaded_hash = prefix;
                                        off = part.size;
                                        (ctl.progress)(
                                            (done + off) as f32 / total.max(1) as f32,
                                            &format!("Recovered {off} verified bytes of {remote}"),
                                        );
                                    } else {
                                        recovery = "append_unsupported";
                                        (ctl.progress)(
                                            done as f32 / total.max(1) as f32,
                                            "APPE unavailable. Restarting this file.",
                                        );
                                    }
                                }
                                Err(Error::Coded { code, .. }) if code == "CHECKSUM_MISMATCH" => {
                                    recovery = "prefix_mismatch";
                                    (ctl.progress)(
                                        done as f32 / total.max(1) as f32,
                                        "Partial file differs. Restarting this file.",
                                    );
                                }
                                Err(e) => return Err(e),
                            }
                        }
                    }
                    eprintln!(
                        "{}",
                        serde_json::json!({"event":"ftp_upload_plan","job":ftp.job_id,"file":index+1,"attempt":attempt+1,"recovery":recovery,"resumed_bytes":off,"remaining_bytes":bytes-off})
                    );
                    let mut meter = Meter::new();
                    let initial = off;
                    if off == 0 {
                        ftp.store_start(&temp)?;
                    }
                    manifest.files[index].resumed_bytes = off;
                    let mut last_report = Instant::now();
                    while off < bytes {
                        ctl.check()?;
                        let len = (bytes - off).min(1024 * 1024);
                        let data = src.read(&from, off, len)?;
                        if data.len() as u64 != len {
                            return Err(Error::backend(format!("Source ended early: {from}")));
                        }
                        uploaded_hash.update(&data);
                        ftp.store_write(&data)?;
                        off += len;
                        let current = done + off;
                        sent_this_run += len;
                        meter.tick(ftp.job_id, "upload", off - initial, bytes - initial);
                        if last_report.elapsed() >= Duration::from_secs(1) || off == bytes {
                            let elapsed = started.elapsed().as_secs_f64();
                            let rate = sent_this_run as f64 / elapsed.max(0.001);
                            let fraction = current as f32 / total.max(1) as f32;
                            let file = super::ftp::file_name(&remote);
                            if let Some(report) = report {
                                (ctl.progress)(fraction, "");
                                report(UploadSample {
                                    file,
                                    file_done: off,
                                    file_bytes: bytes,
                                    item_done: current,
                                    item_bytes: total,
                                    rate: if elapsed >= 1.0 { rate } else { 0.0 },
                                    attempt: attempt + 1,
                                });
                            } else {
                                (ctl.progress)(
                                    fraction,
                                    &format!(
                                        "Uploading {file}: {current}/{total} bytes, {:.1} MiB/s average, attempt {}",
                                        rate / 1048576.0,
                                        attempt + 1
                                    ),
                                );
                            }
                            last_report = Instant::now();
                        }
                    }
                    if !ready {
                        ftp.store_finish()?;
                    }
                    if hex(&uploaded_hash.finalize()) != hash {
                        return Err(Error::conflict(format!(
                            "Source changed while sending {from}"
                        )));
                    }
                    (ctl.progress)(
                        (done + bytes) as f32 / total.max(1) as f32,
                        &format!("Verifying {remote}"),
                    );
                    let (level, method) = verify(
                        ftp,
                        &temp,
                        bytes,
                        (&hash, crc),
                        manifest.files[index].resumed_bytes > 0
                            || ftp.reuse_checksums
                            || ftp.repair,
                        ftp.options.checksum_readback,
                        ctl,
                    )?;
                    // Keep a rollback copy until the verified temporary file is promoted.
                    let backup = format!("{}.old", paths::temporary(&remote));
                    if ftp.stat(&backup)?.is_some() {
                        return Err(Error::conflict(format!(
                            "Previous replacement backup exists at {backup}; review it before retrying"
                        )));
                    }
                    let replaced = ftp.stat(&remote)?.is_some();
                    if replaced && !overwrite {
                        return Err(Error::conflict(format!(
                            "A file appeared during upload at {remote}. Review it before retrying."
                        )));
                    }
                    if replaced {
                        ftp.rename(&remote, &backup)?;
                    }
                    if let Err(e) = ftp.rename(&temp, &remote) {
                        if replaced {
                            let _ = ftp.reconnect();
                            let _ = ftp.rename(&backup, &remote);
                        }
                        return Err(e);
                    }
                    if !ftp
                        .stat(&remote)?
                        .is_some_and(|s| !s.is_dir && s.size == bytes)
                    {
                        return Err(Error::coded(
                            502,
                            "FTP_TRANSIENT",
                            format!("Promoted file has the wrong size: {remote}"),
                        ));
                    }
                    if replaced {
                        ftp.delete_file(&backup)?;
                    }
                    Ok((false, level, method))
                })();
                match attempt_result {
                    Ok((skipped, level, method)) => {
                        if stamp != checksums::stamp(src, &from, bytes) {
                            cache.invalidate(rel)?;
                            return Err(Error::conflict(format!(
                                "Source changed while checking {from}"
                            )));
                        }
                        cache.record(rel, bytes, &hash, crc, method, stamp.clone())?;
                        manifest.files[index].verification = level.into();
                        manifest.files[index].recorded_at_ns = record_time();
                        manifest.files[index].verification_method = Some(method.into());
                        if method == "saved_index" {
                            out.reused += 1;
                        } else if level == "checksum_verified" {
                            out.checksum_verified += 1;
                        } else {
                            out.size_checked += 1;
                        }
                        manifest.files[index].error = None;
                        eprintln!(
                            "{}",
                            serde_json::json!({"event":"ftp_file_checked","job":ftp.job_id,"file":index+1,"total":manifest.files.len(),"bytes":bytes,"attempt":attempt+1,"skipped":skipped,"verification":level,"method":method,"resumed_bytes":manifest.files[index].resumed_bytes,"elapsed_ms":file_start.elapsed().as_millis()})
                        );
                        if skipped {
                            out.skipped += 1;
                        } else {
                            out.files += 1;
                            out.bytes += bytes - manifest.files[index].resumed_bytes;
                            out.recovered_bytes += manifest.files[index].resumed_bytes;
                        }
                        done += bytes;
                        success = true;
                        save(&manifest_path, &mut manifest)?;
                        break;
                    }
                    Err(e) => {
                        cache.invalidate(rel)?;
                        manifest.files[index].verification = "incomplete".into();
                        manifest.files[index].recorded_at_ns = record_time();
                        manifest.files[index].error = Some(e.to_string());
                        save(&manifest_path, &mut manifest)?;
                        // A fresh control channel discards pending replies after aborted data transfers.
                        let retry = Ftp::retryable(&e)
                            && attempt < ftp.options.retries
                            && !(ctl.cancelled)();
                        eprintln!(
                            "{}",
                            serde_json::json!({"event":"ftp_attempt_failed","job":ftp.job_id,"file":index+1,"attempt":attempt+1,"retry":retry,"retry_delay_ms":if retry {ftp.options.retry_delay_ms}else{0},"cancelled":(ctl.cancelled)(),"error_code":e.to_box_error().error})
                        );
                        if !retry {
                            return Err(e);
                        }
                        out.retries += 1;
                        (ctl.progress)(
                            done as f32 / total.max(1) as f32,
                            &format!(
                                "Retry {}/{}: {remote}: {e}",
                                attempt + 1,
                                ftp.options.retries
                            ),
                        );
                        let delay = ftp.options.retry_delay_ms;
                        for _ in 0..delay.div_ceil(100) {
                            ctl.check()?;
                            std::thread::sleep(Duration::from_millis(100.min(delay)));
                        }
                    }
                }
            }
            if !success {
                return Err(Error::backend("Transfer did not complete"));
            }
            // Bound work lost on an interrupted fast repair. Only publish completed
            // records, never pending files or partial uploads.
            if ftp.reuse_checksums && (index + 1) % 8 == 0 && index + 1 < files.len() {
                ctl.check()?;
                cache.publish(ftp)?;
                eprintln!(
                    "{}",
                    serde_json::json!({"event":"ftp_checkpoint","job":ftp.job_id,"completed_files":index+1,"total":files.len()})
                );
            }
        }
        // Detect source list/size changes before calling the deployment complete.
        if source_tree != src.tree(src_rel)? {
            return Err(Error::conflict("Source tree changed during deployment"));
        }
        Ok(())
    })();
    if let Err(e) = result {
        manifest.state = if (ctl.cancelled)() {
            "cancelled"
        } else {
            "incomplete"
        }
        .into();
        save(&manifest_path, &mut manifest)?;
        eprintln!(
            "{}",
            serde_json::json!({"event":"ftp_transfer_stopped","job":ftp.job_id,"state":manifest.state,"completed_bytes":done,"sent_bytes":sent_this_run,"total_bytes":total,"error_code":e.to_box_error().error})
        );
        return Err(e);
    }
    ctl.check()?;
    if let Err(e) = cache.publish(ftp) {
        eprintln!(
            "{}",
            serde_json::json!({"event":"title_index_failed","job":ftp.job_id})
        );
        return Err(Error::backend(format!(
            "Game files transferred. Could not publish the title checksum index: {e}"
        )));
    }
    eprintln!(
        "{}",
        serde_json::json!({"event":"checksum_summary","job":ftp.job_id,"source_hits":source_hits,"uploaded":out.files,"skipped":out.skipped,"sent_bytes":sent_this_run,"recovered_bytes":out.recovered_bytes,"retries":out.retries,"elapsed_ms":started.elapsed().as_millis(),"reused":out.reused,"checksum_verified":out.checksum_verified,"size_checked":out.size_checked})
    );
    manifest.state = "complete".into();
    save(&manifest_path, &mut manifest)?;
    (ctl.progress)(
        1.0,
        &format!(
            "Complete: {} size checked, {} checksum verified, {} reused from index, {} retries",
            out.size_checked, out.checksum_verified, out.reused, out.retries
        ),
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::{Console, fake, ftp::Login};
    use super::*;
    fn fixture(name: &str, quirks: fake::Quirks) -> (PathBuf, fake::FakeAurora, Ftp) {
        let root =
            std::env::temp_dir().join(format!("rustybox_deploy_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("server/Hdd1")).unwrap();
        std::fs::create_dir_all(root.join("source")).unwrap();
        std::fs::write(root.join("source/Data0000"), vec![7u8; 300000]).unwrap();
        let server = fake::start_with(&root.join("server"), "xbox", "xbox", quirks).unwrap();
        let mut ftp = Ftp::connect(&Login {
            host: "127.0.0.1".into(),
            port: server.addr.port(),
            user: "xbox".into(),
            password: "xbox".into(),
        })
        .unwrap();
        ftp.manifest_dir = Some(root.join("manifests"));
        ftp.options.retry_delay_ms = 0;
        (root, server, ftp)
    }
    fn ctl<T>(f: impl FnOnce(&Ctl) -> T) -> T {
        f(&Ctl {
            cancelled: &|| false,
            progress: &|_, _| {},
        })
    }
    fn manifest(root: &std::path::Path) -> Manifest {
        let path = std::fs::read_dir(root.join("manifests"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }
    #[test]
    fn read_only_audit_then_repair_preserves_neighbors_and_recovers_receipts() {
        use std::fs;
        let (root, _server, mut ftp) = fixture("audit43", fake::Quirks::default());
        let src = Loc::Local(root.join("source"));
        let local = root.join("source/game");
        let remote = root.join("server/Hdd1/GOD/545407F2");
        let dest = "/Hdd1/GOD/545407F2";
        let pkg = "00007000/6AC07221";
        let packages = [pkg.to_string()];
        for dir in [&local, &remote] {
            fs::create_dir_all(dir.join(format!("{pkg}.data"))).unwrap();
            fs::write(dir.join(pkg), b"header").unwrap();
        }
        fs::create_dir_all(remote.join("00000001")).unwrap();
        fs::write(remote.join("00000001/save"), b"saved").unwrap();
        fs::write(remote.join("00007000/second"), b"second").unwrap();
        for n in 0..43 {
            let file = format!("{pkg}.data/Data{n:04}");
            fs::write(local.join(&file), b"good").unwrap();
            if n < 18 {
                fs::write(remote.join(&file), if n == 7 { b"oops" } else { b"good" }).unwrap();
            }
        }
        let check =
            |f: &mut Ftp, save| ctl(|c| audit(f, &src, "game", dest, &packages, save, c)).unwrap();
        let repair = |f: &mut Ftp| {
            ctl(|c| {
                send_selected(
                    f,
                    &src,
                    "game",
                    dest,
                    SendOptions {
                        overwrite: true,
                        packages: &packages,
                    },
                    c,
                    None,
                )
            })
            .unwrap()
        };
        let receipt = remote.join("RustyBox.json");
        let part = remote.join("RustyBox.json.part");
        let old = remote.join("RustyBox.json.old");
        let report = check(&mut ftp, false);
        assert_eq!(
            (
                report.verified,
                report.missing.len(),
                report.different.len(),
                report.upload_bytes
            ),
            (18, 25, 1, 104)
        );
        assert!(!receipt.exists());
        ftp.repair = true;
        ftp.options.checksum_readback = true;
        assert_eq!(repair(&mut ftp).files, 26);
        let report = check(&mut ftp, false);
        assert_eq!((report.verified, report.upload_bytes), (44, 0));
        assert_eq!(repair(&mut ftp).files, 0);
        assert_eq!(fs::read(remote.join("00000001/save")).unwrap(), b"saved");
        assert_eq!(fs::read(remote.join("00007000/second")).unwrap(), b"second");
        fs::copy(&receipt, &part).unwrap();
        fs::rename(&receipt, &old).unwrap();
        check(&mut ftp, false);
        assert!(part.exists() && old.exists() && !receipt.exists());
        check(&mut ftp, true);
        assert!(receipt.exists() && !part.exists() && !old.exists());
        fs::write(&part, b"foreign").unwrap();
        assert!(ctl(|c| audit(&mut ftp, &src, "game", dest, &packages, true, c)).is_err());
        assert_eq!(fs::read(&part).unwrap(), b"foreign");
    }

    #[test]
    fn title_receipts_merge_discs_and_repair_only_selected_differences() {
        use std::fs;
        let (root, _server, mut ftp) = fixture("title_index", fake::Quirks::default());
        let src = Loc::Local(root.join("source"));
        let dest = "/Hdd1/GOD/4C4107F2";
        let disk = root.join("server/Hdd1/GOD/4C4107F2");
        let local = root.join("source/game");
        let first = "00007000/11111111";
        let second = "00007000/22222222";
        let data = "00007000/11111111.data/Data0000";
        for pkg in [first, second] {
            fs::create_dir_all(local.join(format!("{pkg}.data"))).unwrap();
            fs::write(local.join(pkg), b"header").unwrap();
            fs::write(local.join(format!("{pkg}.data/Data0000")), b"first").unwrap();
        }
        let transfer = |f: &mut Ftp, pkg: &str, overwrite: bool| {
            ctl(|ctl| {
                send_selected(
                    f,
                    &src,
                    "game",
                    dest,
                    SendOptions {
                        overwrite,
                        packages: &[pkg.to_string()],
                    },
                    ctl,
                    None,
                )
            })
        };
        ftp.reuse_checksums = true;
        for pkg in [first, second] {
            let sent = transfer(&mut ftp, pkg, false).unwrap();
            assert_eq!((sent.files, sent.checksum_verified), (2, 2));
        }
        let receipt = disk.join("RustyBox.json");
        let book =
            || serde_json::from_slice::<serde_json::Value>(&fs::read(&receipt).unwrap()).unwrap();
        assert_eq!(book()["files"].as_object().unwrap().len(), 4);
        assert_eq!(book()["files"][data]["bytes"], 5);
        assert_eq!(book()["files"][data]["method"], "sha256_readback");
        assert!(book()["files"][data].get("stamp").is_none());
        let orig = fs::read(&receipt).unwrap();
        let hit = transfer(&mut ftp, first, false).unwrap();
        assert_eq!((hit.reused, hit.files, hit.checksum_verified), (2, 0, 0));
        assert_eq!(fs::read(&receipt).unwrap(), orig);
        // A removed part must be transferred even with a valid receipt.
        fs::remove_file(disk.join(data)).unwrap();
        let sent = transfer(&mut ftp, first, false).unwrap();
        assert_eq!((sent.reused, sent.files), (1, 1));
        // Same-length source edit invalidates the private fingerprint.
        fs::write(local.join(data), b"other").unwrap();
        ftp.repair = true;
        let sent = transfer(&mut ftp, first, true).unwrap();
        assert_eq!((sent.reused, sent.files), (1, 1));
        assert_eq!(fs::read(disk.join(data)).unwrap(), b"other");
        assert_eq!(
            book()["files"][data]["sha256"],
            hex(&Sha256::digest(b"other"))
        );
        assert_eq!(book()["files"].as_object().unwrap().len(), 4);
        assert_eq!(
            fs::read(disk.join(format!("{second}.data/Data0000"))).unwrap(),
            b"first"
        );
        // Full readback always catches same-size external mutations. No permission
        // to replace means no write and invalidation even on a later fast retry.
        fs::write(disk.join(data), b"wrong").unwrap();
        ftp.options.checksum_readback = true;
        assert!(transfer(&mut ftp, first, false).is_err());
        ftp.options.checksum_readback = false;
        assert!(transfer(&mut ftp, first, false).is_err());
        assert_eq!(fs::read(disk.join(data)).unwrap(), b"wrong");
        assert_eq!(transfer(&mut ftp, first, true).unwrap().files, 1);
        let mut changed = book();
        changed["files"][data]["sha256"] = serde_json::json!("0".repeat(64));
        fs::write(&receipt, serde_json::to_vec(&changed).unwrap()).unwrap();
        let checked = transfer(&mut ftp, first, false).unwrap();
        assert_eq!(
            (checked.reused, checked.checksum_verified, checked.files),
            (1, 1, 0)
        );
        assert_ne!(
            book()["files"][data]["sha256"],
            changed["files"][data]["sha256"]
        );
        fs::write(&receipt, b"foreign").unwrap();
        assert!(transfer(&mut ftp, first, true).is_err());
        assert_eq!(fs::read(receipt).unwrap(), b"foreign");
    }

    #[test]
    fn interrupted_title_reuses_only_completed_checkpoint_files() {
        use std::{
            fs,
            sync::atomic::{AtomicBool, Ordering},
        };
        let (root, _server, mut ftp) = fixture(
            "checkpoint",
            fake::Quirks {
                xcrc: true,
                ..Default::default()
            },
        );
        let folder = root.join("source/game/00007000/11111111.data");
        fs::create_dir_all(&folder).unwrap();
        for i in 0..9 {
            fs::write(folder.join(format!("Data{i:04}")), b"hello").unwrap();
        }
        let src = Loc::Local(root.join("source"));
        let dest = "/Hdd1/GOD/1234ABCD";
        ftp.reuse_checksums = true;
        let cancelled = AtomicBool::new(false);
        let ctl1 = Ctl {
            cancelled: &|| cancelled.load(Ordering::Relaxed),
            progress: &|_, what| {
                if what.ends_with("Data0008") {
                    cancelled.store(true, Ordering::Relaxed)
                }
            },
        };
        assert!(send(&mut ftp, &src, "game", dest, false, &ctl1).is_err());
        let sent = ctl(|ctl| send(&mut ftp, &src, "game", dest, false, ctl)).unwrap();
        assert_eq!((sent.reused, sent.files, sent.checksum_verified), (8, 1, 1));
        let sent = ctl(|ctl| send(&mut ftp, &src, "game", dest, false, ctl)).unwrap();
        assert_eq!((sent.reused, sent.files), (9, 0));
    }

    #[test]
    fn legacy_receipt_needs_fresh_verification_before_reuse() {
        use std::fs;
        let (root, _server, mut ftp) = fixture("legacy_receipt", fake::Quirks::default());
        let dest = "/Hdd1/GOD/ABC12345";
        let src = Loc::Local(root.join("source"));
        let disk = root.join("server/Hdd1/GOD/ABC12345");
        for base in [root.join("source/game"), disk.clone()] {
            fs::create_dir_all(base.join("00007000")).unwrap();
            fs::write(base.join("00007000/header"), b"abc").unwrap();
        }
        let receipt = disk.join("RustyBox.json");
        let legacy = serde_json::json!({
            "bytes":3, "sha1":"a9993e364706816aba3e25717850c26c9cd0d89d",
            "crc32":"352441C2","method":"sha1_readback","checked_at":1
        });
        let old = serde_json::json!({
            "application":"rustybox-god","version":1,"title_id":"ABC12345",
            "files":{"00007000/header":legacy,"00007000/other":legacy}
        });
        fs::write(&receipt, serde_json::to_vec(&old).unwrap()).unwrap();
        ftp.reuse_checksums = true;
        let run = |f: &mut Ftp| ctl(|c| send(f, &src, "game", dest, false, c));
        let first = run(&mut ftp).unwrap();
        assert_eq!(
            (first.files, first.reused, first.checksum_verified),
            (0, 0, 1)
        );
        let book: serde_json::Value = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
        let file = &book["files"]["00007000/header"];
        assert_eq!(book["version"], 2);
        assert_eq!(
            file["sha256"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(file.get("sha1").is_none());
        assert_eq!(file["method"], "sha256_readback");
        assert_eq!(book["files"]["00007000/other"], legacy);
        let next = run(&mut ftp).unwrap();
        assert_eq!((next.files, next.reused), (0, 1));

        // Ambiguous records must fail closed, even if the private copy still matches.
        let mut invalid = book;
        invalid["files"]["00007000/header"]["sha1"] = legacy["sha1"].clone();
        let bad = serde_json::to_vec(&invalid).unwrap();
        fs::write(&receipt, &bad).unwrap();
        assert!(run(&mut ftp).is_err());
        assert_eq!(fs::read(receipt).unwrap(), bad);
    }

    #[test]
    fn v1_manifest_is_still_readable_without_relabelling_the_digest() {
        let row: FileRecord = serde_json::from_value(serde_json::json!({
            "source":"game","destination":"/Hdd1/GOD/game","bytes":3,
            "source_sha1":"a9993e364706816aba3e25717850c26c9cd0d89d",
            "verification":"checksum_verified","attempts":1,"error":null
        }))
        .unwrap();
        assert!(row.source_sha1.is_some());
        assert!(row.source_sha256.is_none());
    }

    #[test]
    fn size_only_evidence_is_never_a_checksum_hit() {
        let (root, _server, mut ftp) = fixture("size_index", fake::Quirks::default());
        std::fs::create_dir_all(root.join("source/game/00007000")).unwrap();
        std::fs::write(root.join("source/game/00007000/header"), b"hello").unwrap();
        let src = Loc::Local(root.join("source"));
        let transfer = |f: &mut Ftp| {
            ctl(|ctl| send(f, &src, "game", "/Hdd1/GOD/ABC12345", false, ctl)).unwrap()
        };
        assert_eq!(transfer(&mut ftp).size_checked, 1);
        ftp.reuse_checksums = true;
        assert_eq!(transfer(&mut ftp).checksum_verified, 1);
        assert_eq!(transfer(&mut ftp).reused, 1);
        std::fs::remove_file(root.join("server/Hdd1/GOD/ABC12345/RustyBox.json")).unwrap();
        assert_eq!(transfer(&mut ftp).checksum_verified, 1);
    }

    #[test]
    fn retries_without_rest_and_persists_verified_evidence() {
        let (root, server, mut ftp) = fixture(
            "retry",
            fake::Quirks {
                reject_rest: true,
                append: true,
                fail_stor_once: true,
                ..Default::default()
            },
        );
        ftp.options.checksum_readback = true;
        ftp.source_ref = Some(SourceRef {
            provider: "romm".into(),
            item_id: "123".into(),
            file_id: Some("456".into()),
        });
        let src = Loc::Local(root.join("source"));
        let result =
            ctl(|c| send(&mut ftp, &src, "Data0000", "/Hdd1/GOD/Data0000", false, c)).unwrap();
        assert_eq!(result.retries, 1);
        assert_eq!(result.checksum_verified, 1);
        let m = manifest(&root);
        assert_eq!(m.state, "complete");
        assert_eq!(m.source_ref.unwrap().item_id, "123");
        assert_eq!(m.files[0].attempts, 2);
        let again =
            ctl(|c| send(&mut ftp, &src, "Data0000", "/Hdd1/GOD/Data0000", false, c)).unwrap();
        assert_eq!(again.skipped, 1);
        assert_eq!(ftp.read("/Hdd1/GOD/Data0000", 200, 3).unwrap(), vec![7; 3]);
        let steps = super::super::selftest(&Console {
            host: "127.0.0.1".into(),
            port: server.addr.port(),
            ..Default::default()
        });
        assert!(steps.iter().any(|s| !s.required && !s.ok));
        assert!(steps.iter().any(|s| s.name.contains("APPE") && s.ok));
        assert!(steps.iter().all(|s| !s.required || s.ok), "{steps:?}");
    }
    #[test]
    fn interrupted_data_connection_restarts_the_incomplete_file() {
        let (root, _, mut ftp) = fixture(
            "interrupted",
            fake::Quirks {
                drop_stor_once: true,
                ..Default::default()
            },
        );
        let src = Loc::Local(root.join("source"));
        let result =
            ctl(|c| send(&mut ftp, &src, "Data0000", "/Hdd1/Games/Data0000", false, c)).unwrap();
        assert_eq!(result.retries, 1);
        assert_eq!(
            std::fs::read(root.join("server/Hdd1/Games/Data0000")).unwrap(),
            vec![7u8; 300000]
        );
        assert_eq!(manifest(&root).state, "complete");
        assert_eq!(manifest(&root).files[0].attempts, 2);
    }

    #[test]
    fn only_a_verified_prefix_can_be_appended_without_rest() {
        for (name, append, xcrc, byte, expected) in [
            ("appe", true, true, 7, 125000),
            ("appe_retr", true, false, 7, 125000),
            ("appe_bad", true, true, 8, 0),
            ("appe_rejected", false, true, 7, 0),
        ] {
            let (root, _, mut ftp) = fixture(
                name,
                fake::Quirks {
                    append,
                    reject_rest: true,
                    xcrc,
                    ..Default::default()
                },
            );
            let dest = "/Hdd1/Data0000";
            let temp = paths::temporary(dest);
            std::fs::write(
                root.join("server").join(temp.trim_start_matches('/')),
                vec![byte; 125000],
            )
            .unwrap();
            let src = Loc::Local(root.join("source"));
            let result = ctl(|c| send(&mut ftp, &src, "Data0000", dest, false, c)).unwrap();
            assert_eq!(result.recovered_bytes, expected, "{name}");
            assert_eq!(result.bytes, 300000 - expected);
            assert_eq!(
                std::fs::read(root.join("server/Hdd1/Data0000")).unwrap(),
                vec![7; 300000]
            );
            assert_eq!(manifest(&root).files[0].resumed_bytes, expected);
            if expected > 0 {
                assert_eq!(result.checksum_verified, 1);
            }
        }
    }

    #[test]
    fn refuses_same_size_conflicts_and_records_failed_verification() {
        let (root, _, mut ftp) = fixture("conflict", Default::default());
        std::fs::write(root.join("server/Hdd1/Data0000"), vec![8u8; 300000]).unwrap();
        let src = Loc::Local(root.join("source"));
        let err =
            ctl(|c| send(&mut ftp, &src, "Data0000", "/Hdd1/Data0000", false, c)).unwrap_err();
        assert_eq!(err.to_box_error().error, "CHECKSUM_MISMATCH");
        assert_eq!(
            std::fs::read(root.join("server/Hdd1/Data0000")).unwrap(),
            vec![8u8; 300000]
        );
        assert_eq!(manifest(&root).state, "incomplete");
        let result = ctl(|c| send(&mut ftp, &src, "Data0000", "/Hdd1/Data0000", true, c)).unwrap();
        assert_eq!(result.files, 1);
    }
    #[test]
    fn corrupt_upload_is_not_promoted_and_retries_are_bounded() {
        let (root, _, mut ftp) = fixture(
            "corrupt",
            fake::Quirks {
                corrupt_upload: true,
                ..Default::default()
            },
        );
        ftp.options.checksum_readback = true;
        let src = Loc::Local(root.join("source"));
        assert!(ctl(|c| send(&mut ftp, &src, "Data0000", "/Hdd1/Data0000", false, c)).is_err());
        assert!(!root.join("server/Hdd1/Data0000").exists());
        assert_eq!(manifest(&root).files[0].verification, "incomplete");
        let (root, _, mut ftp) = fixture(
            "bounded",
            fake::Quirks {
                fail_all_stores: true,
                ..Default::default()
            },
        );
        let src = Loc::Local(root.join("source"));
        assert!(ctl(|c| send(&mut ftp, &src, "Data0000", "/Hdd1/Data0000", false, c)).is_err());
        assert_eq!(manifest(&root).files[0].attempts, 3);
    }
    #[test]
    fn insufficient_space_blocks_before_any_upload() {
        let (root, _, mut ftp) = fixture(
            "capacity",
            fake::Quirks {
                available_bytes: Some(100),
                ..Default::default()
            },
        );
        ftp.options.minimum_free_bytes = 0;
        let src = Loc::Local(root.join("source"));
        let e =
            ctl(|c| send(&mut ftp, &src, "Data0000", "/Hdd1/New/Data0000", false, c)).unwrap_err();
        assert_eq!(e.to_box_error().error, "CONSOLE_CAPACITY");
        assert!(!root.join("server/Hdd1/New").exists());
    }

    #[test]
    fn invalid_tree_has_no_remote_side_effects() {
        let (root, _, mut ftp) = fixture("preflight", Default::default());
        std::fs::write(root.join("source").join("x".repeat(43)), b"bad").unwrap();
        let src = Loc::Local(root.join("source"));
        assert!(ctl(|c| send(&mut ftp, &src, "", "/Hdd1/NewGame", false, c)).is_err());
        assert!(!root.join("server/Hdd1/NewGame").exists());
    }
}
