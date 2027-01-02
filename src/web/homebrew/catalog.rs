use super::*;
use std::io::{Cursor, Read};

const MENUS: [(&str, &str); 7] = [
    ("Apps", "b/b9"),
    ("Homebrew", "6/66"),
    ("Emulators", "f/fb"),
    ("Dashboards", "e/e3"),
    ("Scripts", "9/9d"),
    ("LIVE", "6/60"),
    ("Other", "e/e5"),
];
const CM: &str = "https://consolemods.org/wiki/images/";
const UNITY: &str = "https://codeload.github.com/XboxUnity/AuroraScripts/zip/refs/heads/master";
const MIRROR: &str =
    "https://raw.githubusercontent.com/JustGillin/omni360/master/tools/data/homebrew/";

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Catalog {
    pub items: Vec<Item>,
    pub notices: Vec<String>,
    pub refreshed: u64,
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Item {
    pub id: String,
    pub source: String,
    pub category: String,
    pub title: String,
    pub version: String,
    pub description: String,
    pub folder: String,
    pub url: String,
    pub blocked: String,
    pub prefix: String,
    pub digest: String,
    #[serde(default)]
    pub main_hash: String,
}
impl Item {
    pub fn filename(&self) -> &str {
        self.url.rsplit('/').next().unwrap_or("")
    }
    pub fn target(&self, c: &Console) -> Result<String, Error> {
        if !self.blocked.is_empty() {
            return Err(Error::validation(&self.blocked));
        }
        relative(&self.folder)?;
        let root = match self.category.as_str() {
            "Apps" | "Dashboards" => "/Hdd1/Apps".into(),
            "Homebrew" => "/Hdd1/Homebrew".into(),
            "Emulators" => "/Hdd1/Emulators".into(),
            "Ports" => "/Hdd1/Ports".into(),
            "Skins" => {
                if self.folder.eq_ignore_ascii_case("Default.xzp")
                    || !self.folder.to_ascii_lowercase().ends_with(".xzp")
                {
                    return Err(Error::validation(
                        "Import a custom .xzp skin. Default.xzp is protected.",
                    ));
                }
                format!("{}/Skins", aurora(c)?)
            }
            "Trainers" => {
                if !title_id(&self.folder) {
                    return Err(Error::validation(
                        "Use the eight-digit title ID as the trainer archive name",
                    ));
                }
                format!("{}/User/Trainers", aurora(c)?)
            }
            "Plugins" => "/Hdd1/Plugins".into(),
            "Mods" => "/Hdd1/Mods".into(),
            "Utility" => format!("{}/User/Scripts/Utility", aurora(c)?),
            "Filters" | "Sorts" | "Subtitles" => {
                format!("{}/User/Scripts/Content/{}", aurora(c)?, self.category)
            }
            _ => return Err(Error::validation("Manual destination required")),
        };
        let path = format!("{root}/{}", self.folder);
        paths::validate(&path)?;
        Ok(path)
    }
    pub fn unity(&self) -> bool {
        !self.prefix.is_empty()
    }
}
pub fn aurora(c: &Console) -> Result<String, Error> {
    let root = ftp_path(&c.aurora_path);
    paths::validate(&root)?;
    if root.eq_ignore_ascii_case("/Game")
        || ["hdd1", "usb0", "usb1"].contains(
            &root
                .split('/')
                .nth(1)
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
        ) && root.matches('/').count() > 1
    {
        Ok(root)
    } else {
        Err(Error::validation("Set the Aurora folder in Console → Edit"))
    }
}

fn download(url: &str, limit: usize) -> Result<Vec<u8>, Error> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(std::time::Duration::from_secs(50))
        .build();
    let r = agent
        .get(url)
        .set(
            "User-Agent",
            concat!("RustyBox/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => Error::backend(format!("HTTP {code}")),
            _ => Error::backend("Repository connection failed"),
        })?;
    // Only the pinned GitHub releases may redirect to the asset host.
    if matches!(url, MANAGER_URL | OMNI_URL) && r.status() == 302 {
        let location = r
            .header("Location")
            .filter(|v| v.starts_with("https://release-assets.githubusercontent.com/"))
            .ok_or_else(|| Error::backend("Unexpected GitHub release redirect"))?;
        return download(location, limit);
    }
    if r.status() != 200
        || r.header("Content-Type")
            .is_some_and(|s| s.contains("text/html"))
    {
        return Err(Error::backend("Unexpected repository response"));
    }
    let mut buf = Vec::new();
    r.into_reader()
        .take(limit as u64 + 1)
        .read_to_end(&mut buf)?;
    if buf.is_empty() || buf.len() > limit {
        return Err(Error::validation("Empty or oversized download"));
    }
    Ok(buf)
}
fn allowed(url: &str) -> bool {
    url.strip_prefix(CM).is_some_and(|p| {
        p.split('/').count() == 3
            && p.split('/').all(|s| {
                !s.is_empty()
                    && !matches!(s, "." | "..")
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.()%".contains(&b))
            })
            && !p.contains('%')
    })
}
pub(super) fn parse(menu: &str, source: &str, bytes: &[u8]) -> Result<Vec<Item>, Error> {
    let text = String::from_utf8_lossy(bytes);
    let mut sections: Vec<(&str, BTreeMap<String, &str>)> = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(k) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((k, BTreeMap::new()));
        } else if let Some((_, m)) = sections.last_mut()
            && let Some((key, value)) = line.split_once('=')
        {
            m.insert(key.trim().to_ascii_lowercase(), value.trim());
        }
    }
    let mut result = vec![];
    let mut seen = std::collections::HashSet::new();
    for (k, m) in sections {
        let get = |key: &str| m.get(key).copied().unwrap_or("");
        if get("itemtitle").is_empty() {
            continue;
        }
        let id = sha(format!("{menu}:{}", k.to_ascii_lowercase()).as_bytes());
        if !seen.insert(id.clone()) {
            continue;
        }
        let folder = get("path")
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_owned();
        let url = get("dataurl");
        let blocked = if !matches!(menu, "Apps" | "Homebrew" | "Emulators" | "Dashboards") {
            "Special destination. Install manually."
        } else if m.keys().any(|k| k.starts_with("dataurlpart")) {
            "Multi-part package. Install manually."
        } else if relative(&folder).is_err() || folder.contains('/') {
            "Review the destination manually."
        } else if !allowed(url) || !url.to_ascii_lowercase().ends_with(".7z") {
            "Unsupported package or external download."
        } else {
            ""
        };
        result.push(Item {
            id,
            source: source.into(),
            category: menu.into(),
            title: get("itemtitle").into(),
            version: get("itemversion").into(),
            description: get("itemdescription").into(),
            folder,
            url: if allowed(url) {
                url.into()
            } else {
                String::new()
            },
            blocked: blocked.into(),
            prefix: String::new(),
            digest: String::new(),
            main_hash: String::new(),
        });
    }
    if result.is_empty() {
        return Err(Error::validation("No package entries"));
    }
    Ok(result)
}
// A checkout can change line endings or add a BOM without changing Lua.
pub(super) fn lua_hash(bytes: &[u8]) -> String {
    let b = bytes
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(bytes)
        .trim_ascii();
    let mut normalized = Vec::with_capacity(b.len());
    for (i, byte) in b.iter().enumerate() {
        if *byte == b'\r' && b.get(i + 1) == Some(&b'\n') {
            continue;
        }
        normalized.push(*byte);
    }
    sha(&normalized)
}
pub(crate) fn newer(installed: &str, offered: &str) -> bool {
    fn parts(raw: &str) -> Option<Vec<u32>> {
        let mut nums = raw
            .trim()
            .trim_start_matches(['v', 'V'])
            .split('.')
            .map(|s| s.parse::<u32>().ok())
            .collect::<Option<Vec<_>>>()?;
        while nums.last() == Some(&0) {
            nums.pop();
        }
        Some(nums)
    }
    matches!((parts(installed),parts(offered)), (Some(a),Some(b)) if a>b)
}
pub(super) fn lua_field<'a>(text: &'a str, field: &str) -> &'a str {
    text.trim_start_matches('\u{feff}')
        .lines()
        .take(30)
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim() == field)
        .map(|(_, v)| {
            v.trim()
                .trim_end_matches(';')
                .trim_matches(['"', '\'', ' '])
        })
        .unwrap_or("")
}
pub(super) fn scripts(bytes: &[u8]) -> Result<Vec<Item>, Error> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| Error::backend("Invalid XboxUnity ZIP"))?;
    let digest = sha(bytes);
    let mut items = vec![];
    if zip.len() > 4096 {
        return Err(Error::validation("Too many script files"));
    }
    for i in 0..zip.len() {
        let mut f = zip
            .by_index(i)
            .map_err(|_| Error::validation("Invalid script entry"))?;
        let full = f
            .name()
            .map_err(|_| Error::validation("Invalid ZIP entry name"))?
            .into_owned();
        let Some((_, path)) = full.split_once('/') else {
            continue;
        };
        let parts: Vec<_> = path.split('/').collect();
        let (category, folder, prefix) = match parts.as_slice() {
            ["UtilityScripts", folder, "Main.lua"] => {
                ("Utility", *folder, full.trim_end_matches("Main.lua"))
            }
            [kind @ ("Filters" | "Subtitles" | "Sorts"), file] if file.ends_with(".lua") => {
                (*kind, *file, full.as_str())
            }
            _ => continue,
        };
        relative(folder)?;
        let mut text = Vec::new();
        (&mut f).take(1024 * 1024 + 1).read_to_end(&mut text)?;
        if text.len() > 1024 * 1024 {
            return Err(Error::validation("Script entry too large"));
        }
        let main_hash = lua_hash(&text);
        let text = String::from_utf8_lossy(&text);
        let title = lua_field(&text, "scriptTitle");
        items.push(Item {
            id: sha(path.as_bytes()),
            source: "XboxUnity".into(),
            category: category.into(),
            folder: folder.into(),
            prefix: prefix.into(),
            title: if title.is_empty() {
                folder.trim_end_matches(".lua")
            } else {
                title
            }
            .into(),
            version: lua_field(&text, "scriptVersion").into(),
            description: lua_field(&text, "scriptDescription").into(),
            url: UNITY.into(),
            digest: digest.clone(),
            main_hash,
            blocked: String::new(),
        });
    }
    if items.is_empty() {
        return Err(Error::backend("XboxUnity returned no scripts"));
    }
    Ok(items)
}

