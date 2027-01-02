//! Validate the bytes of matched packages without extracting or executing them.
use super::*;
use crate::{fsops, jobs::now};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Read},
    path::Path,
};

const LIMIT: u64 = 128 * 1024 * 1024;
#[derive(Default, Deserialize, Serialize)]
pub(super) struct Report {
    pub checked: u64,
    pub scope: String,
    pub catalog: Option<i64>,
    pub files: HashMap<String, Check>,
    #[serde(default)]
    pub health: Option<Health>,
}

// One file may have several catalog entries with different install targets.
// Keep each result for installation but report affected paths only once.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Health {
    pub paths: usize,
    pub warnings: usize,
    pub affected: usize,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Check {
    pub sha256: Option<String>,
    pub problem: Option<String>,
}

impl Report {
    pub fn read(dir: &Path) -> Self {
        fs::read(dir.join("content-checks.json"))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }
    pub fn save(&mut self, dir: &Path) -> Result<(), Error> {
        self.checked = now();
        fsops::write_private(&dir.join("content-checks.json"), &serde_json::to_vec(self)?)
    }
}

pub(super) fn inspect(
    root: &Path,
    rel: &str,
    size: i64,
    mtime: i64,
    paths: &[String],
    patch: Option<&Path>,
) -> Check {
    match validate(root, rel, size, mtime, paths, patch) {
        Ok(hash) => Check {
            sha256: Some(hash),
            problem: None,
        },
        Err(e) => Check {
            sha256: None,
            problem: Some(e.to_string()),
        },
    }
}

fn validate(
    root: &Path,
    rel: &str,
    size: i64,
    mtime: i64,
    paths: &[String],
    patch: Option<&Path>,
) -> Result<String, Error> {
    let file = fs::File::open(fsops::contained(root, rel)?)?;
    let m = file.metadata()?;
    if !m.is_file() || m.len() != size as u64 || library::scan::mtime_secs(&m) != mtime {
        return Err(Error::validation("File changed during indexing"));
    }
    if size == 0 {
        return Err(Error::validation("Empty local file"));
    }
    if m.len() > LIMIT {
        return Err(Error::validation(
            "Archive larger than the 128 MiB validation limit",
        ));
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() != size as usize {
        return Err(Error::validation("Incomplete read"));
    }
    if let Some(path) = patch {
        if fs::read(path)? != bytes {
            return Err(Error::validation("Different from the cached Xenia patch"));
        }
    } else {
        check_package(&bytes, rel, paths)?;
    }
    Ok(downloads::digest(&bytes))
}

fn check_package(bytes: &[u8], rel: &str, paths: &[String]) -> Result<(), Error> {
    if rel.to_ascii_lowercase().ends_with(".xex") {
        return check_xex(bytes);
    }
    if bytes.starts_with(b"Rar!\x1a\x07") {
        return Err(Error::validation(
            "RAR archive labeled ZIP. Requires manual review",
        ));
    }
    if bytes.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return Err(Error::validation(
            "7z archive labeled ZIP. Requires manual review",
        ));
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| Error::validation("Unreadable ZIP directory"))?;
    if zip.len() > 2048 {
        return Err(Error::validation("Too many ZIP entries"));
    }
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut remaining = LIMIT;
    for i in 0..zip.len() {
        let mut f = zip
            .by_index(i)
            .map_err(|_| Error::validation("Unreadable ZIP entry"))?;
        let name = f
            .name()
            .map_err(|_| Error::validation("Invalid ZIP entry name"))?
            .replace('\\', "/");
        if f.enclosed_name().is_none()
            || f.is_symlink()
            || name.contains(':')
            || name
                .trim_end_matches('/')
                .split('/')
                .any(|p| matches!(p, "" | "." | ".."))
            || !seen.insert(name.to_ascii_lowercase())
        {
            return Err(Error::validation("Unsafe or duplicate ZIP path"));
        }
        if f.is_dir() {
            continue;
        }
        let size = f.size();
        remaining = remaining
            .checked_sub(size)
            .ok_or_else(|| Error::validation("Expanded ZIP exceeds 128 MiB"))?;
        // Reading through EOF also checks the ZIP CRC. Bound actual output even for bad headers.
        let mut head = [0; 24];
        let n = size.min(head.len() as u64) as usize;
        f.read_exact(&mut head[..n])?;
        let read = std::io::copy(&mut f.take(size - n as u64 + 1), &mut std::io::sink())?;
        if read + n as u64 != size {
            return Err(Error::validation("ZIP member size mismatch"));
        }
        if name.to_ascii_lowercase().ends_with(".xex") {
            check_xex(&head[..n])?
        }
        // Ignore the Aurora skins pack's instruction marker only when
        // explicit skin filenames are selected. Other empty files still fail.
        if size == 0
            && name.rsplit('/').next() == Some("1.MOVE TO SKINS FOLDER IN AURORA")
            && paths.len() > 1
            && paths
                .iter()
                .all(|p| p.to_ascii_lowercase().ends_with(".xzp"))
        {
            continue;
        }
        if size > 0 {
            names.push(name)
        } else {
            return Err(Error::validation("Empty ZIP member"));
        }
    }
    if names.is_empty() {
        return Err(Error::validation("No files in ZIP"));
    }
    names.sort();
    let targets: Vec<_> = paths.iter().map(|p| p.replace('\\', "/")).collect();
    install::map_files(&targets, &names)?;
    Ok(())
}

fn check_xex(bytes: &[u8]) -> Result<(), Error> {
    if bytes.len() < 24 || !bytes.starts_with(b"XEX2") {
        return Err(Error::validation("Missing or truncated XEX2 header"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn archive(name: &str, content: &[u8]) -> Vec<u8> {
        bundle(&[(name, content)])
    }
    fn bundle(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for &(name, content) in files {
            z.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            z.write_all(content).unwrap();
        }
        z.finish().unwrap().into_inner()
    }
    #[test]
    fn identified_archive_formats_and_marker_rules() {
        for (magic, label) in [(b"Rar!\x1a\x07", "RAR"), (b"7z\xbc\xaf\x27\x1c", "7z")] {
            let err = check_package(magic, "app.zip", &[]).unwrap_err();
            assert!(err.to_string().contains(label));
        }
        let paths = ["skins/a.xzp".into(), "skins/b.xzp".into()];
        let skins = |empty| bundle(&[(empty, b""), ("folder/b.xzp", b"b"), ("folder/a.xzp", b"a")]);
        let with_marker = skins("folder/1.MOVE TO SKINS FOLDER IN AURORA");
        assert!(check_package(&with_marker, "pack.zip", &paths).is_ok());
        assert!(check_package(&with_marker, "pack.zip", &["skins/".into()]).is_err());
        assert!(check_package(&skins("other"), "pack.zip", &paths).is_err());
        assert!(check_package(&skins("folder/A.XZP"), "pack.zip", &paths).is_err());
    }

    #[test]
    fn validates_local_packages_without_unpacking() {
        let paths = vec!["Aurora/Trainer.xex".into()];
        let exe = b"XEX2 sample executable header";
        for data in [
            vec![],
            archive("../out.xex", exe),
            archive("Trainer.xex", b"bad"),
            archive("only.txt", b"notes"),
        ] {
            assert!(check_package(&data, "Trainer.zip", &paths).is_err());
        }
        let mut good = archive("Trainer.xex", exe);
        assert!(check_package(&good, "Trainer.zip", &paths).is_ok());
        let i = good.windows(4).position(|s| s == b"XEX2").unwrap();
        good[i + 6] ^= 1;
        assert!(check_package(&good, "Trainer.zip", &paths).is_err());
    }
}
