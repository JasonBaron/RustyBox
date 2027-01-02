//! Read-only archive sources. A ZIP item key ends in /@N, the central directory
//! index. Member filenames are display data and never become output paths.
mod zar;
use crate::{
    convert::{Ctl, image},
    error::Error,
    library::{
        disc_image_name,
        scan::{Found, MetaState},
    },
    xbox::{ReadAt, meta},
};
use std::{
    cell::RefCell,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
};
use zar::Zar;
use zip::ZipArchive;

const MAX_IMAGE: u64 = 12 * 1024 * 1024 * 1024;
fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

pub fn kind(path: &str) -> Option<&'static str> {
    let ext = path.rsplit_once('.')?.1;
    if ext.eq_ignore_ascii_case("zar") {
        Some("zar")
    } else if ext.eq_ignore_ascii_case("zip") {
        Some("zip")
    } else {
        None
    }
}
pub fn split(rel: &str) -> (&str, Option<usize>) {
    if let Some((outer, id)) = rel.rsplit_once("/@")
        && kind(outer) == Some("zip")
        && let Ok(index) = id.parse()
    {
        return (outer, Some(index));
    }
    (rel, None)
}

pub(crate) fn open(root: &Path, rel: &str) -> io::Result<File> {
    let mut path = root.to_path_buf();
    for name in rel.split('/') {
        if matches!(name, "" | "." | "..") {
            return Err(bad("Invalid archive path"));
        }
        path.push(name);
        if path.symlink_metadata()?.is_symlink() {
            return Err(bad("Archive links are unsupported"));
        }
    }
    if !path.is_file() || !path.canonicalize()?.starts_with(root.canonicalize()?) {
        return Err(bad("Archive outside library"));
    }
    File::open(path)
}
fn zip_reader<R: Read + Seek>(file: R) -> io::Result<ZipArchive<R>> {
    let zip = ZipArchive::new(file)?;
    if zip.len() > 4096 {
        return Err(bad("Too many ZIP entries"));
    }
    Ok(zip)
}
fn check_member<R: Read + ?Sized>(member: &zip::read::ZipFile<'_, R>) -> io::Result<()> {
    let name = member.name()?;
    if !member.is_file()
        || member.enclosed_name().is_none()
        || name.contains('\\')
        || !disc_image_name(&name)
        || member.size() == 0
        || member.size() > MAX_IMAGE
        || member
            .unix_mode()
            .is_some_and(|m| !matches!(m & 0o170000, 0 | 0o100000))
    {
        return Err(bad("Unsafe, oversized or unsupported ISO member in ZIP"));
    }
    Ok(())
}

pub fn members(root: &Path, rel: &str) -> io::Result<Vec<(usize, String)>> {
    zip_members(&mut zip_reader(open(root, rel)?)?)
}
fn zip_members<R: Read + Seek>(zip: &mut ZipArchive<R>) -> io::Result<Vec<(usize, String)>> {
    let mut images = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i)?;
        let name = entry.name()?;
        if !disc_image_name(&name) {
            continue;
        }
        check_member(&entry)?;
        images.push((i, name.into_owned()));
        if images.len() > 16 {
            return Err(bad("More than 16 images in ZIP"));
        }
    }
    if images.is_empty() {
        return Err(bad("ZIP contains no ISO or XISO images"));
    }
    Ok(images)
}

struct Iso<T>(RefCell<T>);
impl<T: Read + Seek> ReadAt for Iso<T> {
    fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        let mut r = self.0.borrow_mut();
        r.seek(io::SeekFrom::Start(offset))?;
        r.read_exact(buf)
    }
}

// XDVDFS reads only a few small pieces (descriptors, root and XEX).
// Keep those pieces and continue the inflater for forward reads. Reopen
// only when the next piece is earlier in the stream and not cached.
fn zip_meta<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    index: usize,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<meta::Meta> {
    use std::cell::Cell;
    let size = {
        let member = zip.by_index(index)?;
        check_member(&member)?;
        member.size()
    };
    if let Ok(file) = zip.by_index_seek(index) {
        return meta::read_iso(&Iso(RefCell::new(file))).map_err(bad);
    }
    type Pieces = std::collections::HashMap<(u64, usize), Vec<u8>>;
    struct Stream<'a, T> {
        reader: RefCell<T>,
        pieces: &'a RefCell<Pieces>,
        position: Cell<u64>,
        rewind: Cell<bool>,
        cancelled: &'a dyn Fn() -> bool,
        size: u64,
    }
    impl<T: Read> ReadAt for Stream<'_, T> {
        fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
            if offset + buf.len() as u64 > self.size {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let key = (offset, buf.len());
            if let Some(piece) = self.pieces.borrow().get(&key) {
                buf.copy_from_slice(piece);
                return Ok(());
            }
            let Some(mut skip) = offset.checked_sub(self.position.get()) else {
                self.rewind.set(true);
                return Err(bad("ZIP stream needs a backward seek"));
            };
            let mut input = self.reader.borrow_mut();
            let mut chunk = vec![0; 256 * 1024];
            while skip > 0 {
                if (self.cancelled)() {
                    return Err(bad("Scan cancelled"));
                }
                let n = skip.min(chunk.len() as u64) as usize;
                input.read_exact(&mut chunk[..n])?;
                skip -= n as u64;
            }
            input.read_exact(buf)?;
            self.position.set(offset + buf.len() as u64);
            self.pieces.borrow_mut().insert(key, buf.to_vec());
            Ok(())
        }
    }
    let pieces = RefCell::new(Pieces::new());
    for _ in 0..8 {
        if cancelled() {
            return Err(bad("Scan cancelled"));
        }
        let stream = Stream {
            reader: RefCell::new(zip.by_index(index)?),
            pieces: &pieces,
            position: Cell::new(0),
            rewind: Cell::new(false),
            cancelled,
            size,
        };
        let result = meta::read_iso(&stream);
        if !stream.rewind.get() {
            return result.map_err(bad);
        }
    }
    Err(bad("Too many ZIP stream restarts"))
}