pub(super) fn refresh(root: &Path, job: &Job) -> Result<(), Error> {
    let old: Catalog = load(&root.join("catalog.json"))?;
    let mut cat = Catalog {
        refreshed: now(),
        ..Default::default()
    };
    for (menu, dir) in MENUS {
        check(job)?;
        job.step(format!("Reading ConsoleMods · {menu}"));
        let file = format!("ConsoleModsRepo_{menu}.ini");
        let local = root.join("import").join(&file);
        let mut rows = if local.is_file() {
            local_bytes(&local, 1024 * 1024).and_then(|b| parse(menu, "Local INI", &b))
        } else {
            download(&format!("{CM}{dir}/{file}"), 1024 * 1024)
                .and_then(|b| parse(menu, "ConsoleMods", &b))
        };
        if let Err(e) = &rows {
            let reason = e.to_string();
            if !local.exists()
                && matches!(menu, "Apps" | "Homebrew" | "Emulators")
                && !old
                    .items
                    .iter()
                    .any(|x| x.category == menu && x.source == "ConsoleMods")
            {
                rows = download(&format!("{MIRROR}{file}"), 1024 * 1024)
                    .and_then(|b| parse(menu, "Omni360 mirror", &b));
            }
            let outcome = if rows.is_ok() {
                "using Omni360 mirror"
            } else if old
                .items
                .iter()
                .any(|x| x.category == menu && x.source != "Local package")
            {
                "using last saved menu"
            } else {
                "menu unavailable"
            };
            cat.notices.push(format!("{menu} · {reason} · {outcome}"));
        }
        cat.items.extend(rows.unwrap_or_else(|_| {
            old.items
                .iter()
                .filter(|x| x.category == menu && x.source != "Local package")
                .cloned()
                .collect()
        }));
    }
    check(job)?;
    job.step("Reading XboxUnity Aurora scripts");
    match download(UNITY, 8 * 1024 * 1024).and_then(|b| {
        let entries = scripts(&b)?;
        fsops::write_private(&root.join(format!("{}.zip", sha(&b))), &b)?;
        Ok(entries)
    }) {
        Ok(entries) => cat.items.extend(entries),
        Err(e) => {
            cat.notices
                .push(format!("XboxUnity · {e} · kept previous entries"));
            cat.items.extend(old.items.into_iter().filter(Item::unity))
        }
    }
    imports(root, &mut cat)?;
    for warning in &cat.notices {
        job.log(warning)
    }
    if cat.items.is_empty() {
        return Err(Error::backend(
            "No catalogs available. Check repository access or add local INI files.",
        ));
    }
    cat.items.sort_by_cached_key(|i| i.title.to_lowercase());
    check(job)?;
    save(&root.join("catalog.json"), &cat)?;
    job.step(format!(
        "{} packages · {} source notices",
        cat.items.len(),
        cat.notices.len()
    ));
    Ok(())
}
const SKINS: &[&str] = &[
    "Def-NXESp-Av-Xblogov5.xzp",
    "Default with NXE Styled Splash Avatar.xzp",
    "Original by Mynam3isnathan.xzp",
];
const SKIN_SOURCE: &str = "theodor-ubp · Aurora skins";

