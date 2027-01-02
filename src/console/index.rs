//! A console-side, versioned evidence index. Cached claims never replace live checks.
use super::{
    Console, TestStep,
    deployment::Manifest,
    ftp::{Entry, Ftp, file_name, ftp_path, parent},
    paths,
};
use crate::{convert::Ctl, error::Error, jobs::now};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};
const LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Space {
    pub drive: String,
    pub free_bytes: Option<u64>,
    pub measured: u64,
    pub method: String,
    pub detail: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Confirmation {
    pub destination: String,
    pub expected_bytes: u64,
    pub observed_bytes: Option<u64>,
    pub state: String,
    pub checked: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Index {
    pub application: String,
    pub version: u32,
    pub updated: u64,
    pub selftest_at: Option<u64>,
    pub steps: Vec<TestStep>,
    pub rest_supported: Option<bool>,
    pub features: Option<String>,
    pub revision: Option<String>,
    pub storage_report: Option<String>,
    pub capabilities_checked: Option<u64>,
    pub space: Vec<Space>,
    pub deployments: Vec<Manifest>,
    pub confirmations: Vec<Confirmation>,
    pub remote_synced_at: Option<u64>,
}
impl Index {
    /// Historical checksum evidence only. A fresh listing can disprove it but never proves a checksum.
    pub fn mark_verified(&self, games: &mut [super::ConsoleGame]) {
        let confirmed: HashMap<_, _> = self
            .confirmations
            .iter()
            .filter(|c| c.state == "size_confirmed" && c.observed_bytes == Some(c.expected_bytes))
            .map(|c| (c.destination.to_ascii_lowercase(), c.expected_bytes))
            .collect();
        let checked: HashMap<_, _> = self
            .deployments
            .iter()
            .flat_map(|m| &m.files)
            .filter(|f| f.verification == "checksum_verified" && f.error.is_none())
            .map(|f| (f.destination.to_ascii_lowercase(), f.bytes))
            .filter(|(path, n)| confirmed.get(path) == Some(n))
            .collect();
        for pkg in games.iter_mut().flat_map(|g| &mut g.packages) {
            let path = pkg.path.to_ascii_lowercase();
            let covered = |files: &HashMap<String, u64>| {
                pkg.health.is_none()
                    && pkg.bytes > 0
                    && pkg.data_parts.is_some_and(|parts| {
                        parts <= 10000
                            && (0..parts).try_fold(*files.get(&path).unwrap_or(&0), |sum, i| {
                                sum.checked_add(*files.get(&format!("{path}.data/data{i:04}"))?)
                            }) == Some(pkg.bytes)
                            && files.contains_key(&path)
                    })
            };
            pkg.verified_at_upload = covered(&checked);
            pkg.size_confirmed = covered(&confirmed);
        }
    }
}

impl Default for Index {
    fn default() -> Self {
        Self {
            application: "rustybox".into(),
            version: 1,
            updated: 0,
            selftest_at: None,
            steps: vec![],
            rest_supported: None,
            features: None,
            revision: None,
            storage_report: None,
            capabilities_checked: None,
            space: vec![],
            deployments: vec![],
            confirmations: vec![],
            remote_synced_at: None,
        }
    }
}
pub fn local_path(root: &Path, id: u32) -> PathBuf {
    root.join(format!("console-{id}-index.json"))
}
pub fn remote_path(c: &Console) -> String {
    let drive = ftp_path(&c.game_paths[0])
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or("Hdd1")
        .to_string();
    format!("/{drive}/RustyBox/index.json")
}
fn decode(bytes: &[u8]) -> Result<Index, Error> {
    let index: Index = serde_json::from_slice(bytes)?;
    if index.application != "rustybox" || index.version != 1 {
        return Err(Error::conflict(
            "Unrecognized console index; refusing to overwrite it",
        ));
    }
    Ok(index)
}
pub fn load(root: &Path, id: u32) -> Result<Option<Index>, Error> {
    match std::fs::read(local_path(root, id)) {
        Ok(bytes) => Ok(Some(decode(&bytes)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn save(root: &Path, id: u32, index: &Index) -> Result<(), Error> {
    std::fs::create_dir_all(root)?;
    let path = local_path(root, id);
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, serde_json::to_vec_pretty(index)?)?;
    std::fs::rename(temp, path)?;
    Ok(())
}
pub fn record_selftest(root: &Path, id: u32, steps: &[TestStep]) -> Result<(), Error> {
    let mut index = load(root, id)?.unwrap_or_default();
    index.steps = steps.to_vec();
    index.selftest_at = Some(now());
    index.updated = now();
    save(root, id, &index)
}
fn read(ftp: &mut Ftp, path: &str) -> Result<Option<Index>, Error> {
    let Some(stat) = ftp.stat(path)? else {
        return Ok(None);
    };
    if stat.is_dir || stat.name != file_name(path) || stat.size > LIMIT {
        return Err(Error::conflict(
            "Console index has an unexpected name, is a directory or exceeds 8 MiB",
        ));
    }
    let bytes = ftp.read(path, 0, stat.size + 1)?;
    if bytes.len() as u64 != stat.size {
        return Err(Error::conflict("Console index changed during read"));
    }
    Ok(Some(decode(&bytes)?))
}
fn upload(ftp: &mut Ftp, path: &str, index: &Index) -> Result<(), Error> {
    let bytes = serde_json::to_vec(index)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Error::validation("Console index exceeds 8 MiB"));
    }
    let temp = format!("{path}.part");
    let backup = format!("{path}.old");
    // Check ownership/schema of both slots before modifying either.
    let old = read(ftp, path)?;
    let previous = read(ftp, &backup)?;
    // Never clobber an unrelated file occupying the staging slot.
    read(ftp, &temp)?;
    ftp.store_start(&temp)?;
    ftp.store_write(&bytes)?;
    ftp.store_finish()?;
    let mut got = Vec::new();
    ftp.read_to(&temp, 0, &mut got, &mut |_| Ok(()))?;
    if got != bytes {
        return Err(Error::backend(
            "Console index readback differs; previous index is preserved",
        ));
    }
    if old.is_some() {
        if previous.is_some() {
            ftp.delete_file(&backup)?;
        }
        ftp.rename(path, &backup)?;
    }
    if let Err(e) = ftp.rename(&temp, path) {
        let _ = ftp.reconnect();
        if old.is_some() || previous.is_some() {
            let _ = ftp.rename(&backup, path);
        }
        return Err(e);
    }
    // Keep the previous valid generation for recovery after a later interrupted update.
    Ok(())
}
fn allowed(c: &Console, path: &str) -> bool {
    let path = ftp_path(path).to_ascii_lowercase();
    c.game_paths.iter().any(|root| {
        let root = ftp_path(root).to_ascii_lowercase();
        path == root || path.starts_with(&format!("{root}/"))
    })
}

/// Import previous evidence, probe optional capabilities, re-list expected files, then
/// publish a fresh snapshot. No cached path is ever used for deletion or execution.
pub fn refresh(ftp: &mut Ftp, c: &Console, root: &Path, ctl: &Ctl) -> Result<Index, Error> {
    ctl.check()?;
    let path = remote_path(c);
    paths::validate(&path)?;
    let mut index = load(root, c.id)?.unwrap_or_default();
    let prior = match read(ftp, &path)? {
        Some(i) => Some(i),
        None => read(ftp, &format!("{path}.old"))?,
    };
    if let Some(prior) = prior {
        if prior.selftest_at > index.selftest_at {
            index.selftest_at = prior.selftest_at;
            index.steps = prior.steps;
        }
        index.deployments.extend(prior.deployments);
    }
    let records = root.join("deployments").join(c.id.to_string());
    match std::fs::read_dir(records) {
        Ok(entries) => {
            for entry in entries {
                let p = entry?.path();
                if p.extension().is_some_and(|e| e == "json") {
                    index
                        .deployments
                        .push(serde_json::from_slice(&std::fs::read(p)?)?);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    // Different discs share one title directory. Merge evidence by exact file path,
    // retaining file-level timestamps/provenance instead of discarding earlier discs.
    let mut grouped =
        BTreeMap::<String, (Manifest, BTreeMap<String, super::deployment::FileRecord>)>::new();
    for manifest in std::mem::take(&mut index.deployments) {
        let key = ftp_path(&manifest.destination).to_ascii_lowercase();
        let (summary, files) = grouped
            .entry(key)
            .or_insert_with(|| (manifest.clone(), BTreeMap::new()));
        summary.updated = summary.updated.max(manifest.updated);
        for mut file in manifest.files {
            if file.recorded_at_ns == 0 {
                file.recorded_at_ns = manifest.updated.saturating_mul(1_000_000_000);
            }
            if file.source_ref.is_none() {
                file.source_ref = manifest.source_ref.clone();
            }
            let key = ftp_path(&file.destination).to_ascii_lowercase();
            if files
                .get(&key)
                .is_none_or(|old| file.recorded_at_ns >= old.recorded_at_ns)
            {
                files.insert(key, file);
            }
        }
    }
    index.deployments = grouped
        .into_values()
        .map(|(mut summary, files)| {
            summary.files = files.into_values().collect();
            summary.state = if summary.files.iter().all(|f| {
                matches!(
                    f.verification.as_str(),
                    "checksum_verified" | "size_checked"
                )
            }) {
                "complete"
            } else {
                "incomplete"
            }
            .into();
            summary.source_ref = summary
                .files
                .first()
                .and_then(|f| f.source_ref.clone())
                .filter(|r| {
                    summary
                        .files
                        .iter()
                        .all(|f| f.source_ref.as_ref() == Some(r))
                });
            summary
        })
        .collect();
    // Test on a new channel, even if a previous session cached REST as unsupported.
    ftp.reconnect()?;
    index.rest_supported = Some(ftp.probe_restart()?);
    index.capabilities_checked = Some(now());
    index.features = ftp.diagnostic("FEAT")?;
    index.revision = ftp.diagnostic("SITE REVISION")?;
    index.storage_report = ftp.diagnostic("SITE STORAGEINFO")?;
    index.space.clear();
    let mut drives = BTreeMap::new();
    for game_path in &c.game_paths {
        let normalized = ftp_path(game_path);
        let drive = normalized
            .trim_start_matches('/')
            .split('/')
            .next()
            .unwrap_or("Hdd1")
            .to_string();
        drives.insert(drive.clone(), drive);
    }
    for drive in drives.values() {
        ctl.check()?;
        let (free, detail) = ftp.free_space(drive)?;
        index.space.push(Space {
            drive: drive.clone(),
            free_bytes: free,
            measured: now(),
            method: "SITE DRIVEBYTESFREE".into(),
            detail,
        });
    }
    index.confirmations.clear();
    let mut listings = HashMap::<String, Vec<Entry>>::new();
    for m in &index.deployments {
        for f in &m.files {
            ctl.check()?;
            if !allowed(c, &f.destination) || paths::validate(&f.destination).is_err() {
                index.confirmations.push(Confirmation {
                    destination: f.destination.clone(),
                    expected_bytes: f.bytes,
                    observed_bytes: None,
                    state: "outside_configured_games_paths".into(),
                    checked: now(),
                });
                continue;
            }
            let folder = parent(&f.destination);
            if !listings.contains_key(&folder) {
                let listing = match ftp.list(&folder) {
                    Ok(l) => l,
                    Err(Error::NotFound(_)) => vec![],
                    Err(e) => return Err(e),
                };
                listings.insert(folder.clone(), listing);
            }
            let observed = listings[&folder]
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(file_name(&f.destination)) && !e.is_dir)
                .map(|e| e.size);
            let state = match observed {
                None => "missing",
                Some(n) if n != f.bytes => "size_mismatch",
                _ => "size_confirmed",
            };
            index.confirmations.push(Confirmation {
                destination: f.destination.clone(),
                expected_bytes: f.bytes,
                observed_bytes: observed,
                state: state.into(),
                checked: now(),
            });
        }
    }
    index.updated = now();
    save(root, c.id, &index)?;
    let mut remote = index.clone();
    remote.remote_synced_at = Some(now());
    upload(ftp, &path, &remote)?;
    index.remote_synced_at = remote.remote_synced_at;
    save(root, c.id, &index)?;
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::super::{deployment, fake};
    use super::*;
    fn ctl<T>(f: impl FnOnce(&Ctl) -> T) -> T {
        f(&Ctl {
            cancelled: &|| false,
            progress: &|_, _| {},
        })
    }
    #[test]
    fn refresh_imports_remote_evidence_rechecks_files_and_space_without_trusting_cached_completion()
    {
        let root = std::env::temp_dir().join(format!("rustybox_index_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("server/Hdd1")).unwrap();
        std::fs::create_dir_all(root.join("source")).unwrap();
        std::fs::write(root.join("source/header"), b"header bytes").unwrap();
        let server = fake::start_with(
            &root.join("server"),
            "xbox",
            "xbox",
            fake::Quirks {
                reject_rest: true,
                xcrc: true,
                no_space_reporting: false,
                ..Default::default()
            },
        )
        .unwrap();
        let c = Console {
            id: 1,
            host: "127.0.0.1".into(),
            port: server.addr.port(),
            ..Default::default()
        };
        let mut ftp = c.connect().unwrap();
        ftp.manifest_dir = Some(root.join("config/deployments/1"));
        let src = crate::transfer::Loc::Local(root.join("source"));
        let sent = ctl(|ctl| {
            deployment::send(
                &mut ftp,
                &src,
                "header",
                "/Hdd1/Games/Test/header",
                false,
                ctl,
            )
        })
        .unwrap();
        assert_eq!(sent.checksum_verified, 1);
        let steps = vec![TestStep {
            name: "Connect".into(),
            ok: true,
            detail: "ok".into(),
            ms: 1,
            required: true,
        }];
        record_selftest(&root.join("config"), 1, &steps).unwrap();
        let first = ctl(|ctl| refresh(&mut ftp, &c, &root.join("config"), ctl)).unwrap();
        assert_eq!(first.rest_supported, Some(false));
        assert_eq!(first.space[0].free_bytes, Some(1_000_000_000_000));
        assert!(first.features.unwrap().contains("XCRC"));
        assert_eq!(
            first.deployments[0].files[0].verification_method.as_deref(),
            Some("ftp_xcrc")
        );
        assert_eq!(first.confirmations[0].state, "size_confirmed");
        assert!(root.join("server/Hdd1/RustyBox/index.json").exists());
        std::fs::remove_file(root.join("server/Hdd1/Games/Test/header")).unwrap();
        // Empty local cache: import console evidence, but missing files stay missing.
        let imported = ctl(|ctl| refresh(&mut ftp, &c, &root.join("fresh-config"), ctl)).unwrap();
        assert_eq!(imported.steps.len(), 1);
        assert_eq!(imported.confirmations[0].state, "missing");
        assert!(root.join("server/Hdd1/RustyBox/index.json.old").exists());
        // Foreign/corrupted index is never overwritten.
        std::fs::write(
            root.join("server/Hdd1/RustyBox/index.json"),
            b"foreign data",
        )
        .unwrap();
        assert!(ctl(|ctl| refresh(&mut ftp, &c, &root.join("fresh-config"), ctl)).is_err());
        assert_eq!(
            std::fs::read(root.join("server/Hdd1/RustyBox/index.json")).unwrap(),
            b"foreign data"
        );
    }
}
