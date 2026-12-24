//! A small FTP client written for the quirks of Aurora's FTP server on a modded Xbox 360:
//!
//! - `LIST` ignores its argument and lists the current folder, so a listing is always `CWD` first,
//!   then `LIST` with nothing after it;
//! - there is no `MLSD`/`MLST` and `SIZE` may not exist, so sizes come from listings;
//! - folders are made one level at a time with raw `MKD`, and "already exists" is not an error;
//! - the root lists the drives: `Hdd1`, `Usb0`, `Usb1`, `Game`, ...;
//! - verified partial uploads can use APPE even when REST is unavailable.
//!
//! It is blocking (std sockets) and meant to run inside `spawn_blocking` or a job.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, TcpStream, ToSocketAddrs},
    time::Duration,
};

use crate::error::Error;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TransferOptions {
    pub connect_timeout_secs: u64,
    pub operation_timeout_secs: u64,
    pub transfer_timeout_secs: u64,
    pub retries: u32,
    pub retry_delay_ms: u64,
    pub checksum_readback: bool,
    pub minimum_free_bytes: u64,
    pub manual_free_bytes: Option<u64>,
    pub manual_free_drive: String,
    pub allow_unknown_space: bool,
}
impl Default for TransferOptions {
    fn default() -> Self {
        Self {
            connect_timeout_secs: 8,
            operation_timeout_secs: 30,
            transfer_timeout_secs: 60,
            retries: 2,
            retry_delay_ms: 1000,
            checksum_readback: false,
            minimum_free_bytes: 1024 * 1024 * 1024,
            manual_free_bytes: None,
            manual_free_drive: "Hdd1".into(),
            allow_unknown_space: false,
        }
    }
}
impl TransferOptions {
    pub fn validate(&self) -> Result<(), Error> {
        if [
            self.connect_timeout_secs,
            self.operation_timeout_secs,
            self.transfer_timeout_secs,
        ]
        .iter()
        .any(|s| !(1..=3600).contains(s))
            || self.retries > 10
            || self.retry_delay_ms > 60000
        {
            return Err(Error::validation(
                "FTP timeouts must be 1–3600 seconds, retries 0–10, retry delay at most 60000 ms",
            ));
        }
        Ok(())
    }
}

