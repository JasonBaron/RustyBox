//! Hash physical image bytes and logical contents in one sequential pass.
//! Names are raw bytes. A repack can rearrange sectors without changing the tree.
use super::{SECTOR, Volume, le32};
use crate::{convert::Ctl, error::Error, xbox::meta};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::Read,
};

#[derive(serde::Deserialize, serde::Serialize)]
pub(crate) struct Proof {
    pub meta: meta::Meta,
    pub image_bytes: u64,
    pub partition_offset: u64,
    pub image_sha256: String,
    pub tree_sha256: String,
    pub files: usize,
}

fn malformed() -> Error {
    Error::validation("Invalid or unsupported Xbox file tree. Keep the source.")
}

// Byte offset, length, raw path and directory flag.
type ImageRange = (u64, u64, Vec<u8>, bool);

impl Volume<'_, File> {
    /// Minimum partition length that still contains every referenced extent.
    /// A file may span the 4 GiB boundary even when its start is below it.
    pub(crate) fn required_bytes(&self, ctl: &Ctl) -> Result<u64, Error> {
        let bytes = self.r.metadata()?.len();
        let root_end = self.root_sector as u64 * SECTOR + self.root_size as u64;
        let mut end = root_end.max(super::DESCRIPTOR_AT + SECTOR);
        for (start, size, _, _) in self.ranges(bytes, ctl)? {
            if size > 0 {
                end = end.max(start - self.base + size);
            }
        }
        if end > bytes.saturating_sub(self.base) {
            return Err(malformed());
        }
        Ok(end)
    }

    fn ranges(&self, bytes: u64, ctl: &Ctl) -> Result<Vec<ImageRange>, Error> {
        let mut todo = vec![(self.root_sector, self.root_size, Vec::new(), 0)];
        let mut visited = HashSet::new();
        let mut ranges = Vec::new();
        let mut budget = 64usize << 20;
        while let Some((sector, size, parent, depth)) = todo.pop() {
            ctl.check()?;
            if size == 0 {
                continue;
            }
            if depth > 64 || !visited.insert(sector) || size > 16 << 20 {
                return Err(malformed());
            }
            budget = budget.checked_sub(size as usize).ok_or_else(malformed)?;
            let dir = self.read_at_sector(sector, size as usize)?;
            // Repacking tools also represent empty subdirectories with a
            // zero-filled sector. Never skip a bad entry in a nonempty table.
            if dir.starts_with(&[255, 255])
                || (depth > 0 && dir.len() >= 14 && dir.iter().all(|&v| v == 0))
            {
                continue;
            }
            let mut stack = vec![0usize];
            let mut seen = HashSet::new();
            while let Some(off) = stack.pop() {
                if !seen.insert(off) || off + 14 > dir.len() || ranges.len() >= 200_000 {
                    return Err(malformed());
                }
                for idx in [off, off + 2] {
                    let child = u16::from_le_bytes([dir[idx], dir[idx + 1]]);
                    if child != 0 && child != u16::MAX {
                        stack.push(child as usize * 4);
                    }
                }
                let sector = le32(&dir, off + 4).ok_or_else(malformed)?;
                let size = le32(&dir, off + 8).ok_or_else(malformed)?;
                let folder = dir[off + 12] & 0x10 != 0;
                let name = dir
                    .get(off + 14..off + 14 + dir[off + 13] as usize)
                    .ok_or_else(malformed)?;
                if matches!(name, b"" | b"." | b"..")
                    || name.iter().any(|b| matches!(b, 0 | b'/' | b'\\'))
                {
                    return Err(malformed());
                }
                let mut path = parent.clone();
                path.push(b'/');
                path.extend(name);
                budget = budget.checked_sub(path.len()).ok_or_else(malformed)?;
                let start = self.base + sector as u64 * SECTOR;
                if size != 0 && start + size as u64 > bytes {
                    return Err(malformed());
                }
                if folder {
                    todo.push((sector, size, path.clone(), depth + 1));
                }
                ranges.push((start, size as u64, path, folder));
            }
        }
        ranges.sort_unstable_by_key(|r| r.0);
        Ok(ranges)
    }
}

pub(crate) fn inspect(mut file: File, ctl: &Ctl) -> Result<Proof, Error> {
    let meta = meta::read_iso(&file).map_err(Error::validation)?;
    let vol = Volume::open(&file)?.ok_or_else(malformed)?;
    let partition_offset = vol.partition_offset();
    let image_bytes = file.metadata()?.len();
    let ranges = vol.ranges(image_bytes, ctl)?;
    let mut image = Sha256::new();
    let mut buf = vec![0; 1024 * 1024];
    let mut consume = |mut n: u64, mut part: Option<&mut Sha256>| -> Result<(), Error> {
        while n > 0 {
            ctl.check()?;
            let chunk = n.min(buf.len() as u64) as usize;
            file.read_exact(&mut buf[..chunk])?;
            image.update(&buf[..chunk]);
            if let Some(hash) = part.as_mut() {
                hash.update(&buf[..chunk]);
            }
            n -= chunk as u64;
        }
        Ok(())
    };
    let mut cursor = 0;
    let mut files = 0;
    let mut tree = BTreeMap::new();
    for (start, size, path, folder) in ranges {
        let mut hash = Sha256::new();
        if !folder {
            files += 1;
            if size != 0 {
                consume(start.checked_sub(cursor).ok_or_else(malformed)?, None)?;
                consume(size, Some(&mut hash))?;
                cursor = start + size;
            }
        }
        if tree
            .insert(
                path,
                (folder, if folder { 0 } else { size }, hash.finalize()),
            )
            .is_some()
        {
            return Err(malformed());
        }
    }
    consume(image_bytes - cursor, None)?;
    let mut logical = Sha256::new();
    for (path, (folder, size, hash)) in tree {
        logical.update((path.len() as u64).to_le_bytes());
        logical.update(path);
        logical.update([folder as u8]);
        logical.update(size.to_le_bytes());
        logical.update(hash);
    }
    if files == 0 {
        return Err(malformed());
    }
    Ok(Proof {
        meta,
        image_bytes,
        partition_offset,
        files,
        image_sha256: hex(&image.finalize()),
        tree_sha256: hex(&logical.finalize()),
    })
}

pub(crate) fn hex(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}
