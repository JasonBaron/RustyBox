use super::*;
use std::io::{Cursor, Read};
use std::process::{Command, Stdio};

pub type Files = BTreeMap<String, Vec<u8>>;

fn add(files: &mut Files, path: &str, data: Vec<u8>) -> Result<(), Error> {
    relative(path)?;
    if files.len() >= 1500 || files.keys().any(|p| p.eq_ignore_ascii_case(path)) {
        return Err(Error::validation("Duplicate FATX name or too many files"));
    }
    files.insert(path.into(), data);
    Ok(())
}

// Only read bytes from archive stdout. Never pass archive filenames to the
// shell, filesystem or an extraction directory. Bound both output and time.
fn seven(file: &Path, list: bool, limit: usize) -> Result<Vec<u8>, Error> {
    // Bound decoder CPU, memory and elapsed time for untrusted archives.
    let mut cmd = Command::new("timeout");
    cmd.args([
        "-k",
        "3",
        "100",
        "prlimit",
        "--cpu=90",
        "--as=805306368",
        "--",
        "7z",
    ]);
    if list {
        cmd.args(["l", "-slt", "-ba"]);
    } else {
        cmd.args(["x", "-so", "-bd"]);
    }
    // Accept only 7z containers. Do not auto-detect disk images or XZ files.
    // The decoder does not need the server's credentials or environment.
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args(["-t7z", "-p-", "-mmt=1", "--"])
        .arg(file)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|_| Error::backend("7z is required to read 7z packages"))?;
    let mut out = vec![];
    let result = child
        .stdout
        .take()
        .unwrap()
        .take(limit as u64 + 1)
        .read_to_end(&mut out);
    if result.is_err() || out.len() > limit {
        let _ = child.kill();
    }
    if !child.wait()?.success() || out.len() > limit || result.is_err() {
        return Err(Error::validation(
            "7z failed. Check size, encryption and archive integrity",
        ));
    }
    Ok(out)
}
fn archive(root: &Path, bytes: &[u8], folder: &str) -> Result<Files, Error> {
    if !bytes.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return Err(Error::validation("Expected a 7z package"));
    }
    let path = root.join("reading.7z");
    fsops::write_private(&path, bytes)?;
    let result = (|| {
        let list = String::from_utf8(seven(&path, true, 2 * 1024 * 1024)?)
            .map_err(|_| Error::validation("Invalid archive names"))?;
        let mut entries = vec![];
        let mut total = 0usize;
        for block in list.trim().split("\n\n") {
            let map: BTreeMap<_, _> = block.lines().filter_map(|l| l.split_once(" = ")).collect();
            let name = map
                .get("Path")
                .ok_or_else(|| Error::validation("No archive path"))?;
            relative(name)?;
            let attrs = map.get("Attributes").copied().unwrap_or("");
            if attrs.starts_with('D') || map.get("Folder") == Some(&"+") {
                continue;
            }
            if attrs.contains(" l")
                || map.keys().any(|k| k.contains("Link"))
                || map.get("Encrypted") == Some(&"+")
            {
                return Err(Error::validation(
                    "Links and encrypted files are unsupported",
                ));
            }
            let len = map
                .get("Size")
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|n| *n <= LIMIT - total)
                .ok_or_else(|| Error::validation("Expanded package exceeds 128 MiB"))?;
            let crc = if len == 0 {
                0
            } else {
                map.get("CRC")
                    .and_then(|s| u32::from_str_radix(s, 16).ok())
                    .ok_or_else(|| Error::validation("Missing file CRC"))?
            };
            entries.push((*name, len, crc));
            total += len;
        }
        if entries.len() > 1500 || total == 0 {
            return Err(Error::validation("Empty package or too many files"));
        }
        let wrapped = entries.iter().all(|(p, _, _)| {
            p.split_once('/')
                .is_some_and(|(d, _)| d.eq_ignore_ascii_case(folder))
        });
        let raw = seven(&path, false, total)?;
        if raw.len() != total {
            return Err(Error::validation("Archive length mismatch"));
        }
        let mut pos = 0;
        let mut files = Files::new();
        for (name, len, crc) in entries {
            let block = &raw[pos..pos + len];
            if crc32fast::hash(block) != crc {
                return Err(Error::validation("Archive order or CRC mismatch"));
            }
            let rel = if wrapped {
                name.split_once('/').unwrap().1
            } else {
                name
            };
            add(&mut files, rel, block.to_vec())?;
            pos += len;
        }
        Ok(files)
    })();
    let _ = fs::remove_file(path);
    result
}
pub(super) fn unpack(root: &Path, item: &Item, bytes: &[u8]) -> Result<Files, Error> {
    if item.category == "Skins" {
        if !bytes.starts_with(b"XUIZ") || bytes.len() < 8 {
            return Err(Error::validation("Invalid XUIZ skin header"));
        }
        return Ok(BTreeMap::from([(item.folder.clone(), bytes.to_vec())]));
    }
    if item.manager() || item.omni() {
        if !bytes.starts_with(b"XEX2") || bytes.len() < 24 {
            return Err(Error::validation("Invalid application XEX header"));
        }
        return Ok(BTreeMap::from([(
            item.filename().to_owned(),
            bytes.to_vec(),
        )]));
    }
    if item.bundled_series()
        || (item.source == "Local package"
            && item.filename().to_ascii_lowercase().ends_with(".zip"))
    {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|_| Error::validation("Unreadable package ZIP"))?;
        if zip.len() > 2000 {
            return Err(Error::validation("Too many ZIP entries"));
        }
        let mut files = Files::new();
        let mut remaining = LIMIT as u64;
        for i in 0..zip.len() {
            let f = zip
                .by_index(i)
                .map_err(|_| Error::validation("Unreadable ZIP entry"))?;
            if f.enclosed_name().is_none() || f.is_symlink() {
                return Err(Error::validation("Unsafe ZIP entry"));
            }
            if f.is_dir() {
                continue;
            }
            let path = f
                .name()
                .map_err(|_| Error::validation("Invalid ZIP entry name"))?
                .into_owned();
            relative(&path)?;
            let size = f.size();
            remaining = remaining
                .checked_sub(size)
                .ok_or_else(|| Error::validation("Expanded package exceeds 128 MiB"))?;
            let mut data = vec![];
            f.take(size + 1).read_to_end(&mut data)?;
            if data.len() as u64 != size {
                return Err(Error::validation("ZIP member length mismatch"));
            }
            add(&mut files, &path, data)?;
        }
        if files.is_empty() {
            return Err(Error::validation("Empty package ZIP"));
        }
        let wrapper = files
            .keys()
            .next()
            .unwrap()
            .split_once('/')
            .map(|(p, _)| p.to_string());
        if let Some(prefix) = wrapper
            && files.keys().all(|k| k.starts_with(&format!("{prefix}/")))
        {
            files = files
                .into_iter()
                .map(|(p, b)| (p[prefix.len() + 1..].to_string(), b))
                .collect();
        }
        if !files.iter().any(|(p, b)| {
            p.to_ascii_lowercase().ends_with(".xex") && b.starts_with(b"XEX2") && b.len() >= 24
        }) {
            return Err(Error::validation(
                "Expected an Xbox 360 application in the ZIP",
            ));
        }
        return Ok(files);
    }
    if !item.unity() {
        return archive(root, bytes, &item.folder);
    }
    let mut z = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| Error::validation("Bad script ZIP"))?;
    let mut files = Files::new();
    let mut remaining = 8 * 1024 * 1024usize;
    for i in 0..z.len() {
        let mut f = z
            .by_index(i)
            .map_err(|_| Error::validation("Unreadable ZIP member"))?;
        if f.is_dir() {
            continue;
        }
        let Some(rel) = f
            .name()
            .map_err(|_| Error::validation("Invalid ZIP entry name"))?
            .strip_prefix(&item.prefix)
            .map(str::to_owned)
        else {
            continue;
        };
        let rel = if item.category == "Utility" {
            rel
        } else if rel.is_empty() {
            item.folder.clone()
        } else {
            continue;
        };
        let mut b = vec![];
        (&mut f).take(remaining as u64 + 1).read_to_end(&mut b)?;
        if b.len() > remaining {
            return Err(Error::validation("Script exceeds 8 MiB"));
        }
        remaining -= b.len();
        add(&mut files, &rel, b)?;
    }
    if files.is_empty() {
        return Err(Error::validation("No installable script files"));
    }
    Ok(files)
}