const OMNI_URL: &str =
    "https://github.com/JustGillin/omni360/releases/download/v0.50.0-beta/Omni360.xex";
const OMNI_HASH: &str = "3833c30608fd49d14f254b395d3815bde601bcfc9b47bb7c66da18f4ca84be5f";
const OMNI_SIZE: usize = 24_993_792;
const MANAGER_URL: &str =
    "https://github.com/Tupapa2712/AnyLink360/releases/download/v6.1.0/AnyLink360_Manager.xex";
const MANAGER_HASH: &str = "e2e3f8472eb631083d864a5c1b35edc97cedbf3d14b2b3259d54e2f901c82ffd";
const MANAGER_SIZE: usize = 4_988_928;
pub(super) const INSTALLED_MANAGER: &str = "/Hdd1/Apps/AnyLink 360 Manager";
pub(super) const STAGED_MANAGER: &str = "/Hdd1/Apps/AnyLink360_Manager";
const SERIES_URL: &str = "https://x360.pistatrack.com/v/series360/Series360.zip";
const SERIES_HASH: &str = "5f64352491c23204fc30d5ddd6c7026785b2a5ac66dda0156c07a8640bb76b29";

pub(super) const SERIES_PATHS: [&str; 3] = [
    "/Hdd1/Apps/Series360",
    "/Hdd1/Tools/Series360",
    "/Hdd1/Dashboards/Series360",
];
pub(super) fn series_path(found: &[&str]) -> Result<String, Error> {
    match found {
        [] => Ok(SERIES_PATHS[0].into()),
        [path] => Ok((*path).into()),
        _ => Err(Error::conflict(
            "Multiple Series360 folders detected. Check Apps, Tools and Dashboards before updating.",
        )),
    }
}
impl Item {
    pub(super) fn manager(&self) -> bool {
        self.category == "Apps"
            && self
                .filename()
                .eq_ignore_ascii_case("AnyLink360_Manager.xex")
            && (self.source == "Local package" || self.url == MANAGER_URL)
    }
    pub(super) fn omni(&self) -> bool {
        self.category == "Dashboards" && self.folder == "Omni360" && self.url == OMNI_URL
    }
    pub(super) fn series(&self) -> bool {
        self.category == "Dashboards" && self.folder.eq_ignore_ascii_case("Series360")
    }
    pub(super) fn bundled_series(&self) -> bool {
        self.series() && self.url == SERIES_URL && self.source == "Series360"
    }
}
pub(super) fn extras(cat: &mut Catalog) {
    cat.items.push(Item {
        id: sha(b"dashboard/Omni360"),
        source: "JustGillin · GitHub".into(),
        category: "Dashboards".into(),
        title: "Omni360".into(),
        folder: "Omni360".into(),
        url: OMNI_URL.into(),
        description: "Install the dashboard alongside Aurora. Launch Hdd1:/Apps/Omni360/Omni360.xex in File Manager. Existing builds and boot settings are preserved.".into(),
        prefix: String::new(),
        blocked: String::new(),
        version: "0.50.0-beta".into(),
        digest: OMNI_HASH.into(),
        main_hash: String::new(),
    });
    cat.items.push(Item {
        id:sha(b"apps/AnyLink360_Manager"),
        source:"Tupapa2712 · GitHub".into(),
        category:"Apps".into(),
        title:"AnyLink360 Manager".into(),
        folder:"AnyLink360_Manager".into(),
        url:MANAGER_URL.into(),
        description:"Manager only. Open it in Aurora for controller, audio and supported USB network adapters. Follow the project upgrade guide for older installations. RustyBox leaves boot settings unchanged.".into(),
        prefix:String::new(),
        blocked:String::new(),
        version:"6.1.0".into(),
        digest:MANAGER_HASH.into(),
        main_hash:String::new(),
    });
    cat.items.push(Item {
        id:sha(b"dashboard/Series360"),source:"Series360".into(),category:"Dashboards".into(),
        title:"Series360".into(),folder:"Series360".into(),url:SERIES_URL.into(),
        description:"Alternative dashboard available through GodStix. Launch default.xex manually to try it alongside Aurora. Boot settings stay unchanged.".into(),
        prefix:String::new(),blocked:String::new(),version:"0.12.145".into(),digest:SERIES_HASH.into(),main_hash:String::new(),
    });
    for &name in SKINS {
        cat.items.push(Item {
            id: sha(format!("skin/{name}").as_bytes()),
            source: SKIN_SOURCE.into(),
            category: "Skins".into(),
            title: name.trim_end_matches(".xzp").into(),
            folder: name.into(),
            url: name.into(),
            description: "Custom Aurora skin. Select it from Aurora after copying.".into(),
            prefix: String::new(),
            blocked: String::new(),
            version: String::new(),
            digest: String::new(),
            main_hash: String::new(),
        });
    }
}

