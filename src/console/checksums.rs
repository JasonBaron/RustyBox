//! A title receipt is a hint only. No command path ever comes from the console JSON.
//! The private copy also binds source hashes to local filesystem identities.
use super::{
    ftp::{Ftp, file_name},
    is_title_id, paths,
};
use crate::{error::Error, transfer::Loc, xbox::xiso::audit::hex};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::PathBuf};

const NAME: &str = "RustyBox.json";
const LIMIT: u64 = 1024 * 1024;
pub fn reserved(name: &str) -> bool {
    [NAME, "RustyBox.json.part", "RustyBox.json.old"]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
}

// Never infer source identity from the remote file's size or from a seconds-only mtime.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Stamp {
    dev: u64,
    ino: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}
#[cfg(unix)]
pub fn stamp(src: &Loc, path: &str, bytes: u64) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let m = src.local_path(path)?.metadata().ok()?;
    (m.is_file() && m.len() == bytes).then(|| Stamp {
        dev: m.dev(),
        ino: m.ino(),
        modified: (m.mtime(), m.mtime_nsec()),
        changed: (m.ctime(), m.ctime_nsec()),
    })
}
#[cfg(not(unix))]
pub fn stamp(_: &Loc, _: &str, _: u64) -> Option<Stamp> {
    None
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Entry {
    bytes: u64,
    // Legacy entries survive multi-disc merges but never authorize a fast skip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sha1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    crc32: String,
    method: String,
    checked_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stamp: Option<Stamp>,
}
impl Entry {
    fn public(&self) -> Self {
        Self {
            stamp: None,
            ..self.clone()
        }
    }
    fn valid_hash(&self, version: u32) -> bool {
        let (hash, len) = match (&self.sha1, &self.sha256) {
            (Some(v), None) if self.method != "sha256_readback" => (v, 40),
            (None, Some(v)) if version == 2 && self.method != "sha1_readback" => (v, 64),
            _ => return false,
        };
        hash.len() == len && hash.bytes().all(|c| c.is_ascii_hexdigit())
    }
    fn verified(&self) -> bool {
        matches!(self.method.as_str(), "ftp_xcrc" | "sha256_readback")
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Book {
    application: String,
    version: u32,
    title_id: String,
    files: BTreeMap<String, Entry>,
}
impl Book {
    fn decode(bytes: &[u8], title: &str) -> Result<Self, Error> {
        let b: Self = serde_json::from_slice(bytes)?;
        if b.application != "rustybox-god"
            || !matches!(b.version, 1 | 2)
            || b.title_id != title
            || b.files.iter().any(|(rel, e)| {
                rel.starts_with('/')
                    || rel.contains('\\')
                    || rel.split('/').any(|v| matches!(v, "" | "." | ".."))
                    || !e.valid_hash(b.version)
                    || e.crc32.len() != 8
                    || u32::from_str_radix(&e.crc32, 16).is_err()
            })
        {
            return Err(Error::conflict(
                "Unrecognized title checksum index. Existing file preserved.",
            ));
        }
        Ok(b)
    }
}

pub struct Cache {
    path: Option<PathBuf>,
    remote: String,
    local: Book,
    prior: Option<Book>,
    touched: Vec<String>,
}
fn read(ftp: &mut Ftp, path: &str, title: &str) -> Result<Option<Book>, Error> {
    let Some(s) = ftp.stat(path)? else {
        return Ok(None);
    };
    if s.is_dir || s.name != file_name(path) || s.size > LIMIT {
        return Err(Error::conflict(format!(
            "Unexpected checksum index at {path}"
        )));
    }
    let data = ftp.read(path, 0, s.size + 1)?;
    if data.len() as u64 != s.size {
        return Err(Error::backend("Short read of checksum index"));
    }
    Ok(Some(Book::decode(&data, title)?))
}
impl Cache {
    pub fn open(ftp: &mut Ftp, dest: &str, enabled: bool) -> Result<Self, Error> {
        let title = file_name(dest).to_ascii_uppercase();
        let remote = format!("{dest}/{NAME}");
        let path = ftp
            .manifest_dir
            .as_ref()
            .filter(|_| enabled && is_title_id(&title))
            .map(|dir| {
                dir.join("checksums").join(format!(
                    "{}.json",
                    hex(&Sha256::digest(dest.to_ascii_lowercase().as_bytes()))
                ))
            });
        let mut local = Book {
            application: "rustybox-god".into(),
            version: 2,
            title_id: title.clone(),
            files: BTreeMap::new(),
        };
        let mut prior = None;
        if let Some(path) = &path {
            paths::validate(&format!("{remote}.part"))?;
            if let Ok(bytes) = fs::read(path)
                && let Ok(b) = Book::decode(&bytes, &title)
            {
                local = b;
                local.version = 2;
            }
            prior = read(ftp, &remote, &title)?;
            // Validate every artifact before changing anything. A partial upload
            // is never the authority, even when it happens to parse.
            let old = format!("{remote}.old");
            let part = format!("{remote}.part");
            let backup = read(ftp, &old, &title)?;
            let pending = read(ftp, &part, &title)?;
            if let Some(book) = backup {
                if prior.is_none() {
                    ftp.rename(&old, &remote)?;
                    prior = Some(book);
                } else {
                    ftp.delete_file(&old)?;
                }
            }
            if pending.is_some() {
                ftp.delete_file(&part)?;
            }
        }
        Ok(Self {
            path,
            remote,
            local,
            prior,
            touched: Vec::new(),
        })
    }
    pub fn hashes(&self, rel: &str, stamp: &Option<Stamp>, bytes: u64) -> Option<(String, u32)> {
        let entry = self.local.files.get(rel)?;
        (stamp.is_some() && entry.stamp == *stamp && entry.bytes == bytes).then_some((
            entry.sha256.clone()?,
            u32::from_str_radix(&entry.crc32, 16).ok()?,
        ))
    }
    pub fn matches(&self, rel: &str, bytes: u64, sha256: &str, crc: u32) -> bool {
        let Some(entry) = self.local.files.get(rel) else {
            return false;
        };
        entry.verified()
            && entry.bytes == bytes
            && entry.sha256.as_deref() == Some(sha256)
            && entry.crc32 == format!("{crc:08X}")
            && self.prior.as_ref().and_then(|p| p.files.get(rel)) == Some(&entry.public())
    }
    fn save(&self) -> Result<(), Error> {
        if let Some(path) = &self.path {
            fs::create_dir_all(path.parent().unwrap())?;
            let tmp = path.with_extension("tmp");
            fs::write(&tmp, serde_json::to_vec(&self.local)?)?;
            fs::rename(tmp, path)?;
        }
        Ok(())
    }
    pub fn invalidate(&mut self, rel: &str) -> Result<(), Error> {
        if self.local.files.remove(rel).is_some() {
            self.save()?;
        }
        Ok(())
    }
    pub fn forget(&mut self, rel: &str) -> Result<(), Error> {
        self.invalidate(rel)?;
        self.touched.push(rel.to_string());
        Ok(())
    }
    pub fn record(
        &mut self,
        rel: &str,
        bytes: u64,
        sha256: &str,
        crc: u32,
        method: &str,
        stamp: Option<Stamp>,
    ) -> Result<(), Error> {
        if self.path.is_none() {
            return Ok(());
        }
        let entry = if method == "saved_index" {
            let old = self.local.files.get(rel).expect("matched local record");
            Entry {
                stamp,
                ..old.clone()
            }
        } else {
            Entry {
                bytes,
                sha1: None,
                sha256: Some(sha256.into()),
                crc32: format!("{crc:08X}"),
                method: method.into(),
                checked_at: crate::jobs::now(),
                stamp,
            }
        };
        self.touched.push(rel.to_string());
        if self.local.files.get(rel) == Some(&entry) {
            return Ok(());
        }
        self.local.files.insert(rel.to_string(), entry);
        self.save()
    }
    pub fn publish(&mut self, ftp: &mut Ftp) -> Result<(), Error> {
        if self.path.is_none() || self.touched.is_empty() {
            return Ok(());
        }
        let mut next = self.prior.clone().unwrap_or_else(|| Book {
            files: BTreeMap::new(),
            ..self.local.clone()
        });
        next.version = 2;
        for name in &self.touched {
            if let Some(entry) = self.local.files.get(name) {
                next.files.insert(name.clone(), entry.public());
            } else {
                next.files.remove(name);
            }
        }
        if (self.prior.is_none() && next.files.is_empty()) || self.prior.as_ref() == Some(&next) {
            return Ok(());
        }
        let path = &self.remote;
        let tmp = format!("{path}.part");
        let old = format!("{path}.old");
        let bytes = serde_json::to_vec_pretty(&next)?;
        if bytes.len() as u64 > LIMIT {
            return Err(Error::validation("Title checksum index exceeds 1 MiB"));
        }
        if read(ftp, path, &next.title_id)? != self.prior
            || ftp.stat(&tmp)?.is_some()
            || ftp.stat(&old)?.is_some()
        {
            return Err(Error::conflict(format!(
                "Index changed or prior temporary file exists at {path}. Review before retrying."
            )));
        }
        ftp.store_start(&tmp)?;
        ftp.store_write(&bytes)?;
        ftp.store_finish()?;
        if ftp.read(&tmp, 0, bytes.len() as u64 + 1)? != bytes {
            return Err(Error::backend("Title checksum index readback failed"));
        }
        if self.prior.is_some() {
            ftp.rename(path, &old)?;
        }
        if let Err(e) = ftp.rename(&tmp, path) {
            if self.prior.is_some() {
                let _ = ftp.reconnect();
                let _ = ftp.rename(&old, path);
            }
            return Err(e);
        }
        if self.prior.is_some() {
            ftp.delete_file(&old)?;
        }
        self.touched.clear();
        self.prior = Some(next);
        Ok(())
    }
}
