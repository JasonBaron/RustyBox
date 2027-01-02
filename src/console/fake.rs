//! A pretend Aurora FTP server on a folder, for tests and `--mock`. It has Aurora's quirks on
//! purpose: `LIST` ignores its argument, `MLSD` and `SIZE` don't exist, and `STOR` won't make
//! folders, so the real client has to `CWD`, make folders itself and so on.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

pub struct FakeAurora {
    pub actions: Arc<AtomicUsize>,
    pub addr: SocketAddr,
    pub root: PathBuf,
}

struct Cfg {
    actions: Arc<AtomicUsize>,
    root: PathBuf,
    user: String,
    pass: String,
    quirks: Quirks,
    stores: AtomicUsize,
}

/// Ways a real console's FTP server might differ from the usual, for tests.
#[derive(Debug, Clone, Copy, Default)]
pub struct Quirks {
    /// List in the DOS style (`01-01-10  12:00AM  <DIR>  name`) instead of the Unix one.
    pub dos_list: bool,
    /// Say a wrong address in the passive-mode answer (as a server behind NAT might).
    pub wrong_pasv_ip: bool,
    pub reject_rest: bool,
    pub fail_stor_once: bool,
    pub drop_stor_once: bool,
    pub append: bool,
    pub fail_all_stores: bool,
    pub corrupt_upload: bool,
    pub xcrc: bool,
    pub no_space_reporting: bool,
    pub available_bytes: Option<u64>,
}

/// Start serving `root` on a free port of the loopback address. The thread runs until the
/// process ends.
pub fn start(root: &Path, user: &str, pass: &str) -> std::io::Result<FakeAurora> {
    start_with(root, user, pass, Quirks::default())
}

pub fn start_with(
    root: &Path,
    user: &str,
    pass: &str,
    quirks: Quirks,
) -> std::io::Result<FakeAurora> {
    fs::create_dir_all(root)?;
    let root = fs::canonicalize(root)?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let actions = Arc::new(AtomicUsize::new(0));
    let cfg = Arc::new(Cfg {
        actions: actions.clone(),
        root: root.clone(),
        user: user.into(),
        pass: pass.into(),
        quirks,
        stores: AtomicUsize::new(0),
    });
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let cfg = cfg.clone();
            thread::spawn(move || {
                let _ = session(conn, &cfg);
            });
        }
    });
    Ok(FakeAurora {
        addr,
        root,
        actions,
    })
}

fn say(w: &mut TcpStream, s: &str) -> std::io::Result<()> {
    w.write_all(format!("{s}\r\n").as_bytes())
}

/// A virtual path (absolute, or relative to `cwd`) made absolute with no `.` or `..`.
fn norm(cwd: &str, arg: &str) -> Option<String> {
    let base = if arg.starts_with('/') {
        String::new()
    } else {
        cwd.to_string()
    };
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for p in arg.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            x => parts.push(x),
        }
    }
    Some(format!("/{}", parts.join("/")))
}

fn real(cfg: &Cfg, v: &str) -> PathBuf {
    cfg.root.join(v.trim_start_matches('/'))
}

fn list_line(p: &Path, dos: bool) -> Option<String> {
    let m = fs::metadata(p).ok()?;
    let name = p.file_name()?.to_string_lossy();
    if dos {
        return Some(if m.is_dir() {
            format!("01-01-10  12:00AM       <DIR>          {name}")
        } else {
            format!("01-01-10  12:00AM {:>14} {name}", m.len())
        });
    }
    Some(format!(
        "{}rwxr-xr-x   1 root  root  {:>12} Jan 01  2010 {name}",
        if m.is_dir() { 'd' } else { '-' },
        if m.is_dir() { 0 } else { m.len() }
    ))
}

