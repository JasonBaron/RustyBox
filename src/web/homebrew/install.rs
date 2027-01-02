use super::*;
use package::Files;

#[derive(Serialize)]
pub struct Change {
    pub path: String,
    pub action: &'static str,
    pub bytes: u64,
    before: Option<String>,
    after: String,
}
impl Change {
    fn write(&self) -> bool {
        matches!(self.action, "Add" | "Replace")
    }
}
#[derive(Serialize)]
pub struct Plan {
    pub revision: String,
    pub destination: String,
    pub source: String,
    pub digest: String,
    pub changes: Vec<Change>,
    pub upload: u64,
    pub replacements: usize,
    pub directories: Vec<String>,
}
fn config(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.split('/').any(|s| {
        matches!(
            s,
            "save"
                | "saves"
                | "userdata"
                | "config"
                | "configs"
                | "profiles"
                | "roms"
                | "repos"
                | "settings"
        )
    }) || matches!(
        lower.rsplit('.').next(),
        Some(
            "xml"
                | "cfg"
                | "json"
                | "ini"
                | "db"
                | "sqlite"
                | "sqlite3"
                | "conf"
                | "config"
                | "sav"
                | "srm"
                | "dat"
        )
    ) || lower.ends_with("settings.lua")
        || lower.ends_with("config.lua")
}
fn existing_bytes(ftp: &mut Ftp, path: &str) -> Result<Option<Vec<u8>>, Error> {
    let Some(e) = ftp.stat(path)? else {
        return Ok(None);
    };
    if e.is_dir || e.size > LIMIT as u64 {
        return Err(Error::conflict(format!("Cannot replace {path}")));
    }
    let b = ftp.read(path, 0, e.size + 1)?;
    if b.len() as u64 != e.size {
        return Err(Error::conflict(format!("Incomplete read of {path}")));
    }
    Ok(Some(b))
}
fn existing(ftp: &mut Ftp, path: &str) -> Result<Option<String>, Error> {
    Ok(existing_bytes(ftp, path)?.map(|b| sha(&b)))
}

pub fn plan(
    ftp: &mut Ftp,
    c: &Console,
    item: &Item,
    files: &Files,
    source: String,
    digest: String,
    job: &Job,
) -> Result<Plan, Error> {
    if item.manager()
        && ftp
            .stat(&format!("{}/default.xex", catalog::INSTALLED_MANAGER))?
            .is_some()
    {
        return Err(Error::conflict(
            "AnyLink360 Manager is already present. Follow the AnyLink360 upgrade guide for your installed version.",
        ));
    }
    let dest = if item.series() {
        let mut found = vec![];
        for path in catalog::SERIES_PATHS {
            if ftp.stat(path)?.is_some() {
                found.push(path);
            }
        }
        let dest = catalog::series_path(&found)?;
        if item.bundled_series() && !found.is_empty() {
            let readme = format!("{dest}/LEIA-ME.txt");
            if ftp
                .stat(&readme)?
                .is_some_and(|e| !e.is_dir && e.size < 1024 * 1024)
            {
                let text = ftp.read(&readme, 0, 1024 * 1024)?;
                let version = std::str::from_utf8(&text)
                    .unwrap_or_default()
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default();
                if catalog::newer(version, &item.version) {
                    return Err(Error::conflict(format!(
                        "Installed Series360 {version} is newer. Keeping existing dashboard."
                    )));
                }
            }
        }
        dest
    } else {
        item.target(c)?
    };
    let mut changes = vec![];
    let mut upload = 0;
    let mut replacements = 0;
    let single = matches!(
        item.category.as_str(),
        "Filters" | "Sorts" | "Subtitles" | "Skins"
    );
    if item.unity() || matches!(item.category.as_str(), "Trainers" | "Skins" | "Utility") {
        let root = catalog::aurora(c)?;
        if !ftp
            .stat(&format!("{root}/Aurora.xex"))?
            .is_some_and(|e| !e.is_dir && e.size > 0)
        {
            return Err(Error::validation(
                "Verify the Aurora folder in Console → Edit",
            ));
        }
    }
    if !single && ftp.stat(&dest)?.is_some_and(|e| !e.is_dir) {
        return Err(Error::conflict("A file already occupies the target folder"));
    }
    if !single
        && (ftp.stat(&format!("{dest}/Aurora.xex"))?.is_some()
            || catalog::aurora(c).is_ok_and(|a| a.eq_ignore_ascii_case(&dest)))
    {
        return Err(Error::conflict(
            "Choose a separate folder. RustyBox will not overwrite Aurora.",
        ));
    }
    if item.category == "Utility" && !files.keys().any(|k| k.eq_ignore_ascii_case("Main.lua")) {
        return Err(Error::validation(
            "Aurora utilities require Main.lua in the package root",
        ));
    }
    let mut targets = std::collections::HashSet::new();
    for (index, (rel, data)) in files.iter().enumerate() {
        check(job)?;
        let path = if single {
            dest.clone()
        } else {
            format!("{dest}/{rel}")
        };
        paths::validate(&path)?;
        if !targets.insert(path.to_ascii_lowercase()) {
            return Err(Error::conflict("Duplicate target path"));
        }
        if index % 10 == 0 {
            job.activity(format!("Comparing file {} of {}", index + 1, files.len()));
        }
        let current = existing_bytes(ftp, &path)?;
        let lua = matches!(
            item.category.as_str(),
            "Utility" | "Sorts" | "Filters" | "Subtitles"
        ) && rel.to_ascii_lowercase().ends_with(".lua");
        if item.category == "Utility"
            && rel.eq_ignore_ascii_case("Main.lua")
            && let Some(ref b) = current
        {
            let installed = String::from_utf8_lossy(b);
            let candidate = String::from_utf8_lossy(data);
            let old = catalog::lua_field(&installed, "scriptVersion");
            let new = catalog::lua_field(&candidate, "scriptVersion");
            if catalog::newer(old, new) {
                return Err(Error::conflict(format!(
                    "Keeping installed version {old}. This package offers older version {new}."
                )));
            }
        }
        let before = current.as_ref().map(|b| sha(b));
        let after = sha(data);
        let action = match before.as_ref() {
            Some(hash) if *hash == after => "Keep",
            Some(_)
                if lua
                    && current
                        .as_ref()
                        .is_some_and(|b| catalog::lua_hash(b) == catalog::lua_hash(data)) =>
            {
                "Keep formatting"
            }
            Some(_) if item.omni() => {
                return Err(Error::conflict(
                    "A different Omni360 build is installed. Use its own updater to keep your installation.",
                ));
            }
            Some(_) if config(rel) => "Preserve",
            Some(_) => {
                replacements += 1;
                upload += data.len() as u64;
                "Replace"
            }
            None => {
                upload += data.len() as u64;
                "Add"
            }
        };
        changes.push(Change {
            path,
            action,
            bytes: data.len() as u64,
            before,
            after,
        });
    }
    let mut directories = vec![];
    if item.category == "Emulators" {
        for folder in ["Roms", "Saves", "Screenshots"] {
            let path = format!("{dest}/{folder}");
            if targets.contains(&path.to_ascii_lowercase())
                || ftp.stat(&path)?.is_some_and(|e| !e.is_dir)
            {
                return Err(Error::conflict(format!("{path} is already a file")));
            }
            directories.push(path);
        }
    }
    let revision = sha(&serde_json::to_vec(&(
        c.id,
        &c.host,
        c.port,
        &c.aurora_path,
        item,
        &changes,
        &directories,
        &digest,
        &source,
    ))?);
    Ok(Plan {
        revision,
        destination: dest,
        changes,
        source,
        digest,
        upload,
        replacements,
        directories,
    })
}

