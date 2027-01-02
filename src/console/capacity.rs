//! Fresh, conservative capacity checks. Existing files are not credited as reclaimable space.
use super::ftp::{Ftp, ftp_path};
use crate::error::Error;
use serde::Serialize;
#[derive(Debug, Clone, Serialize)]
pub struct Capacity {
    pub drive: String,
    pub available_bytes: Option<u64>,
    pub upload_bytes: u64,
    pub reserve_bytes: u64,
    pub required_bytes: u64,
    pub measured: u64,
    pub method: String,
    pub warning: Option<String>,
    pub problem: Option<String>,
}
pub fn check(ftp: &mut Ftp, path: &str, bytes: u64) -> Result<Capacity, Error> {
    let normalized = ftp_path(path);
    let drive = normalized
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or("Hdd1")
        .to_string();
    let (mut available, _) = ftp.free_space(&drive)?;
    let mut method = "ftp".to_string();
    if available.is_none() && ftp.options.manual_free_drive.eq_ignore_ascii_case(&drive) {
        available = ftp.options.manual_free_bytes;
        if available.is_some() {
            method = "manual".into();
        }
    }
    let required = bytes
        .checked_add(ftp.options.minimum_free_bytes)
        .ok_or_else(|| Error::validation("Transfer size overflow"))?;
    let problem = match available {
        Some(free) if required > free => Some(format!(
            "Insufficient space on {drive}: {bytes} upload bytes + {} reserve bytes require {required}, but only {free} bytes are available",
            ftp.options.minimum_free_bytes
        )),
        None if !ftp.options.allow_unknown_space => Some(format!(
            "Free space on {drive} is unknown. Configure a manual capacity or explicitly allow unknown-space transfers in FTP reliability settings"
        )),
        _ => None,
    };
    let warning = if available.is_none() && ftp.options.allow_unknown_space {
        Some(
            "Free space is unknown; transfer was explicitly allowed without a capacity guarantee"
                .into(),
        )
    } else if method == "manual" {
        Some("Using manually supplied free space; concurrent writes cannot be detected".into())
    } else {
        None
    };
    Ok(Capacity {
        drive,
        available_bytes: available,
        upload_bytes: bytes,
        reserve_bytes: ftp.options.minimum_free_bytes,
        required_bytes: required,
        measured: crate::jobs::now(),
        method,
        warning,
        problem,
    })
}
pub fn require(ftp: &mut Ftp, path: &str, bytes: u64) -> Result<(), Error> {
    let c = check(ftp, path, bytes)?;
    eprintln!(
        "{}",
        serde_json::json!({"event":"ftp_capacity","job":ftp.job_id,"available_bytes":c.available_bytes,"required_bytes":c.required_bytes,"reserve_bytes":c.reserve_bytes,"method":c.method,"allowed":c.problem.is_none()})
    );
    if let Some(problem) = c.problem {
        return Err(Error::coded(422, "CONSOLE_CAPACITY", problem));
    }
    Ok(())
}

/// Same-size existing files need no upload when replacement is disabled: they must
/// pass a content check before being skipped, or the deployment stops as a conflict.
pub fn estimate(
    ftp: &mut Ftp,
    dest: &str,
    tree: &[crate::transfer::loc::TreeEntry],
    overwrite: bool,
) -> Result<u64, Error> {
    let mut bytes = 0u64;
    let mut staging = 0;
    let mut listings = std::collections::HashMap::new();
    for file in tree.iter().filter(|e| !e.is_dir) {
        let path = if file.rel.is_empty() {
            ftp_path(dest)
        } else {
            format!("{}/{}", ftp_path(dest), file.rel)
        };
        let parent = super::ftp::parent(&path);
        if !listings.contains_key(&parent) {
            let list = match ftp.list(&parent) {
                Ok(l) => l,
                Err(Error::NotFound(_)) => vec![],
                Err(e) => return Err(e),
            };
            listings.insert(parent.clone(), list);
        }
        let matching = listings[&parent].iter().any(|e| {
            !e.is_dir
                && e.name.eq_ignore_ascii_case(super::ftp::file_name(&path))
                && e.size == file.size
        });
        // Each replacement is verified and promoted before staging the next.
        // Reserve one full-size staging slot plus all missing or resized files.
        if matching && overwrite && ftp.repair {
            staging = staging.max(file.size);
        } else if overwrite || !matching {
            bytes = bytes
                .checked_add(file.size)
                .ok_or_else(|| Error::validation("Transfer size overflow"))?;
        }
    }
    bytes
        .checked_add(staging)
        .ok_or_else(|| Error::validation("Repair size overflow"))
}

#[cfg(test)]
mod tests {
    use super::super::{fake, ftp::Login};
    use super::*;
    #[test]
    fn space_checks_reserve_unknown_and_manual_capacity() {
        let root = std::env::temp_dir().join(format!("rustybox_space_{}", std::process::id()));
        std::fs::create_dir_all(root.join("Hdd1")).unwrap();
        let server = fake::start_with(
            &root,
            "xbox",
            "xbox",
            fake::Quirks {
                available_bytes: Some(100),
                ..Default::default()
            },
        )
        .unwrap();
        let login = Login {
            host: "127.0.0.1".into(),
            port: server.addr.port(),
            user: "xbox".into(),
            password: "xbox".into(),
        };
        let mut ftp = Ftp::connect(&login).unwrap();
        ftp.options.minimum_free_bytes = 10;
        assert!(
            check(&mut ftp, "/Hdd1/Games", 90)
                .unwrap()
                .problem
                .is_none()
        );
        assert!(
            check(&mut ftp, "/Hdd1/Games", 91)
                .unwrap()
                .problem
                .is_some()
        );
        let server = fake::start_with(
            &root,
            "xbox",
            "xbox",
            fake::Quirks {
                no_space_reporting: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut ftp = Ftp::connect(&Login {
            port: server.addr.port(),
            ..login
        })
        .unwrap();
        ftp.options.minimum_free_bytes = 10;
        let blocked = check(&mut ftp, "/Hdd1/Games", 1).unwrap();
        assert!(blocked.problem.is_some() && blocked.warning.is_none());
        ftp.options.allow_unknown_space = true;
        let allowed = check(&mut ftp, "/Hdd1/Games", 1).unwrap();
        assert!(allowed.problem.is_none() && allowed.warning.is_some());
        ftp.options.allow_unknown_space = false;
        ftp.options.manual_free_bytes = Some(100);
        assert_eq!(check(&mut ftp, "/Hdd1/Games", 90).unwrap().method, "manual");
        assert!(
            check(&mut ftp, "/Hdd1/Games", 91)
                .unwrap()
                .problem
                .is_some()
        );
    }
}