fn session(conn: TcpStream, cfg: &Cfg) -> std::io::Result<()> {
    let mut w = conn.try_clone()?;
    let mut r = BufReader::new(conn);
    say(&mut w, "220 Aurora FTP (pretend)")?;
    let (mut cwd, mut authed, mut user_ok) = ("/".to_string(), false, false);
    let (mut pasv, mut rnfr, mut rest): (Option<TcpListener>, Option<PathBuf>, u64) =
        (None, None, 0);
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let l = line.trim_end();
        let (cmd, arg) = l.split_once(' ').unwrap_or((l, ""));
        let cmd = cmd.to_uppercase();
        if !authed && !matches!(cmd.as_str(), "USER" | "PASS" | "QUIT") {
            say(&mut w, "530 Please log in")?;
            continue;
        }
        match cmd.as_str() {
            "USER" => {
                user_ok = arg == cfg.user;
                say(&mut w, "331 Password please")?;
            }
            "PASS" => {
                if user_ok && arg == cfg.pass {
                    authed = true;
                    say(&mut w, "230 Welcome")?;
                } else {
                    say(&mut w, "530 Login incorrect")?;
                }
            }
            "FEAT" if cfg.quirks.xcrc => say(
                &mut w,
                "211-Extensions supported:\r\n XCRC filename\r\n UTF8\r\n211 END",
            )?,
            "XCRC" if cfg.quirks.xcrc => {
                match norm(&cwd, arg)
                    .map(|v| real(cfg, &v))
                    .filter(|p| p.is_file())
                {
                    Some(p) => say(
                        &mut w,
                        &format!(
                            "211-Calculating CRC32 hash, please wait...\r\n {:08X}\r\n211 END",
                            crc32fast::hash(&fs::read(p)?)
                        ),
                    )?,
                    None => say(&mut w, "550 No such file")?,
                }
            }
            "SITE" if !cfg.quirks.no_space_reporting && arg == "DRIVEBYTESFREE" => {
                let response = if cwd.split('/').filter(|p| !p.is_empty()).count() == 1 {
                    format!(
                        "211 {}",
                        cfg.quirks.available_bytes.unwrap_or(1_000_000_000_000)
                    )
                } else {
                    "500 Execution failed".into()
                };
                say(&mut w, &response)?;
            }
            "HELP" if arg == "SITE" => say(
                &mut w,
                "211-SITE Commands\r\n Command:  SITE RESTART\r\n Command:  SITE REBOOT\r\n211 END",
            )?,
            "SITE" if matches!(arg, "RESTART" | "REBOOT") => {
                cfg.actions.fetch_add(1, Ordering::SeqCst);
                say(&mut w, "200 Simulated action")?;
            }
            "SITE" if arg == "REVISION" => say(&mut w, "200 Aurora test revision")?,
            "SITE" if !cfg.quirks.no_space_reporting && arg == "STORAGEINFO" => say(
                &mut w,
                "211-Storage Space Information\r\n Hdd1: 10.0 GB / 20.0 GB [50.0% free]\r\n211 END",
            )?,
            "TYPE" => say(&mut w, "200 OK")?,
            "NOOP" => say(&mut w, "200 OK")?,
            "SYST" => say(&mut w, "215 UNIX Type: L8")?,
            "PWD" => say(&mut w, &format!("257 \"{cwd}\""))?,
            "QUIT" => {
                say(&mut w, "221 Bye")?;
                return Ok(());
            }
            "CWD" => match norm(&cwd, arg).filter(|v| real(cfg, v).is_dir()) {
                Some(v) => {
                    cwd = v;
                    say(&mut w, "250 OK")?;
                }
                None => say(&mut w, "550 No such folder")?,
            },
            "PASV" => {
                let l = TcpListener::bind("127.0.0.1:0")?;
                let p = l.local_addr()?.port();
                pasv = Some(l);
                let ip = if cfg.quirks.wrong_pasv_ip {
                    "10,99,99,99"
                } else {
                    "127,0,0,1"
                };
                say(
                    &mut w,
                    &format!("227 Entering Passive Mode ({ip},{},{})", p / 256, p % 256),
                )?;
            }
            "REST" => {
                if cfg.quirks.reject_rest {
                    say(&mut w, "502 REST unsupported")?;
                    continue;
                }
                rest = arg.parse().unwrap_or(0);
                say(&mut w, "350 OK")?;
            }
            "LIST" => {
                // Aurora ignores the argument and lists the current folder.
                let Some(l) = pasv.take() else {
                    say(&mut w, "425 Use PASV first")?;
                    continue;
                };
                say(&mut w, "150 Here it comes")?;
                let (mut d, _) = l.accept()?;
                let mut names: Vec<_> = fs::read_dir(real(cfg, &cwd))?
                    .flatten()
                    .map(|e| e.path())
                    .collect();
                names.sort();
                for p in names {
                    if let Some(s) = list_line(&p, cfg.quirks.dos_list) {
                        d.write_all(format!("{s}\r\n").as_bytes())?;
                    }
                }
                drop(d);
                say(&mut w, "226 Done")?;
            }
            "RETR" => {
                let p = norm(&cwd, arg).map(|v| real(cfg, &v));
                let (Some(p), Some(l)) = (p.filter(|p| p.is_file()), pasv.take()) else {
                    say(&mut w, "550 No such file")?;
                    continue;
                };
                say(&mut w, "150 Sending")?;
                let (mut d, _) = l.accept()?;
                let mut f = fs::File::open(&p)?;
                f.seek(SeekFrom::Start(std::mem::take(&mut rest)))?;
                let ok = std::io::copy(&mut f, &mut d).is_ok();
                drop(d);
                say(&mut w, if ok { "226 Done" } else { "426 Aborted" })?;
            }
            "APPE" if !cfg.quirks.append => {
                pasv.take();
                say(&mut w, "502 Command not found")?;
            }
            "STOR" | "APPE" => {
                let attempt = cfg.stores.fetch_add(1, Ordering::SeqCst);
                if cfg.quirks.fail_all_stores || (cfg.quirks.fail_stor_once && attempt == 0) {
                    pasv.take();
                    say(&mut w, "451 Temporary write failure")?;
                    continue;
                }
                let p = norm(&cwd, arg).map(|v| real(cfg, &v));
                let Some(l) = pasv.take() else {
                    say(&mut w, "425 Use PASV first")?;
                    continue;
                };
                // Unlike a friendlier server, this one won't make folders.
                let Some(p) = p.filter(|p| p.parent().is_some_and(|d| d.is_dir())) else {
                    say(&mut w, "550 No such folder")?;
                    continue;
                };
                say(&mut w, "150 Receiving")?;
                let (mut d, _) = l.accept()?;
                let mut f = if cmd == "APPE" {
                    fs::OpenOptions::new().append(true).open(&p)?
                } else {
                    fs::File::create(&p)?
                };
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = d.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    f.write_all(&buf[..n])?;
                    if cfg.quirks.drop_stor_once && attempt == 0 {
                        return Ok(());
                    }
                }
                if cfg.quirks.corrupt_upload && f.metadata()?.len() > 0 {
                    f.seek(SeekFrom::Start(0))?;
                    f.write_all(&[255])?;
                }
                say(&mut w, "226 Done")?;
            }
            "MKD" => match norm(&cwd, arg).map(|v| real(cfg, &v)) {
                Some(p) if !p.exists() && p.parent().is_some_and(|d| d.is_dir()) => {
                    fs::create_dir(&p)?;
                    say(&mut w, "257 Created")?;
                }
                _ => say(&mut w, "550 Can't make it")?,
            },
            "DELE" => match norm(&cwd, arg).map(|v| real(cfg, &v)) {
                Some(p) if p.is_file() => {
                    fs::remove_file(p)?;
                    say(&mut w, "250 Deleted")?;
                }
                _ => say(&mut w, "550 No such file")?,
            },
            "RMD" => match norm(&cwd, arg).map(|v| real(cfg, &v)) {
                Some(p) if p.is_dir() && fs::remove_dir(&p).is_ok() => say(&mut w, "250 Removed")?,
                _ => say(&mut w, "550 Can't remove it")?,
            },
            "RNFR" => match norm(&cwd, arg).map(|v| real(cfg, &v)) {
                Some(p) if p.exists() => {
                    rnfr = Some(p);
                    say(&mut w, "350 Ready")?;
                }
                _ => say(&mut w, "550 No such file")?,
            },
            "RNTO" => match (rnfr.take(), norm(&cwd, arg).map(|v| real(cfg, &v))) {
                (Some(a), Some(b)) if !b.exists() && fs::rename(&a, &b).is_ok() => {
                    say(&mut w, "250 Renamed")?
                }
                _ => say(&mut w, "550 Can't rename")?,
            },
            // Aurora has neither.
            "MLSD" | "MLST" => say(&mut w, "500 Not understood")?,
            "SIZE" | "FEAT" => say(&mut w, "502 Not implemented")?,
            _ => say(&mut w, "500 Not understood")?,
        }
    }
}
