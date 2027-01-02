//! Server-side RomM client. Neither credentials nor user-provided URLs enter a transfer plan.
use crate::{convert::Ctl, error::Error};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha1::{Digest, Sha1};
use std::{
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Duration,
};
const LIMIT: u64 = 16 * 1024 * 1024;

pub(crate) struct Config {
    pub api: bool,
    pub base: String,
    pub token: String,
    pub root: PathBuf,
}
impl Config {
    pub fn env() -> Option<Self> {
        let base = std::env::var("RUSTYBOX_ROMM_URL")
            .ok()?
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let token = std::env::var("RUSTYBOX_ROMM_TOKEN").ok()?.trim().to_owned();
        let root = PathBuf::from(
            std::env::var("RUSTYBOX_ROMM_ROOT").unwrap_or_else(|_| "/data/library".into()),
        );
        let host = base
            .strip_prefix("http://")
            .or_else(|| base.strip_prefix("https://"))?;
        if host.is_empty()
            || host.starts_with('/')
            || host.contains(['@', '?', '#'])
            || token.is_empty()
            || token.chars().any(char::is_whitespace)
        {
            return None;
        }
        let api = match std::env::var("RUSTYBOX_ROMM_MODE")
            .unwrap_or_default()
            .trim()
        {
            "api" => true,
            "mount" | "" => false,
            _ => return None,
        };
        if !api && !root.is_absolute() {
            return None;
        }
        Some(Self {
            base,
            token,
            root,
            api,
        })
    }
    pub fn key(&self) -> String {
        format!(
            "{:x}",
            Sha1::digest(format!(
                "{}\n{}\n{}",
                self.base,
                if self.api {
                    "api".to_owned()
                } else {
                    self.root.display().to_string()
                },
                self.token
            ))
        )
    }
    pub fn get<T: DeserializeOwned>(&self, agent: &ureq::Agent, route: &str) -> Result<T, Error> {
        let reply = agent
            .get(&format!("{}/api/{route}", self.base))
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Accept", "application/json")
            .call()
            .map_err(|e| match e {
                ureq::Error::Status(code, _) => Error::backend(format!(
                    "RomM returned HTTP {code}. Check the API token and read permissions."
                )),
                _ => Error::backend("Could not reach RomM. Check the URL and container network."),
            })?;
        if reply.status() != 200 {
            return Err(Error::backend(
                "RomM did not return a catalog. Check redirects and the internal URL.",
            ));
        }
        let mut bytes = vec![];
        reply
            .into_reader()
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::backend("Incomplete RomM response"))?;
        if bytes.len() as u64 > LIMIT {
            return Err(Error::backend("RomM page exceeds 16 MiB"));
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| Error::backend("Unexpected RomM response. Check the API version and URL."))
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Download {
    pub rom: u64,
    pub file: u64,
    pub platform: u64,
    pub path: String,
    pub bytes: u64,
    pub modified: Option<String>,
    pub sha1: Option<String>,
}
#[derive(Clone)]
pub(crate) struct Selection {
    pub download: Download,
    pub key: String,
    pub image_bound: u64,
    pub member: Option<usize>,
}
impl Selection {
    pub fn required(&self) -> u64 {
        self.download
            .bytes
            .saturating_add(if crate::archive::kind(&self.download.path).is_some() {
                self.image_bound
            } else {
                0
            })
            .saturating_add(crate::console::pipeline::estimate(self.image_bound))
            .saturating_add(1024 * 1024 * 1024)
    }
    pub(crate) fn revalidate(&self) -> Result<(Config, ureq::Agent), Error> {
        let cfg = Config::env()
            .filter(|c| c.api && c.key() == self.key)
            .ok_or_else(|| Error::conflict("RomM configuration changed. Refresh the catalog."))?;
        let agent = agent();
        let d = &self.download;
        let rom: serde_json::Value = cfg.get(&agent, &format!("roms/{}", d.rom))?;
        d.check(&rom)?;
        Ok((cfg, agent))
    }
    pub fn stage(&self, root: &Path, ctl: &Ctl) -> Result<String, Error> {
        let (cfg, agent) = self.revalidate()?;
        let d = &self.download;
        let name = match crate::archive::kind(&d.path) {
            Some("zar") => "input.zar",
            Some("zip") => "input.zip",
            _ => "input.iso",
        };
        d.save(&cfg, &agent, &root.join(name), ctl)?;
        Ok(match self.member {
            Some(i) => format!("{name}/@{i}"),
            None => name.to_owned(),
        })
    }
}
pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .timeout_write(Duration::from_secs(15))
        .build()
}
impl Download {
    fn check(&self, rom: &serde_json::Value) -> Result<(), Error> {
        let files = rom["files"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut hits = files.iter().filter(|f| f["id"] == self.file);
        if rom["id"] == self.rom
            && rom["platform_id"] == self.platform
            && rom["missing_from_fs"] == false
            && let Some(f) = hits.next()
            && hits.next().is_none()
            && f["rom_id"] == self.rom
            && f["missing_from_fs"] == false
            && f["full_path"] == self.path
            && f["file_size_bytes"] == self.bytes
            && f["last_modified"].as_str() == self.modified.as_deref()
            && f["sha1_hash"].as_str().filter(|s| !s.is_empty()) == self.sha1.as_deref()
            && f["category"].as_str().is_none_or(|s| s == "game")
        {
            return Ok(());
        }
        Err(Error::conflict(
            "RomM file changed or is missing. Refresh and reindex RomM before retrying.",
        ))
    }
    fn request(
        &self,
        cfg: &Config,
        agent: &ureq::Agent,
        range: Option<(u64, u64)>,
    ) -> io::Result<ureq::Response> {
        let mut req = agent
            .get(&format!(
                "{}/api/roms/{}/content/download?file_ids={}",
                cfg.base, self.rom, self.file
            ))
            .set("Authorization", &format!("Bearer {}", cfg.token))
            .set("Accept-Encoding", "identity");
        if let Some((start, end)) = range {
            req = req.set("Range", &format!("bytes={start}-{end}"));
        }
        let reply = req.call().map_err(|e| match e {
            ureq::Error::Status(404, _) => {
                io::Error::new(io::ErrorKind::NotFound, "RomM file returned HTTP 404")
            }
            ureq::Error::Status(code, _) => {
                io::Error::other(format!("RomM file returned HTTP {code}"))
            }
            _ => io::Error::other("Could not read RomM file. Check network and API URL."),
        })?;
        let length = match range {
            Some((start, end)) => {
                if reply.status() != 206
                    || reply.header("Content-Range")
                        != Some(&format!("bytes {start}-{end}/{}", self.bytes)[..])
                {
                    return Err(io::Error::other(
                        "RomM did not return the requested byte range and size. Check proxy Range support or refresh the catalog.",
                    ));
                }
                end - start + 1
            }
            None if reply.status() == 200 => self.bytes,
            None => {
                return Err(io::Error::other(
                    "Unexpected RomM download status or redirect",
                ));
            }
        };
        if reply
            .header("Content-Length")
            .is_some_and(|v| v.parse::<u64>().ok() != Some(length))
            || reply
                .header("Content-Encoding")
                .is_some_and(|v| !v.eq_ignore_ascii_case("identity"))
        {
            return Err(io::Error::other("Unexpected RomM file length or encoding"));
        }
        Ok(reply)
    }
    fn save(&self, cfg: &Config, agent: &ureq::Agent, path: &Path, ctl: &Ctl) -> Result<(), Error> {
        ctl.check()?;
        let mut src = self.request(cfg, agent, None)?.into_reader();
        let mut dst = std::fs::File::create_new(path)?;
        let mut buf = vec![0; 1024 * 1024];
        let mut left = self.bytes;
        // RomM can hash the decompressed payload for ZIP files.
        let hash = self
            .sha1
            .as_ref()
            .filter(|_| crate::archive::kind(&self.path) != Some("zip"));
        let mut digest = Sha1::new();
        let mut last = None;
        while left > 0 {
            ctl.check()?;
            let n = left.min(buf.len() as u64) as usize;
            src.read_exact(&mut buf[..n])
                .map_err(|_| Error::backend("RomM download was interrupted or truncated"))?;
            if hash.is_some() {
                digest.update(&buf[..n]);
            }
            dst.write_all(&buf[..n])?;
            left -= n as u64;
            let pct = (self.bytes - left) * 100 / self.bytes;
            if last != Some(pct) {
                (ctl.progress)(pct as f32 / 100., "Downloading selected file from RomM");
                last = Some(pct);
            }
        }
        if src.read(&mut buf[..1])? != 0 {
            return Err(Error::conflict("RomM download exceeded the catalog size"));
        }
        if hash.is_some_and(|h| !h.eq_ignore_ascii_case(&format!("{:x}", digest.finalize()))) {
            return Err(Error::conflict(
                "RomM SHA-1 mismatch. Refresh the catalog and check the archive.",
            ));
        }
        dst.sync_all()?;
        Ok(())
    }
    pub fn probe(
        &self,
        cfg: &Config,
        agent: &ureq::Agent,
        cancel: &dyn Fn() -> bool,
    ) -> io::Result<Vec<crate::archive::Disc>> {
        let missing = std::cell::Cell::new(false);
        let reader = Ranges {
            missing: &missing,
            file: self,
            cfg,
            agent,
            cancel,
            pos: 0,
            start: 0,
            buf: vec![],
            requests: 0,
            stream: None,
        };
        let result = crate::archive::probe(reader, &self.path, self.bytes, cancel);
        // Disc parsers add context and may erase the underlying IO error kind.
        if missing.get() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "RomM file returned HTTP 404",
            ));
        }
        result
    }
}

