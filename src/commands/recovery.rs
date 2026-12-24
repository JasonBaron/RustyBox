//! Operator-initiated diagnostic. No arbitrary destination, game, index or dashboard changes.
use crate::{
    console::{self, Console, ftp::Ftp, paths},
    convert::Ctl,
    error::Error,
    transfer::Loc,
};
use serde_json::json;
use std::{
    fs,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(clap::Args, Debug)]
pub struct RecoveryArgs {
    #[arg(long, env = "RUSTYBOX_CONFIG_DIR", default_value = "/config")]
    config_dir: PathBuf,
    #[arg(long)]
    console_id: u32,
    /// Create and remove a unique temporary folder. Without this flag only check capacity.
    #[arg(long)]
    write_test: bool,
}

pub fn run(args: RecoveryArgs) -> Result<(), Error> {
    let c = console::Store::load(&args.config_dir).get(args.console_id)?;
    check(&c, args.write_test)
}

const SIZE: usize = 3 * 1024 * 1024;
const PREFIX: usize = 1024 * 1024;
fn check(c: &Console, write: bool) -> Result<(), Error> {
    let mut ftp = c.connect()?;
    let capacity = console::capacity::check(&mut ftp, "/Hdd1", (2 * SIZE) as u64)?;
    eprintln!(
        "{}",
        json!({"event":"recovery_preflight","console":c.id,"write":write,"available_bytes":capacity.available_bytes,"required_bytes":capacity.required_bytes,"method":capacity.method,"allowed":capacity.problem.is_none()})
    );
    if let Some(problem) = capacity.problem {
        return Err(Error::validation(problem));
    }
    if !write {
        return Ok(());
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = format!("/Hdd1/RB-Test-{nonce:x}-{:x}", std::process::id());
    paths::validate(&root)?;
    let scratch = console::pipeline::Scratch::new(&std::env::temp_dir())?;
    let payload: Vec<u8> = (0..SIZE).map(|i| ((i * 37) ^ (i >> 16)) as u8).collect();
    fs::write(scratch.0.join("sample.bin"), &payload)?;
    let src = Loc::Local(scratch.0.clone());
    let dest = format!("{root}/sample.bin");
    let part = paths::temporary(&dest);
    ftp.mkdir_new(&root)?;
    eprintln!(
        "{}",
        json!({"event":"recovery_created","console":c.id,"folder":root})
    );
    let result = (|| {
        ftp.options.checksum_readback = true;
        let ctl = Ctl {
            cancelled: &|| false,
            progress: &|_, _| {},
        };
        // Disconnect before reading the STOR completion. Opening a fresh session
        // must not depend on the old server's pending replies.
        ftp.store_start(&part)?;
        ftp.store_write(&payload[..PREFIX])?;
        ftp.reconnect()?;
        for _ in 0..20 {
            if ftp.stat(&part)?.is_some_and(|f| f.size == PREFIX as u64) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if !ftp.stat(&part)?.is_some_and(|f| f.size == PREFIX as u64) {
            return Err(Error::backend(
                "Interrupted prefix was not retained at the expected size",
            ));
        }
        let send = |ftp: &mut Ftp| console::send_tree(ftp, &src, "sample.bin", &dest, false, &ctl);
        let recovered = send(&mut ftp)?;
        if recovered.checksum_verified != 1
            || recovered.bytes + recovered.recovered_bytes != SIZE as u64
            || ![0, PREFIX as u64].contains(&recovered.recovered_bytes)
        {
            return Err(Error::backend(
                "Unexpected recovery verification or byte count",
            ));
        }
        let repeat = send(&mut ftp)?;
        if repeat.skipped != 1 || repeat.bytes != 0 || repeat.checksum_verified != 1 {
            return Err(Error::backend(
                "Unchanged second pass was not a verified skip",
            ));
        }
        ftp.delete_file(&dest)?;
        ftp.store_start(&part)?;
        ftp.store_write(&payload[1..=PREFIX])?;
        ftp.store_finish()?;
        let restarted = send(&mut ftp)?;
        if restarted.bytes != SIZE as u64
            || restarted.recovered_bytes != 0
            || restarted.checksum_verified != 1
        {
            return Err(Error::backend(
                "Mismatched partial file was not safely restarted",
            ));
        }
        Ok(
            json!({"event":"recovery_verified","console":c.id,"interrupted_bytes":PREFIX,"recovered":recovered,"repeat":repeat,"mismatch":restarted}),
        )
    })();
    // Remove only the two exact files owned by this run. Unexpected children
    // cause RMD to fail and are never recursively removed.
    let cleanup = (|| -> Result<(), Error> {
        let mut clean = c.connect()?;
        for path in [&part, &dest] {
            if clean.stat(path)?.is_some() {
                clean.delete_file(path)?;
            }
        }
        clean.remove_dir(&root)?;
        if clean.stat(&root)?.is_some() {
            return Err(Error::backend("Test directory remains"));
        }
        Ok(())
    })();
    eprintln!(
        "{}",
        json!({"event":"recovery_cleanup","console":c.id,"folder":root,"removed":cleanup.is_ok()})
    );
    cleanup.map_err(|e| Error::backend(format!("Check remaining test files under {root}: {e}")))?;
    println!("{}", result?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::fake;
    #[test]
    fn recovery_only_touches_disposable_files() {
        for (i, q) in [
            fake::Quirks {
                append: true,
                reject_rest: true,
                ..Default::default()
            },
            fake::Quirks::default(),
            fake::Quirks {
                corrupt_upload: true,
                ..Default::default()
            },
        ]
        .into_iter()
        .enumerate()
        {
            let tmp = console::pipeline::Scratch::new(&std::env::temp_dir()).unwrap();
            let drive = tmp.0.join("Hdd1");
            fs::create_dir(&drive).unwrap();
            fs::write(drive.join("other"), b"keep").unwrap();
            let server = fake::start_with(&tmp.0, "xbox", "xbox", q).unwrap();
            let c = Console {
                host: "127.0.0.1".into(),
                port: server.addr.port(),
                ..Default::default()
            };
            check(&c, false).unwrap();
            assert_eq!(check(&c, true).is_ok(), i != 2);
            assert_eq!(fs::read(drive.join("other")).unwrap(), b"keep");
            assert_eq!(fs::read_dir(&drive).unwrap().count(), 1);
        }
    }
}
