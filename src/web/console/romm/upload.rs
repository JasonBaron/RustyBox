//! Explicit, create-only ISO storage using RomM's chunked API.
use super::*;
use std::path::Path;

const MAX_CHUNK: usize = 4 * 1024 * 1024;

pub(in crate::web::console) fn target(
    st: &AppState,
    title: &str,
    filename: &str,
) -> Result<u64, Error> {
    let cfg = Config::env().ok_or_else(|| Error::validation("Configure RomM first"))?;
    let indexed = Catalog::load(&st.cfg.config_dir)
        .ok_or_else(|| Error::validation("Refresh the RomM catalog before importing"))?;
    if indexed.artwork_titles(&st.db)?.contains_key(title) {
        return Err(Error::conflict(
            "This title is already indexed in RomM. Choose local storage only.",
        ));
    }
    let live = Catalog::fetch(&cfg)?;
    if live.platform != indexed.platform {
        return Err(Error::conflict(
            "The Xbox 360 platform changed. Refresh RomM.",
        ));
    }
    if live.entries.keys().any(|name| {
        name.rsplit('/')
            .next()
            .is_some_and(|n| n.eq_ignore_ascii_case(filename))
    }) {
        return Err(Error::conflict("This ISO is already present in RomM"));
    }
    Ok(live.platform)
}

fn response(result: Result<ureq::Response, ureq::Error>) -> Result<ureq::Response, Error> {
    match result {
        Ok(r) if (200..300).contains(&r.status()) => Ok(r),
        Err(ureq::Error::Status(409, _)) => Err(Error::conflict("RomM already has this file")),
        Err(ureq::Error::Status(401 | 403, _)) => Err(Error::validation(
            "RomM needs ROM write permission for uploads",
        )),
        _ => Err(Error::backend(
            "RomM upload failed. Check the connection and RomM's chunked upload API.",
        )),
    }
}

pub(in crate::web::console) fn store(
    cfg: &Config,
    platform: u64,
    filename: &str,
    iso: &Path,
    ctl: &Ctl,
) -> Result<(), Error> {
    let agent = crate::romm::agent();
    let request = |method: &str, suffix: &str| {
        agent
            .request(method, &format!("{}/api/roms/upload/{suffix}", cfg.base))
            .set("Authorization", &format!("Bearer {}", cfg.token))
    };
    let mut file = std::fs::File::open(iso)?;
    let size = file.metadata()?.len();
    if size == 0 {
        return Err(Error::validation("Cannot upload an empty ISO"));
    }
    // RomM calculates each non-final chunk from the declared size and count.
    let chunks = size.div_ceil(MAX_CHUNK as u64);
    let chunk_size = size.div_ceil(chunks);
    ctl.check()?;
    let start = response(
        request("POST", "start")
            .set("x-upload-platform", &platform.to_string())
            .set("x-upload-filename", filename)
            .set("x-upload-total-size", &size.to_string())
            .set("x-upload-total-chunks", &chunks.to_string())
            .send_json(json!({"overwrite":false})),
    )?;
    let info: Value = serde_json::from_reader(start.into_reader().take(8192))?;
    let id = info["upload_id"]
        .as_str()
        .filter(|s| s.len() == 36 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
        .ok_or_else(|| Error::backend("Unexpected RomM upload ID"))?;
    let result = (|| {
        let mut buf = vec![0u8; chunk_size as usize];
        let mut left = size;
        for idx in 0..chunks {
            ctl.check()?;
            let n = left.min(chunk_size) as usize;
            file.read_exact(&mut buf[..n])?;
            let r = response(
                request("PUT", id)
                    .set("x-chunk-index", &idx.to_string())
                    .set("Content-Type", "application/octet-stream")
                    .send_bytes(&buf[..n]),
            )?;
            let ack: Value = serde_json::from_reader(r.into_reader().take(8192))?;
            if ack["received"] != idx + 1 || ack["total"] != chunks {
                return Err(Error::backend(
                    "RomM did not acknowledge the expected ISO chunks",
                ));
            }
            left -= n as u64;
            (ctl.progress)((idx + 1) as f32 / chunks as f32, "Uploading ISO to RomM");
        }
        ctl.check()?;
        response(request("POST", &format!("{id}/complete")).call())?;
        Ok(())
    })();
    if result.is_err() {
        let _ = request("POST", &format!("{id}/cancel")).call();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };
    #[test]
    fn xex_romm_upload_completes_or_cancels_only_its_own_session() {
        let id = "12345678-1234-1234-1234-123456789012";
        for fail in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let cfg = Config {
                api: true,
                base: format!("http://{}", listener.local_addr().unwrap()),
                token: "test".to_owned(),
                root: PathBuf::new(),
            };
            let server = std::thread::spawn(move || {
                for step in 0..4 {
                    let (mut socket, _) = listener.accept().unwrap();
                    let mut reader = BufReader::new(&socket);
                    let mut headers = String::new();
                    while !headers.ends_with("\r\n\r\n") {
                        assert!(reader.read_line(&mut headers).unwrap() > 0);
                    }
                    let headers = headers.to_lowercase();
                    let size = headers
                        .lines()
                        .find_map(|s| s.strip_prefix("content-length: "))
                        .map(|s| s.parse::<usize>().unwrap())
                        .unwrap_or(0);
                    let mut body = vec![0; size];
                    reader.read_exact(&mut body).unwrap();
                    let (status, reply) = match step {
                        0 => {
                            assert!(headers.starts_with("post /api/roms/upload/start "));
                            assert!(headers.contains("x-upload-platform: 19"));
                            assert!(headers.contains("x-upload-filename: test.iso"));
                            assert_eq!(
                                serde_json::from_slice::<Value>(&body).unwrap()["overwrite"],
                                false
                            );
                            ("200 OK", json!({"upload_id":id}))
                        }
                        1 | 2 => {
                            assert!(headers.starts_with(&format!("put /api/roms/upload/{id} ")));
                            assert!(headers.contains(&format!("x-chunk-index: {}", step - 1)));
                            let expected = if step == 1 {
                                MAX_CHUNK / 2 + 1
                            } else {
                                MAX_CHUNK / 2
                            };
                            assert_eq!(body.len(), expected);
                            assert!(body.iter().all(|&v| v == 42));
                            if fail && step == 2 {
                                ("403 Forbidden", json!({}))
                            } else {
                                ("200 OK", json!({"received":step,"total":2}))
                            }
                        }
                        _ => {
                            let action = if fail { "cancel" } else { "complete" };
                            assert!(
                                headers
                                    .starts_with(&format!("post /api/roms/upload/{id}/{action} "))
                            );
                            ("201 Created", json!({}))
                        }
                    };
                    write!(socket,"HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}",reply.to_string().len()).unwrap();
                }
            });
            let stage = console::pipeline::Scratch::new(&std::env::temp_dir()).unwrap();
            let iso = stage.0.join("test.iso");
            std::fs::write(&iso, vec![42; MAX_CHUNK + 1]).unwrap();
            let ctl = Ctl {
                cancelled: &|| false,
                progress: &|_, _| {},
            };
            assert_eq!(store(&cfg, 19, "test.iso", &iso, &ctl).is_err(), fail);
            server.join().unwrap();
        }
    }
}