// Bounded, seekable window for the existing ISO, ZIP and ZAR header readers.
struct Ranges<'a> {
    missing: &'a std::cell::Cell<bool>,
    file: &'a Download,
    cfg: &'a Config,
    agent: &'a ureq::Agent,
    cancel: &'a dyn Fn() -> bool,
    pos: u64,
    start: u64,
    buf: Vec<u8>,
    requests: usize,
    stream: Option<Box<dyn Read>>,
}
impl Seek for Ranges<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.file.bytes.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}
impl Read for Ranges<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.file.bytes || out.is_empty() {
            return Ok(0);
        }
        if (self.cancel)() {
            return Err(io::Error::other("Scan cancelled"));
        }
        if self.pos < self.start || self.pos - self.start >= self.buf.len() as u64 {
            // A deflated ZIP is a sequential read. Keep one HTTP response
            // open until the parser seeks instead of logging a new RomM
            // download for every buffer. Other formats only need small ranges.
            let zip = crate::archive::kind(&self.file.path) == Some("zip");
            let end = (self.pos + 256 * 1024).min(self.file.bytes);
            if !zip || self.pos != self.start + self.buf.len() as u64 || self.stream.is_none() {
                self.stream = None;
                self.requests += 1;
                if self.requests > 4096 {
                    return Err(io::Error::other("Too many RomM range requests"));
                }
                let last = if zip { self.file.bytes - 1 } else { end - 1 };
                self.stream = Some(
                    self.file
                        .request(self.cfg, self.agent, Some((self.pos, last)))
                        .inspect_err(|e| {
                            if e.kind() == io::ErrorKind::NotFound {
                                self.missing.set(true)
                            }
                        })?
                        .into_reader(),
                );
            }
            self.buf.resize((end - self.pos) as usize, 0);
            self.stream.as_mut().unwrap().read_exact(&mut self.buf)?;
            self.start = self.pos;
        }
        let n = (&self.buf[(self.pos - self.start) as usize..]).read(out)?;
        self.pos += n as u64;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
    };

    #[test]
    fn rejects_redirects_wrong_lengths_and_invalid_ranges() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let cfg = Config {
            base: format!("http://{}", listener.local_addr().unwrap()),
            token: "test".into(),
            api: true,
            root: "/unused".into(),
        };
        let d = Download {
            rom: 1,
            file: 2,
            platform: 62,
            path: "roms/xbox360/a.iso".into(),
            bytes: 4,
            modified: None,
            sha1: None,
        };
        let server = std::thread::spawn(move || {
            for response in [
                "302 Found\r\nLocation: /login",
                "200 OK\r\nContent-Length: 3",
                "200 OK\r\nContent-Length: 4",
                "206 Partial Content\r\nContent-Range: bytes 0-1/5",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                for line in BufReader::new(&stream).lines() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                write!(stream, "HTTP/1.1 {response}\r\nConnection: close\r\n\r\n").unwrap();
            }
        });
        let client = agent();
        for range in [None, None, Some((0, 1)), Some((0, 1))] {
            assert!(d.request(&cfg, &client, range).is_err());
        }
        server.join().unwrap();
    }
}