/// Where and how to log in.
#[derive(Debug, Clone)]
pub struct Login {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

pub struct Ftp {
    login: Login,
    pub options: TransferOptions,
    pub manifest_dir: Option<PathBuf>,
    pub reuse_checksums: bool,
    pub repair: bool,
    pub job_id: Option<u64>,
    pub(crate) transfer_job: Option<std::sync::Arc<crate::jobs::Job>>,
    pub(crate) retain_god: bool,
    pub source_ref: Option<super::deployment::SourceRef>,
    rest: Option<bool>,
    crc_supported: Option<bool>,
    ctl: BufReader<TcpStream>,
    peer: IpAddr,
    store: Option<TcpStream>,
}

fn unreachable(host: &str, why: impl std::fmt::Display) -> Error {
    Error::coded(
        502,
        "CONSOLE_UNREACHABLE",
        format!(
            "Can't reach the console at {host}: {why}. Is it on, is Aurora running, and is FTP switched on in Aurora's settings?"
        ),
    )
}

fn ftp_err(code: u16, text: &str) -> Error {
    let t = text.trim();
    match code {
        530 => Error::coded(
            401,
            "CONSOLE_LOGIN",
            "The console refused the login. Aurora's FTP user and password are both `xbox` unless you changed them.",
        ),
        500 | 501 | 502 | 504 => Error::coded(
            422,
            "FTP_UNSUPPORTED",
            format!("Unsupported FTP command ({code} {t})"),
        ),
        421 | 425 | 426 | 450 | 451 | 452 => Error::coded(
            502,
            "FTP_TRANSIENT",
            format!("Temporary FTP error ({code} {t})"),
        ),
        550 => Error::not_found(format!("Not found on the console ({t})")),
        100..=399 => Error::coded(
            502,
            "FTP_PROTOCOL",
            format!("Unexpected FTP reply {code} {t}; the control channel may be out of sync"),
        ),
        _ => Error::backend(format!("The console answered {code} {t}")),
    }
}

/// Turn an Xbox-style path (`Hdd:\Aurora\x`, `Usb0:/Games`) or a plain one into the FTP path
/// Aurora shows: `/Hdd1/Aurora/x`. Backslashes become slashes and doubled slashes collapse.
pub fn ftp_path(path: &str) -> String {
    let mut p = path.replace('\\', "/");
    while p.contains("//") {
        p = p.replace("//", "/");
    }
    let lower = p.to_lowercase();
    for (prefix, drive) in [
        ("hdd1:", "Hdd1"),
        ("hdd:", "Hdd1"),
        ("usb0:", "Usb0"),
        ("usb1:", "Usb1"),
        ("usb:", "Usb0"),
        ("dvdrom0:", "Game"),
    ] {
        if lower.starts_with(prefix) {
            let rest = p[prefix.len()..].trim_matches('/');
            return if rest.is_empty() {
                format!("/{drive}")
            } else {
                format!("/{drive}/{rest}")
            };
        }
    }
    let p = p.trim_end_matches('/');
    if p.is_empty() {
        "/".into()
    } else if p.starts_with('/') {
        p.into()
    } else {
        format!("/{p}")
    }
}

/// Parent folder of an FTP path (`/` for a top-level name).
pub fn parent(path: &str) -> String {
    let p = path.trim_end_matches('/');
    match p.rsplit_once('/') {
        Some(("", _)) | None => "/".into(),
        Some((a, _)) => a.into(),
    }
}

/// The last part of an FTP path.
pub fn file_name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// One line of a `LIST` answer, in Unix (`drwxr-xr-x 1 x x 0 Jan 1 00:00 name`) or DOS
/// (`01-01-20 12:00AM <DIR> name`) style.
pub fn parse_list_line(line: &str) -> Option<Entry> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.trim().is_empty() || line.starts_with("total ") {
        return None;
    }
    let first = line.chars().next()?;
    let (name, is_dir, size) = if matches!(first, 'd' | '-' | 'l') {
        // Unix: eight whitespace-separated fields, then the name (which may contain spaces).
        let mut rest = line;
        let mut fields = Vec::new();
        for _ in 0..8 {
            rest = rest.trim_start();
            let end = rest.find(char::is_whitespace)?;
            fields.push(&rest[..end]);
            rest = &rest[end..];
        }
        let name = rest
            .strip_prefix(' ')
            .unwrap_or(rest)
            .trim_start_matches(' ');
        let size = fields[4].parse::<u64>().unwrap_or(0);
        (name.to_string(), first == 'd', size)
    } else if first.is_ascii_digit() {
        // DOS: date, time, <DIR> or size, name.
        let mut parts = line.split_whitespace();
        let (_d, _t) = (parts.next()?, parts.next()?);
        let kind = parts.next()?;
        let idx = line.find(kind)? + kind.len();
        let name = line[idx..].trim_start().to_string();
        let is_dir = kind.eq_ignore_ascii_case("<dir>");
        (name, is_dir, kind.replace(',', "").parse().unwrap_or(0))
    } else {
        return None;
    };
    let name = name.split(" -> ").next().unwrap_or(&name).to_string();
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    Some(Entry { name, is_dir, size })
}