pub(super) fn package(root: &Path, item: &Item, fetch: bool) -> Result<(Vec<u8>, String), Error> {
    let pinned = if item.omni() {
        Some((OMNI_URL, OMNI_HASH, OMNI_SIZE, "Omni360"))
    } else if item.manager() && item.url == MANAGER_URL {
        Some((
            MANAGER_URL,
            MANAGER_HASH,
            MANAGER_SIZE,
            "AnyLink360 Manager",
        ))
    } else {
        None
    };
    if let Some((url, hash, size, title)) = pinned {
        let file = root.join(format!("{hash}.xex"));
        if fetch && !file.exists() {
            let bytes = download(url, size)?;
            if bytes.len() != size || sha(&bytes) != hash {
                return Err(Error::conflict(format!(
                    "{title} release checksum mismatch"
                )));
            }
            fsops::write_private(&file, &bytes)?;
        }
        let bytes = local_bytes(&file, size)?;
        if bytes.len() != size || sha(&bytes) != hash {
            return Err(Error::conflict(format!("Cached {title} changed")));
        }
        return Ok((bytes, item.source.clone()));
    }
    if item.bundled_series() {
        let file = root.join(format!("{SERIES_HASH}.zip"));
        if fetch && !file.exists() {
            let bytes = download(SERIES_URL, LIMIT)?;
            if sha(&bytes) != SERIES_HASH {
                return Err(Error::conflict(
                    "The published Series360 ZIP changed. Check the release before importing a newer version as a Dashboard.",
                ));
            }
            fsops::write_private(&file, &bytes)?;
        }
        let bytes = local_bytes(&file, LIMIT)?;
        if sha(&bytes) != SERIES_HASH {
            return Err(Error::conflict("Series360 package checksum changed"));
        }
        return Ok((bytes, "Series360".into()));
    }
    if item.source == SKIN_SOURCE
        && item.category == "Skins"
        && SKINS.contains(&item.folder.as_str())
    {
        let file = root.join(format!("{}.xzp", sha(item.folder.as_bytes())));
        if fetch {
            let url = format!(
                "https://raw.githubusercontent.com/theodor-ubp/xbox360-skins-aurora/main/{}",
                item.folder.replace(' ', "%20")
            );
            let bytes = download(&url, LIMIT)?;
            if !bytes.starts_with(b"XUIZ") || bytes.len() < 8 {
                return Err(Error::validation("Unexpected skin data"));
            }
            fsops::write_private(&file, &bytes)?;
        }
        return Ok((local_bytes(&file, LIMIT)?, SKIN_SOURCE.into()));
    }
    if item.unity() {
        let bytes = local_bytes(&root.join(format!("{}.zip", item.digest)), 8 * 1024 * 1024)?;
        if sha(&bytes) != item.digest {
            return Err(Error::conflict("Script cache changed. Refresh catalogs."));
        }
        return Ok((bytes, "XboxUnity".into()));
    }
    if item.source == "Local package" {
        let dir = root.join("import").join(&item.category);
        if dir.is_symlink() {
            return Err(Error::validation("Linked imports are unsupported"));
        }
        return Ok((
            local_bytes(&dir.join(item.filename()), LIMIT)?,
            item.source.clone(),
        ));
    }
    if !allowed(&item.url) || !item.blocked.is_empty() {
        return Err(Error::validation("Unsupported package"));
    }
    let local = root.join("import").join(item.filename());
    if local.exists() {
        return Ok((local_bytes(&local, LIMIT)?, "Local file".into()));
    }
    let key = sha(&serde_json::to_vec(&(
        item.id.as_str(),
        &item.url,
        &item.version,
    ))?);
    let path = root.join(format!("{key}.7z"));
    if !path.exists() && fetch {
        let bytes=download(&item.url,LIMIT).map_err(|e| Error::backend(format!("ConsoleMods · {e}. Use Import file to add {} as a ConsoleMods package, then review again.",item.filename())))?;
        if !bytes.starts_with(b"7z\xbc\xaf\x27\x1c") {
            return Err(Error::backend("Invalid 7z download"));
        }
        fsops::write_private(&path, &bytes)?;
    }
    Ok((local_bytes(&path, LIMIT)?, "ConsoleMods cache".into()))
}

