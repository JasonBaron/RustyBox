//! Read the ZArchive layout used by rom-converto xenon. All numbers are big endian.
//! The archive is a contiguous stream of 64 KiB blocks followed by its index.
use super::{MAX_IMAGE, bad};
use crate::{convert::Ctl, error::Error, xbox::meta::Meta};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const BLOCK: usize = 65536;
const FOOTER: usize = 144;
const MAX_NODES: usize = 100_000;

struct Entry {
    path: PathBuf,
    offset: u64,
    size: u64,
}
pub(super) struct Zar<R = File> {
    file: R,
    footer: [u8; FOOTER],
    blocks: Vec<(u64, usize)>,
    files: Vec<Entry>,
    dirs: Vec<PathBuf>,
    pub image_bound: u64,
}
fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_be_bytes(b[i..i + 8].try_into().unwrap())
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_be_bytes(b[i..i + 4].try_into().unwrap())
}
fn corrupt() -> io::Error {
    bad("Invalid or oversized Xbox 360 ZAR index")
}

impl<R: Read + Seek> Zar<R> {
    pub fn open(mut file: R) -> io::Result<Self> {
        let len = file.seek(SeekFrom::End(0))?;
        let end = len.checked_sub(FOOTER as u64).ok_or_else(corrupt)?;
        file.seek(SeekFrom::Start(end))?;
        let mut footer = [0; FOOTER];
        file.read_exact(&mut footer)?;
        if u64_at(&footer, 136) != 0x61BF3A01_169F52D6
            || u64_at(&footer, 128) != len
            || u64_at(&footer, 0) != 0
        {
            return Err(corrupt());
        }
        let packed = u64_at(&footer, 8);
        if packed > MAX_IMAGE || end < packed || end - packed > 32 * 1024 * 1024 {
            return Err(corrupt());
        }
        let mut prev = packed;
        let mut section = |i: usize, limit: u64| -> io::Result<Vec<u8>> {
            let at = u64_at(&footer, i);
            let size = u64_at(&footer, i + 8);
            if at < prev || at > end || size > end - at || size > limit {
                return Err(corrupt());
            }
            prev = at + size;
            file.seek(SeekFrom::Start(at))?;
            let mut buf = vec![0; size as usize];
            file.read_exact(&mut buf)?;
            Ok(buf)
        };
        let offsets = section(16, MAX_IMAGE / (BLOCK as u64 * 16) * 40)?;
        let names = section(32, 16 * 1024 * 1024)?;
        let tree = section(48, MAX_NODES as u64 * 16)?;
        if offsets.len() % 40 != 0
            || tree.is_empty()
            || tree.len() % 16 != 0
            || u32_at(&tree, 0) != 0x7fff_ffff
        {
            return Err(corrupt());
        }
        let mut blocks = Vec::new();
        let mut cursor = 0;
        for row in offsets.as_chunks::<40>().0 {
            if u64_at(row, 0) != cursor || cursor >= packed {
                return Err(corrupt());
            }
            for slot in row[8..].as_chunks::<2>().0 {
                if cursor == packed {
                    break;
                }
                let n = u16::from_be_bytes([slot[0], slot[1]]) as usize + 1;
                blocks.push((cursor, n));
                cursor += n as u64;
                if cursor > packed {
                    return Err(corrupt());
                }
            }
        }
        if cursor != packed {
            return Err(corrupt());
        }
        let count = tree.len() / 16;
        let mut paths = vec![None; count];
        paths[0] = Some(PathBuf::new());
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        let mut path_budget = 16 * 1024 * 1024usize;
        for (i, node) in tree.as_chunks::<16>().0.iter().enumerate() {
            let path = paths[i].take().ok_or_else(corrupt)?;
            let a = u32_at(node, 4) as u64;
            let b = u32_at(node, 8) as u64;
            let hi = u32_at(node, 12) as u64;
            if node[0] & 128 != 0 {
                let offset = a | ((hi & 65535) << 32);
                let size = b | ((hi >> 16) << 32);
                if offset + size > blocks.len() as u64 * BLOCK as u64 {
                    return Err(corrupt());
                }
                files.push(Entry { path, offset, size });
            } else {
                if b > 0 && (a <= i as u64 || a + b > count as u64) {
                    return Err(corrupt());
                }
                let mut unique = HashSet::new();
                for (child, slot) in paths
                    .iter_mut()
                    .enumerate()
                    .skip(a as usize)
                    .take(b as usize)
                {
                    let mut pos = (u32_at(&tree, child * 16) & 0x7fff_ffff) as usize;
                    let first = *names.get(pos).ok_or_else(corrupt)?;
                    pos += 1;
                    let mut n = (first & 127) as usize;
                    if first >= 128 {
                        n += (*names.get(pos).ok_or_else(corrupt)? as usize) << 7;
                        pos += 1;
                    }
                    let name = std::str::from_utf8(names.get(pos..pos + n).ok_or_else(corrupt)?)
                        .map_err(|_| corrupt())?;
                    if n == 0
                        || n > 255
                        || matches!(name, "." | "..")
                        || name.contains(['/', '\\', ':'])
                        || name.chars().any(char::is_control)
                        || !unique.insert(name.to_lowercase())
                    {
                        return Err(bad("Unsafe or duplicate ZAR filename"));
                    }
                    let next = path.join(name);
                    path_budget = path_budget
                        .checked_sub(next.as_os_str().len())
                        .ok_or_else(corrupt)?;
                    if next.as_os_str().len() > 1024
                        || next.components().count() > 64
                        || slot.replace(next).is_some()
                    {
                        return Err(corrupt());
                    }
                }
                if i != 0 {
                    dirs.push(path)
                }
            }
        }
        files.sort_unstable_by_key(|e| (e.offset, e.size));
        let mut total = 0;
        for e in &files {
            if e.offset != total {
                return Err(corrupt());
            }
            total += e.size;
        }
        if total.div_ceil(BLOCK as u64) != blocks.len() as u64 || total == 0 {
            return Err(corrupt());
        }
        // Allow sector alignment, directory entries and the XDVDFS volume descriptor.
        let image_bound = total + count as u64 * 4096 + 1024 * 1024;
        if image_bound > MAX_IMAGE {
            return Err(corrupt());
        }
        Ok(Self {
            file,
            footer,
            blocks,
            files,
            dirs,
            image_bound,
        })
    }
    pub fn meta(&mut self) -> io::Result<Meta> {
        let e = self
            .files
            .iter()
            .find(|e| {
                e.path
                    .to_str()
                    .is_some_and(|p| p.eq_ignore_ascii_case("default.xex"))
            })
            .ok_or_else(|| bad("No default.xex at ZAR root"))?;
        let mut header = Vec::new();
        let mut pos = e.offset;
        let end = pos + e.size.min(BLOCK as u64);
        while pos < end {
            let (off, n) = self.blocks[pos as usize / BLOCK];
            self.file.seek(SeekFrom::Start(off))?;
            let mut data = vec![0; n];
            self.file.read_exact(&mut data)?;
            let block = decode(data)?;
            let start = pos as usize % BLOCK;
            let len = (BLOCK - start).min((end - pos) as usize);
            header.extend_from_slice(&block[start..start + len]);
            pos += len as u64;
        }
        let mut meta = crate::xbox::meta::read_xex(&header).map_err(bad)?;
        if self.files.iter().any(|e| {
            e.path
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case("ExpansionInstaller.ini"))
        }) {
            crate::xbox::meta::mark_installer(&mut meta);
        }
        Ok(meta)
    }
    pub fn extract(mut self, root: &Path, ctl: &Ctl) -> Result<(), Error> {
        fs::create_dir(root)?;
        for dir in self.dirs {
            ctl.check()?;
            fs::create_dir(root.join(dir))?;
        }
        self.file.rewind()?;
        let mut hash = Sha256::new();
        let mut block = Vec::new();
        let mut at = 0;
        let mut blocks = self.blocks.iter().enumerate();
        for e in self.files {
            ctl.check()?;
            let mut out = File::create_new(root.join(e.path))?;
            let mut left = e.size;
            while left > 0 {
                ctl.check()?;
                if at == block.len() {
                    let (i, &(_, n)) = blocks.next().ok_or_else(corrupt)?;
                    let mut data = vec![0; n];
                    self.file.read_exact(&mut data)?;
                    hash.update(&data);
                    block = decode(data)?;
                    at = 0;
                    if i % 256 == 0 {
                        (ctl.progress)(
                            0.08 * i as f32 / self.blocks.len() as f32,
                            "Extracting ZAR and checking SHA-256",
                        );
                    }
                }
                let n = (block.len() - at).min(left as usize);
                out.write_all(&block[at..at + n])?;
                at += n;
                left -= n as u64;
            }
        }
        let remaining = u64_at(&self.footer, 128) - FOOTER as u64 - u64_at(&self.footer, 8);
        let mut rest = vec![0; remaining as usize];
        self.file.read_exact(&mut rest)?;
        hash.update(rest);
        let expected = self.footer[96..128].to_vec();
        self.footer[96..128].fill(0);
        hash.update(self.footer);
        if hash.finalize()[..] != expected {
            return Err(Error::validation(
                "ZAR SHA-256 mismatch. No files were uploaded.",
            ));
        }
        Ok(())
    }
}
fn decode(data: Vec<u8>) -> io::Result<Vec<u8>> {
    if data.len() == BLOCK {
        return Ok(data);
    }
    let result = zstd::bulk::decompress(&data, BLOCK)?;
    if result.len() != BLOCK {
        return Err(corrupt());
    }
    Ok(result)
}