impl Ftp {
    pub fn connect(login: &Login) -> Result<Ftp, Error> {
        Self::connect_with(login, TransferOptions::default())
    }
    pub fn connect_with(login: &Login, options: TransferOptions) -> Result<Ftp, Error> {
        options.validate()?;
        let addr = (login.host.as_str(), login.port)
            .to_socket_addrs()
            .map_err(|e| unreachable(&login.host, e))?
            .next()
            .ok_or_else(|| unreachable(&login.host, "no such host"))?;
        let sock =
            TcpStream::connect_timeout(&addr, Duration::from_secs(options.connect_timeout_secs))
                .map_err(|e| unreachable(&login.host, e))?;
        sock.set_read_timeout(Some(Duration::from_secs(options.operation_timeout_secs)))
            .ok();
        sock.set_write_timeout(Some(Duration::from_secs(options.operation_timeout_secs)))
            .ok();
        sock.set_nodelay(true).ok();
        let peer = addr.ip();
        let mut me = Ftp {
            login: login.clone(),
            options,
            manifest_dir: None,
            reuse_checksums: false,
            repair: false,
            job_id: None,
            source_ref: None,
            transfer_job: None,
            retain_god: false,
            rest: None,
            crc_supported: None,
            ctl: BufReader::new(sock),
            peer,
            store: None,
        };
        let (code, text) = me.reply()?;
        if code != 220 {
            return Err(ftp_err(code, &text));
        }
        let (code, text) = me.cmd(&format!("USER {}", login.user))?;
        match code {
            230 => {}
            331 | 332 => {
                let (code, text) = me.cmd(&format!("PASS {}", login.password))?;
                if code != 230 {
                    return Err(ftp_err(code, &text));
                }
            }
            _ => return Err(ftp_err(code, &text)),
        }
        me.expect("TYPE I", &[200])?;
        Ok(me)
    }

    pub fn reconnect(&mut self) -> Result<(), Error> {
        self.store.take();
        let mut fresh = Self::connect_with(&self.login, self.options.clone())?;
        fresh.job_id = self.job_id;
        fresh.transfer_job = self.transfer_job.clone();
        fresh.retain_god = self.retain_god;
        fresh.manifest_dir = self.manifest_dir.clone();
        fresh.reuse_checksums = self.reuse_checksums;
        fresh.repair = self.repair;
        fresh.rest = self.rest;
        fresh.crc_supported = self.crc_supported;
        fresh.source_ref = self.source_ref.clone();
        *self = fresh;
        Ok(())
    }