struct Step {
    dest: String,
    stage: String,
    backup: String,
    original: bool,
    promoted: bool,
    staged: bool,
}
fn undo(ftp: &mut Ftp, steps: &mut [Step]) -> bool {
    let mut clean = true;
    for s in steps.iter_mut().rev() {
        if s.promoted && ftp.delete_file(&s.dest).is_err() {
            clean = false;
            continue;
        }
        if s.original && ftp.rename(&s.backup, &s.dest).is_err() {
            clean = false
        }
        if s.staged && ftp.delete_file(&s.stage).is_err() {
            clean = false
        }
    }
    clean
}

pub fn apply(
    ftp: &mut Ftp,
    plan: &Plan,
    files: &Files,
    job: &Job,
    commit: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    let mut steps = vec![];
    if plan.upload > 0 {
        // Aurora's Game alias has no reliable drive mapping. Keep the existing
        // free-space policy instead of assuming Game lives on Hdd1.
        crate::console::capacity::require(ftp, &plan.destination, plan.upload)?;
    }
    let result = (|| {
        for dir in &plan.directories {
            check(job)?;
            ftp.mkdir_p(dir)?;
        }
        for (i, (row, bytes)) in plan.changes.iter().zip(files.values()).enumerate() {
            check(job)?;
            if !row.write() {
                continue;
            }
            let parent = ftp::parent(&row.path);
            let token = format!("rb{:x}-{i:x}", job.id);
            let stage = format!("{parent}/{token}.tmp");
            let backup = format!("{parent}/{token}.bak");
            paths::validate(&stage)?;
            paths::validate(&backup)?;
            ftp.mkdir_p(&parent)?;
            if [&stage, &backup].iter().any(|name| {
                plan.changes
                    .iter()
                    .any(|v| v.path.eq_ignore_ascii_case(name))
            }) || ftp.stat(&stage)?.is_some()
                || ftp.stat(&backup)?.is_some()
            {
                return Err(Error::conflict("Staging or backup path already in use"));
            }
            job.step(format!("{} · {}", row.action, row.path));
            steps.push(Step {
                dest: row.path.clone(),
                stage,
                backup,
                original: false,
                promoted: false,
                staged: false,
            });
            let s = steps.last_mut().unwrap();
            ftp.store_start(&s.stage)?;
            s.staged = true;
            if let Err(e) = ftp.store_write(bytes) {
                ftp.store_abort();
                return Err(e);
            }
            ftp.store_finish()?;
            if existing(ftp, &s.stage)?.as_deref() != Some(&row.after) {
                return Err(Error::backend("Staged checksum mismatch"));
            }
            check(job)?;
            if existing(ftp, &s.dest)? != row.before {
                return Err(Error::conflict("Target changed during upload"));
            }
            if row.before.is_some() {
                ftp.rename(&s.dest, &s.backup)?;
                s.original = true;
                job.log(format!("Backup · {}", s.backup));
            }
            ftp.rename(&s.stage, &s.dest)?;
            s.staged = false;
            s.promoted = true;
            job.progress((i + 1) as f32 * 99. / files.len() as f32);
        }
        check(job)?;
        commit()
    })();
    if let Err(e) = result {
        if !steps.is_empty() {
            if !undo(ftp, &mut steps) {
                job.log("Rollback incomplete. Check backup paths in this log before retrying.");
                return Err(Error::backend(format!(
                    "{e}. Rollback incomplete. Review the backups."
                )));
            }
            job.log("Rolled back this job's file changes.");
        }
        return Err(e);
    }
    Ok(())
}