pub(super) fn accepts_zip(category: &str) -> bool {
    matches!(
        category,
        "Emulators" | "Apps" | "Dashboards" | "Homebrew" | "Ports"
    )
}

pub(super) fn imports(root: &Path, cat: &mut Catalog) -> Result<(), Error> {
    cat.items.retain(|item| item.source != "Local package");
    for category in [
        "Apps",
        "Dashboards",
        "Skins",
        "Emulators",
        "Ports",
        "Homebrew",
        "Mods",
        "Plugins",
        "Utility",
        "Trainers",
    ] {
        let dir = root.join("import").join(category);
        if !dir.is_dir() || dir.is_symlink() {
            continue;
        }
        for file in fs::read_dir(dir)?.take(500) {
            let file = file?;
            let name = file.file_name().to_string_lossy().to_string();
            let skin = category == "Skins";
            let lower = name.to_ascii_lowercase();
            let ext = if skin {
                ".xzp"
            } else if category == "Apps" && lower == "anylink360_manager.xex" {
                ".xex"
            } else if accepts_zip(category) && lower.ends_with(".zip") {
                ".zip"
            } else {
                ".7z"
            };
            if !file.file_type()?.is_file() || !name.to_ascii_lowercase().ends_with(ext) {
                continue;
            }
            let title = name[..name.len() - ext.len()].to_owned();
            if relative(&title).is_err() || title.contains('/') {
                continue;
            }
            cat.items.push(Item {
                id: sha(format!("local/{category}/{name}").as_bytes()),
                category: category.into(),
                source: "Local package".into(),
                title: title.clone(),
                folder: if skin { name.clone() } else { title },
                description:
                    "Imported locally. Review the package contents and target before copying."
                        .into(),
                version: String::new(),
                url: name,
                blocked: String::new(),
                prefix: String::new(),
                digest: String::new(),
                main_hash: String::new(),
            });
        }
    }
    cat.items.sort_by_cached_key(|i| i.title.to_lowercase());
    Ok(())
}