    /// Probe REST without requiring it for uploads or whole-file verification.
    pub fn restart(&mut self, offset: u64) -> Result<bool, Error> {
        if self.rest == Some(false) {
            return Ok(false);
        }
        match self.expect(&format!("REST {offset}"), &[350]) {
            Ok(_) => {
                self.rest = Some(true);
                Ok(true)
            }
            Err(Error::Coded { code, .. }) if code == "FTP_UNSUPPORTED" => {
                self.rest = Some(false);
                self.reconnect()?;
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    pub fn probe_restart(&mut self) -> Result<bool, Error> {
        self.rest = None;
        self.restart(0)
    }

    /// Aurora SITE extension. Only accept a single unambiguous decimal byte count.
    pub fn free_space(&mut self, drive: &str) -> Result<(Option<u64>, String), Error> {
        if !drive.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(Error::validation("Invalid drive name"));
        }
        self.expect(&format!("CWD /{drive}"), &[250, 200])?;
        let (code, text) = self.cmd("SITE DRIVEBYTESFREE")?;
        let detail = format!("{code} {}", text.trim());
        if matches!(code, 200 | 211 | 213) {
            let values: Vec<u64> = text
                .split_whitespace()
                .filter_map(|s| s.trim_matches([',', '.']).parse().ok())
                .collect();
            return Ok((
                if values.len() == 1 {
                    Some(values[0])
                } else {
                    None
                },
                detail,
            ));
        }
        self.reconnect()?;
        if matches!(code, 500 | 501 | 502 | 504 | 550) {
            Ok((None, detail))
        } else {
            Err(ftp_err(code, &text))
        }
    }

    // A disconnect may mean the command already took effect. Never reconnect and retry it.
    pub(super) fn finish_copy(&mut self, action: super::completion::Action) -> Result<(), Error> {
        use super::completion::Action;
        let command = match action {
            Action::None => return Ok(()),
            Action::RestartAurora => "SITE RESTART",
            Action::Reboot => "SITE REBOOT",
        };
        let (code, text) = self.cmd(command)?;
        if (200..300).contains(&code) {
            Ok(())
        } else {
            Err(ftp_err(code, &text))
        }
    }

    pub fn diagnostic(&mut self, command: &str) -> Result<Option<String>, Error> {
        if !matches!(
            command,
            "FEAT" | "SYST" | "HELP SITE" | "SITE REVISION" | "SITE STORAGEINFO"
        ) {
            return Err(Error::validation("Not a diagnostic command"));
        }
        let (code, text) = self.cmd(command)?;
        if (200..300).contains(&code) {
            return Ok(Some(text));
        }
        self.reconnect()?;
        if matches!(code, 500 | 501 | 502 | 504 | 550) {
            Ok(None)
        } else {
            Err(ftp_err(code, &text))
        }
    }

    /// XCRC is optional. Parse only an unambiguous eight-digit hexadecimal checksum.
    pub fn remote_crc32(&mut self, path: &str) -> Result<Option<u32>, Error> {
        if self.crc_supported.is_none() {
            let features = self.diagnostic("FEAT")?.unwrap_or_default();
            self.crc_supported = Some(features.lines().any(|l| {
                l.trim()
                    .split_whitespace()
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case("XCRC"))
            }));
        }
        if self.crc_supported == Some(false) {
            return Ok(None);
        }
        let (code, text) = self.cmd(&format!("XCRC {}", ftp_path(path)))?;
        if matches!(code, 200 | 211 | 213 | 250) {
            let checks: Vec<_> = text
                .split_whitespace()
                .filter(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .collect();
            if checks.len() == 1 {
                return Ok(u32::from_str_radix(checks[0], 16).ok());
            }
            return Ok(None);
        }
        self.reconnect()?;
        if matches!(code, 500 | 501 | 502 | 504) {
            self.crc_supported = Some(false);
            Ok(None)
        } else {
            Err(ftp_err(code, &text))
        }
    }

    pub fn retryable(e: &Error) -> bool {
        matches!(e, Error::Coded { code, .. } if code == "CONSOLE_UNREACHABLE" || code == "FTP_TRANSIENT" || code == "FTP_PROTOCOL")
    }

    /// Read one reply, joining a multi-line one (`123-...` until `123 ...`).
    fn reply(&mut self) -> Result<(u16, String), Error> {
        let mut text = String::new();
        let mut code = 0u16;
        loop {
            let mut line = String::new();
            let n = self
                .ctl
                .read_line(&mut line)
                .map_err(|e| unreachable(&self.login.host, e))?;
            if n == 0 {
                return Err(unreachable(&self.login.host, "the connection closed"));
            }
            let l = line.trim_end();
            if l.len() < 3 {
                continue;
            }
            let c = l.get(..3).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
            if code == 0 {
                code = c;
            }
            // FEAT and SITE multi-line replies contain unnumbered payload lines.
            // Stripping four bytes from those destroys capability names and drive labels.
            text.push_str(if c != 0 { l.get(4..).unwrap_or("") } else { l });
            text.push('\n');
            if c == code && l.as_bytes().get(3) != Some(&b'-') {
                return Ok((code, text));
            }
        }
    }

    fn cmd(&mut self, line: &str) -> Result<(u16, String), Error> {
        if line.contains(['\r', '\n']) {
            return Err(Error::validation("FTP command contains a newline"));
        }
        let host = self.login.host.clone();
        let w = self.ctl.get_mut();
        w.write_all(format!("{line}\r\n").as_bytes())
            .map_err(|e| unreachable(&host, e))?;
        self.reply()
    }

    fn expect(&mut self, line: &str, ok: &[u16]) -> Result<String, Error> {
        let (code, text) = self.cmd(line)?;
        if ok.contains(&code) {
            Ok(text)
        } else {
            Err(ftp_err(code, &text))
        }
    }

    fn data(&mut self) -> Result<TcpStream, Error> {
        let text = self.expect("PASV", &[227])?;
        let open = text
            .find('(')
            .ok_or_else(|| Error::backend("Odd PASV answer"))?;
        let close = text
            .find(')')
            .ok_or_else(|| Error::backend("Odd PASV answer"))?;
        let n: Vec<u16> = text[open + 1..close]
            .split(',')
            .filter_map(|x| x.trim().parse().ok())
            .collect();
        if n.len() != 6 || n.iter().any(|v| *v > 255) {
            return Err(Error::backend("Odd PASV answer"));
        }
        // The address in the answer can be wrong behind NAT or on odd firmwares: use the one we dialled.
        let addr = std::net::SocketAddr::new(self.peer, n[4] * 256 + n[5]);
        let s = TcpStream::connect_timeout(
            &addr,
            Duration::from_secs(self.options.connect_timeout_secs),
        )
        .map_err(|e| unreachable(&self.login.host, e))?;
        s.set_read_timeout(Some(Duration::from_secs(
            self.options.transfer_timeout_secs,
        )))
        .ok();
        s.set_write_timeout(Some(Duration::from_secs(
            self.options.transfer_timeout_secs,
        )))
        .ok();
        Ok(s)
    }

    /// The entries of a folder (`CWD`, then a bare `LIST`).
    pub fn list(&mut self, path: &str) -> Result<Vec<Entry>, Error> {
        let path = ftp_path(path);
        self.expect(&format!("CWD {path}"), &[250, 200])?;
        let mut d = self.data()?;
        let (code, text) = self.cmd("LIST")?;
        if !matches!(code, 125 | 150) {
            return Err(ftp_err(code, &text));
        }
        let mut raw = Vec::new();
        d.read_to_end(&mut raw)
            .map_err(|e| unreachable(&self.login.host, e))?;
        drop(d);
        let (code, text) = self.reply()?;
        if !matches!(code, 226 | 250) {
            return Err(ftp_err(code, &text));
        }
        Ok(String::from_utf8_lossy(&raw)
            .lines()
            .filter_map(parse_list_line)
            .collect())
    }

    /// What is at `path`, found from its folder's listing.
    pub fn stat(&mut self, path: &str) -> Result<Option<Entry>, Error> {
        let path = ftp_path(path);
        if path == "/" {
            return Ok(Some(Entry {
                name: String::new(),
                is_dir: true,
                size: 0,
            }));
        }
        match self.list(&parent(&path)) {
            Ok(es) => Ok(es
                .into_iter()
                .find(|e| e.name.eq_ignore_ascii_case(file_name(&path)))),
            Err(Error::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Require a new leaf. Never adopt an existing folder for diagnostic writes.
    pub(crate) fn mkdir_new(&mut self, path: &str) -> Result<(), Error> {
        if self.stat(path)?.is_some() {
            return Err(Error::conflict("Test folder already exists"));
        }
        self.expect(&format!("MKD {}", ftp_path(path)), &[257, 250])?;
        Ok(())
    }

    /// Make a folder and any missing ones above it.
    pub fn mkdir_p(&mut self, path: &str) -> Result<(), Error> {
        let path = ftp_path(path);
        let mut cur = String::new();
        for part in path.split('/').filter(|p| !p.is_empty()) {
            cur = format!("{cur}/{part}");
            // Aurora answers an error when it exists; that is fine.
            let (code, text) = self.cmd(&format!("MKD {cur}"))?;
            if !matches!(code, 257 | 250) && !self.stat(&cur)?.is_some_and(|e| e.is_dir) {
                return Err(ftp_err(code, &text));
            }
        }
        Ok(())
    }

    pub fn delete_file(&mut self, path: &str) -> Result<(), Error> {
        self.expect(&format!("DELE {}", ftp_path(path)), &[250, 200])
            .map(|_| ())
    }

    pub fn remove_dir(&mut self, path: &str) -> Result<(), Error> {
        self.expect(&format!("RMD {}", ftp_path(path)), &[250, 200])
            .map(|_| ())
    }

    /// Delete a folder and everything in it, files first and folders innermost first.
    pub fn delete_tree(&mut self, path: &str) -> Result<(), Error> {
        let path = ftp_path(path);
        if path == "/" || path.matches('/').count() < 2 {
            return Err(Error::validation(
                "Refusing to delete a whole drive or the top of the console",
            ));
        }
        let mut dirs = vec![path.clone()];
        let mut stack = vec![path.clone()];
        let mut files = Vec::new();
        while let Some(d) = stack.pop() {
            for e in self.list(&d)? {
                let child = format!("{d}/{}", e.name);
                if e.is_dir {
                    dirs.push(child.clone());
                    stack.push(child);
                } else {
                    files.push(child);
                }
            }
        }
        for f in files {
            self.delete_file(&f)?;
        }
        for d in dirs.into_iter().rev() {
            self.remove_dir(&d)?;
        }
        Ok(())
    }

    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        self.expect(&format!("RNFR {}", ftp_path(from)), &[350])?;
        self.expect(&format!("RNTO {}", ftp_path(to)), &[250, 200])
            .map(|_| ())
    }

    /// Read up to `len` bytes of a file from `offset`.
    pub fn read(&mut self, path: &str, offset: u64, len: u64) -> Result<Vec<u8>, Error> {
        let path = ftp_path(path);
        let skip = if offset > 0 && !self.restart(offset)? {
            offset
        } else {
            0
        };
        let mut d = self.data()?;
        let (code, text) = self.cmd(&format!("RETR {path}"))?;
        if !matches!(code, 125 | 150) {
            return Err(ftp_err(code, &text));
        }
        if skip > 0 {
            std::io::copy(&mut (&mut d).take(skip), &mut std::io::sink())?;
        }
        let mut out = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        while (out.len() as u64) < len {
            let want = buf.len().min((len - out.len() as u64) as usize);
            let n = d
                .read(&mut buf[..want])
                .map_err(|e| unreachable(&self.login.host, e))?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        drop(d);
        // Stopping early makes the server say 426; reading the whole thing says 226.
        let (code, text) = self.reply()?;
        if !matches!(code, 226 | 250 | 426 | 451 | 425) {
            return Err(ftp_err(code, &text));
        }
        if !matches!(code, 226 | 250) {
            self.reconnect()?;
        }
        Ok(out)
    }

    /// Stream a whole file (from `offset`) into `out`, calling `progress` with the bytes so far.
    /// Reading to the end means the server finishes the transfer itself, so there is no early
    /// close for a server to be slow about.
    pub fn read_to(
        &mut self,
        path: &str,
        offset: u64,
        out: &mut dyn Write,
        progress: &mut dyn FnMut(u64) -> Result<(), Error>,
    ) -> Result<u64, Error> {
        let path = ftp_path(path);
        let skip = if offset > 0 && !self.restart(offset)? {
            offset
        } else {
            0
        };
        let mut d = self.data()?;
        let (code, text) = self.cmd(&format!("RETR {path}"))?;
        if !matches!(code, 125 | 150) {
            return Err(ftp_err(code, &text));
        }
        if skip > 0 {
            std::io::copy(&mut (&mut d).take(skip), &mut std::io::sink())?;
        }
        let mut buf = vec![0u8; 256 * 1024];
        let mut total = 0u64;
        loop {
            let n = d
                .read(&mut buf)
                .map_err(|e| unreachable(&self.login.host, e))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            total += n as u64;
            progress(total)?;
        }
        drop(d);
        let (code, text) = self.reply()?;
        if !matches!(code, 226 | 250) {
            return Err(ftp_err(code, &text));
        }
        Ok(total)
    }

    /// Only called for a verified, nonempty temporary prefix. A rejected APPE
    /// can leave a passive socket or a late reply, so discard that session.
    pub fn append_start(&mut self, path: &str) -> Result<bool, Error> {
        let d = self.data()?;
        let (code, text) = self.cmd(&format!("APPE {}", ftp_path(path)))?;
        match code {
            125 | 150 => {
                self.store = Some(d);
                Ok(true)
            }
            500 | 501 | 502 | 504 | 550 => {
                drop(d);
                self.reconnect()?;
                Ok(false)
            }
            _ => Err(ftp_err(code, &text)),
        }
    }

    /// Start writing a file. Follow with `store_write` calls and one `store_finish`.
    pub fn store_start(&mut self, path: &str) -> Result<(), Error> {
        let path = ftp_path(path);
        if let Some(dir) = path.rsplit_once('/').map(|(d, _)| d.to_string())
            && !dir.is_empty()
        {
            self.mkdir_p(&dir)?;
        }
        let d = self.data()?;
        let (code, text) = self.cmd(&format!("STOR {path}"))?;
        if !matches!(code, 125 | 150) {
            return Err(ftp_err(code, &text));
        }
        self.store = Some(d);
        Ok(())
    }

    pub fn store_write(&mut self, data: &[u8]) -> Result<(), Error> {
        let host = self.login.host.clone();
        let d = self
            .store
            .as_mut()
            .ok_or_else(|| Error::backend("No file is being written"))?;
        d.write_all(data).map_err(|e| unreachable(&host, e))
    }

    pub fn store_finish(&mut self) -> Result<(), Error> {
        if let Some(mut d) = self.store.take() {
            let _ = d.flush();
            let _ = d.shutdown(std::net::Shutdown::Write);
            drop(d);
            let (code, text) = self.reply()?;
            if !matches!(code, 226 | 250) {
                return Err(ftp_err(code, &text));
            }
        }
        Ok(())
    }

    /// Give up on a half-written file (the data connection is dropped).
    pub fn store_abort(&mut self) {
        if self.store.take().is_some() {
            let _ = self.reply();
        }
    }

    pub fn quit(mut self) {
        // A server still consuming STOR/APPE waits for EOF before handling QUIT.
        // Drop both sockets on cancellation instead of waiting for the command timeout.
        if self.store.is_none() {
            let _ = self.cmd("QUIT");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_an_unfinished_upload_does_not_wait_for_a_reply() {
        let tmp = crate::console::pipeline::Scratch::new(&std::env::temp_dir()).unwrap();
        std::fs::create_dir(tmp.0.join("Hdd1")).unwrap();
        let server = crate::console::fake::start(&tmp.0, "xbox", "xbox").unwrap();
        let mut ftp = Ftp::connect(&Login {
            host: "127.0.0.1".into(),
            port: server.addr.port(),
            user: "xbox".into(),
            password: "xbox".into(),
        })
        .unwrap();
        ftp.store_start("/Hdd1/unfinished").unwrap();
        ftp.store_write(b"prefix").unwrap();
        let start = std::time::Instant::now();
        ftp.quit();
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn xbox_paths_become_ftp_paths() {
        assert_eq!(ftp_path("Hdd:\\Aurora\\User"), "/Hdd1/Aurora/User");
        assert_eq!(ftp_path("Usb0:\\"), "/Usb0");
        assert_eq!(ftp_path("usb1:/Games//x"), "/Usb1/Games/x");
        assert_eq!(ftp_path("Hdd1/Games"), "/Hdd1/Games");
        assert_eq!(ftp_path(""), "/");
        assert_eq!(parent("/Hdd1/Games/x"), "/Hdd1/Games");
        assert_eq!(parent("/Hdd1"), "/");
        assert_eq!(file_name("/Hdd1/Games/x/"), "x");
    }

    #[test]
    fn list_lines_in_unix_and_dos_style() {
        let d =
            parse_list_line("drwxr-xr-x   1 root  root         0 Jan 01  2010 My Game").unwrap();
        assert_eq!(
            d,
            Entry {
                name: "My Game".into(),
                is_dir: true,
                size: 0
            }
        );
        let f = parse_list_line("-rw-r--r-- 1 x x 123456 Jan 01 00:00 Data0000").unwrap();
        assert_eq!(
            (f.name.as_str(), f.is_dir, f.size),
            ("Data0000", false, 123456)
        );
        let dos = parse_list_line("01-01-12  12:00AM       <DIR>          Hdd1").unwrap();
        assert_eq!((dos.name.as_str(), dos.is_dir), ("Hdd1", true));
        let dos_file = parse_list_line("01-01-12  12:00AM          1,024 a b.xex").unwrap();
        assert_eq!((dos_file.name.as_str(), dos_file.size), ("a b.xex", 1024));
        assert!(parse_list_line("total 4").is_none());
        assert!(parse_list_line("drwxr-xr-x 1 x x 0 Jan 01 00:00 ..").is_none());
    }
}
