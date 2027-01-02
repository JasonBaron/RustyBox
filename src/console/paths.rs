//! Validate physical console paths without changing human-readable library names.
use super::ftp::ftp_path;
use crate::{error::Error, transfer::loc::TreeEntry};
use std::collections::HashSet;

pub fn validate(path: &str) -> Result<(), Error> {
    let path = ftp_path(path);
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if part.len() > 42 {
            return Err(Error::validation(format!(
                "FATX component {part:?} is {} bytes; maximum 42. Use the Title ID layout for GOD games.",
                part.len()
            )));
        }
        if part == "."
            || part == ".."
            || part.ends_with([' ', '.'])
            || part
                .bytes()
                .any(|b| !(32..127).contains(&b) || b"\\/:*?\"<>|+=;,".contains(&b))
        {
            return Err(Error::validation(format!(
                "Invalid FATX path component {part:?} in {path}"
            )));
        }
    }
    let relative = path
        .trim_start_matches('/')
        .split_once('/')
        .map_or("", |(_, p)| p);
    if relative.len() + 1 > 250 {
        return Err(Error::validation(format!(
            "FATX path exceeds 250 bytes: {path}"
        )));
    }
    Ok(())
}

/// Deterministic short temporary name: even a 42-byte final name remains deployable.
pub fn temporary(path: &str) -> String {
    use sha1::{Digest, Sha1};
    let hash = format!("{:x}", Sha1::digest(path.to_ascii_lowercase().as_bytes()));
    format!("{}/rb-{}.part", super::ftp::parent(path), &hash[..24])
}

pub fn preflight(dest: &str, tree: &[TreeEntry]) -> Result<(), Error> {
    validate(dest)?;
    let file = tree.len() == 1 && tree[0].rel.is_empty();
    let mut names = HashSet::new();
    let mut temps = Vec::new();
    for e in tree {
        if e.rel.starts_with('/')
            || e.rel.contains('\\')
            || e.rel.split('/').any(|p| p == "." || p == "..")
        {
            return Err(Error::validation(format!("Unsafe source path {:?}", e.rel)));
        }
        let path = if file {
            ftp_path(dest)
        } else {
            format!("{}/{}", ftp_path(dest), e.rel)
        };
        validate(&path)?;
        if !names.insert(path.to_ascii_lowercase()) {
            return Err(Error::validation(format!(
                "Case-insensitive destination collision: {path}"
            )));
        }
        if !e.is_dir {
            if e.size > 4_294_967_295 {
                return Err(Error::validation(format!(
                    "{path} exceeds the console filesystem's 4 GB file limit; convert ISO to GOD first"
                )));
            }
            let temp = temporary(&path);
            validate(&temp)?;
            validate(&format!("{temp}.old"))?;
            temps.push(format!("{temp}.old").to_ascii_lowercase());
            temps.push(temp.to_ascii_lowercase());
        }
    }
    for temp in temps {
        if !names.insert(temp.clone()) {
            return Err(Error::validation(format!(
                "Temporary path collision: {temp}"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(name: &str) -> TreeEntry {
        TreeEntry {
            rel: name.into(),
            is_dir: false,
            size: 1,
            mtime: 0,
        }
    }
    #[test]
    fn validates_final_temporary_and_case_collisions() {
        let name = "a".repeat(42);
        assert!(validate(&format!("/Hdd1/Games/{name}")).is_ok());
        assert!(validate(&format!("/Hdd1/Games/{name}x")).is_err());
        assert!(validate("/Hdd1/Games/name:bad").is_err());
        assert!(validate("/Hdd1/Games/../bad").is_err());
        assert!(validate("/Hdd1/Games/good & name (1)").is_ok());
        assert!(preflight("/Hdd1/Games/X", &[entry("Data"), entry("data")]).is_err());
        assert!(preflight("/Hdd1/Games/X", &[entry("../escape")]).is_err());
        assert!(preflight("/Hdd1/Games/X", &[entry(&name)]).is_ok());
        let temp = temporary("/Hdd1/Games/Data");
        assert!(validate(&temp).is_ok());
        assert!(
            preflight(
                "/Hdd1/Games",
                &[entry("Data"), entry(super::super::ftp::file_name(&temp))]
            )
            .is_err()
        );
    }
}