pub fn scan_zip(root: &Path, mut item: Found) -> Vec<Found> {
    match members(root, &item.relpath) {
        Ok(entries) => entries
            .into_iter()
            .map(|(i, name)| Found {
                relpath: format!("{}/@{i}", item.relpath),
                name,
                ..item.clone()
            })
            .collect(),
        Err(e) => {
            item.meta = MetaState::Failed(e.to_string());
            vec![item]
        }
    }
}
pub fn metadata(root: &Path, rel: &str, cancelled: &dyn Fn() -> bool) -> io::Result<meta::Meta> {
    let (outer, index) = split(rel);
    let file = open(root, outer)?;
    match index {
        Some(index) => zip_meta(&mut zip_reader(file)?, index, cancelled),
        None => Zar::open(file)?.meta(),
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct Disc {
    pub index: Option<usize>,
    pub member: String,
    pub image_bound: u64,
    pub meta: meta::Meta,
}
// Use exactly the local parsers and ZIP member restrictions over HTTP ranges.
pub(crate) fn probe<R: Read + Seek>(
    mut reader: R,
    path: &str,
    size: u64,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<Vec<Disc>> {
    let (meta, image_bound) = match kind(path) {
        Some("zar") => {
            let mut zar = Zar::open(reader)?;
            (zar.meta()?, zar.image_bound)
        }
        Some("zip") => {
            let mut zip = zip_reader(reader)?;
            let entries = zip_members(&mut zip)?;
            return entries
                .into_iter()
                .map(|(i, member)| {
                    let image_bound = zip.by_index(i)?.size();
                    Ok(Disc {
                        index: Some(i),
                        member,
                        image_bound,
                        meta: zip_meta(&mut zip, i, cancelled)?,
                    })
                })
                .collect();
        }
        _ if disc_image_name(path) => (
            meta::read_iso(&Iso(RefCell::new(&mut reader))).map_err(bad)?,
            size,
        ),
        _ => return Err(bad("Unsupported RomM file")),
    };
    Ok(vec![Disc {
        index: None,
        member: String::new(),
        image_bound,
        meta,
    }])
}

pub struct Source {
    data: Data,
    pub image_bound: u64,
}
enum Data {
    Zar(Box<Zar>),
    Zip(ZipArchive<File>, usize),
}
impl Source {
    pub fn open(root: &Path, rel: &str, expected_size: u64) -> io::Result<Self> {
        let (outer, index) = split(rel);
        let file = open(root, outer)?;
        if file.metadata()?.len() != expected_size {
            return Err(bad("Archive size changed. Rescan the library."));
        }
        match (kind(outer), index) {
            (Some("zar"), None) => {
                let zar = Zar::open(file)?;
                Ok(Self {
                    image_bound: zar.image_bound,
                    data: Data::Zar(Box::new(zar)),
                })
            }
            (Some("zip"), Some(i)) => {
                let mut zip = zip_reader(file)?;
                let image_bound = {
                    let m = zip.by_index(i)?;
                    check_member(&m)?;
                    m.size()
                };
                Ok(Self {
                    data: Data::Zip(zip, i),
                    image_bound,
                })
            }
            _ => Err(bad("Invalid archive selection")),
        }
    }
    pub fn stage(self, scratch: &Path, ctl: &Ctl) -> Result<PathBuf, Error> {
        let iso = scratch.join("source.iso");
        ctl.check()?;
        match self.data {
            Data::Zar(zar) => {
                let dir = scratch.join("game");
                zar.extract(&dir, ctl)?;
                ctl.check()?;
                (ctl.progress)(0.08, "Verified ZAR SHA-256. Building temporary ISO");
                let last = std::sync::atomic::AtomicUsize::new(0);
                image::pack(
                    &dir,
                    &iso,
                    &Ctl {
                        cancelled: ctl.cancelled,
                        progress: &|frac, _| {
                            let pct = (frac * 100.) as usize;
                            if last.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct {
                                (ctl.progress)(
                                    0.08 + frac * 0.07,
                                    "Building temporary ISO from ZAR",
                                )
                            }
                        },
                    },
                )?;
                fs::remove_dir_all(dir)?;
            }
            Data::Zip(mut zip, i) => {
                let mut image = zip.by_index(i).map_err(io::Error::from)?;
                let expected = image.crc32();
                let mut out = File::create_new(&iso)?;
                let mut crc = crc32fast::Hasher::new();
                let mut buf = vec![0; 1024 * 1024];
                let mut size = 0;
                loop {
                    ctl.check()?;
                    let n = image.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    size += n as u64;
                    if size > self.image_bound {
                        return Err(bad("ZIP image larger than declared").into());
                    }
                    crc.update(&buf[..n]);
                    out.write_all(&buf[..n])?;
                    if size % (64 * 1024 * 1024) < n as u64 || size == n as u64 {
                        (ctl.progress)(
                            0.15 * size as f32 / self.image_bound as f32,
                            "Extracting selected ZIP disc and checking CRC",
                        );
                    }
                }
                if size != self.image_bound || crc.finalize() != expected {
                    return Err(bad("ZIP image length or CRC mismatch").into());
                }
                out.sync_all()?;
            }
        }
        if iso.metadata()?.len() > self.image_bound {
            return Err(bad("Image exceeded temporary storage estimate").into());
        }
        Ok(iso)
    }
}
