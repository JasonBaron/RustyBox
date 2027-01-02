use super::*;
use crate::console::fake;
use std::io::Write;
fn item() -> Item {
    catalog::parse("Apps","Test",b"\xef\xbb\xbf[example]\r\nitemTitle=Example\r\nitemVersion=2\r\npath=Example\\\r\ndataurl=https://consolemods.org/wiki/images/a/ab/Example.7z\r\n").unwrap().remove(0)
}
fn job() -> Arc<Job> {
    crate::jobs::Jobs::default()
        .create("console", "homebrew", vec![])
        .ok()
        .unwrap()
}
#[test]
fn restrictions() {
    let c = Console::default();
    assert_eq!(item().target(&c).unwrap(), "/Hdd1/Apps/Example");
    for (path, url, extra) in [
        (
            "..\\save",
            "https://consolemods.org/wiki/images/a/ab/p.7z",
            "",
        ),
        ("Title", "http://example.com/p.7z", ""),
        (
            "Title",
            "https://consolemods.org.evil/wiki/images/a/ab/p.7z",
            "",
        ),
        (
            "Title",
            "https://consolemods.org/wiki/images/a/ab/p.7z",
            "dataurlpart2=second",
        ),
    ] {
        let text = format!("[t]\nitemTitle=a\npath={path}\ndataurl={url}\n{extra}");
        let p = catalog::parse("Apps", "test", text.as_bytes()).unwrap();
        assert!(p[0].target(&c).is_err())
    }
    assert!(catalog::parse("Apps", "test", b"<html>403</html>").is_err());
}
#[test]
fn scripts_are_scoped() {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for file in [
        "UtilityScripts/Test/Main.lua",
        "UtilityScripts/Test/icon.png",
        "UtilityScripts/Test2/Main.lua",
        "Sorts/Size.lua",
        "Sorts/Size.ini",
    ] {
        zip.start_file(
            format!("repo/{file}"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"scriptTitle = \"Test\"\nscriptVersion = 21")
            .unwrap();
    }
    let b = zip.finish().unwrap().into_inner();
    let items = catalog::scripts(&b).unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].version, "21");
    assert_eq!(
        items[0].main_hash,
        sha(b"scriptTitle = \"Test\"\nscriptVersion = 21")
    );
    assert_eq!(
        package::unpack(Path::new("."), &items[0], &b)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        package::unpack(Path::new("."), &items[2], &b)
            .unwrap()
            .len(),
        1
    );
}
#[test]
fn adopt_manual_update_and_restore() {
    let dir = std::env::temp_dir().join(format!("homebrew-{}", std::process::id()));
    let app = dir.join("Hdd1/Apps/Example");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("default.xex"), b"old").unwrap();
    fs::write(app.join("custom.ini"), b"private").unwrap();
    let f = fake::start(&dir, "xbox", "xbox").unwrap();
    let c = Console {
        host: "127.0.0.1".into(),
        port: f.addr.port(),
        ..Default::default()
    };
    let mut ftp = c.connect().unwrap();
    let job = job();
    let inv = scan(&mut ftp, &c, &job).unwrap();
    assert!(inv.paths.contains_key("/Hdd1/Apps/Example"));
    let files = BTreeMap::from([
        ("default.xex".into(), b"new".to_vec()),
        ("custom.ini".into(), b"default".to_vec()),
        ("help.txt".into(), b"text".to_vec()),
    ]);
    let plan = |ftp: &mut Ftp| {
        install::plan(
            ftp,
            &c,
            &item(),
            &files,
            "local".into(),
            "digest".into(),
            &job,
        )
        .unwrap()
    };
    let first = plan(&mut ftp);
    assert_eq!(first.upload, 7);
    assert_eq!(first.replacements, 1);
    assert_eq!(fs::read(app.join("default.xex")).unwrap(), b"old");
    fs::write(app.join("default.xex"), b"mod").unwrap();
    assert_ne!(plan(&mut ftp).revision, first.revision);
    fs::write(app.join("default.xex"), b"old").unwrap();
    assert!(
        install::apply(&mut ftp, &first, &files, &job, || Err(Error::backend(
            "receipt failure"
        )))
        .is_err()
    );
    assert_eq!(fs::read(app.join("default.xex")).unwrap(), b"old");
    assert!(!app.join("help.txt").exists());
    install::apply(&mut ftp, &first, &files, &job, || Ok(())).unwrap();
    assert_eq!(fs::read(app.join("custom.ini")).unwrap(), b"private");
    assert_eq!(fs::read(app.join("default.xex")).unwrap(), b"new");
    assert_eq!(fs::read(app.join("help.txt")).unwrap(), b"text");
    assert!(
        fs::read_dir(&app).unwrap().flatten().any(|e| e
            .file_name()
            .to_string_lossy()
            .ends_with(".bak")
            && fs::read(e.path()).unwrap() == b"old")
    );
    assert_eq!(plan(&mut ftp).upload, 0);
    ftp.quit();
    fs::remove_dir_all(dir).unwrap();
}
#[test]
#[cfg(target_os = "linux")]
fn local_archive() {
    if std::process::Command::new("7z").arg("i").output().is_err() {
        return;
    }
    let root = std::env::temp_dir().join(format!("homebrew-archive-{}", std::process::id()));
    fs::create_dir_all(root.join("Example")).unwrap();
    fs::write(root.join("Example/default.xex"), b"dummy").unwrap();
    fs::write(root.join("Example/setup.ini"), b"config").unwrap();
    let r = std::process::Command::new("7z")
        .current_dir(&root)
        .args(["a", "sample.7z", "Example"])
        .output()
        .unwrap();
    assert!(r.status.success());
    let data = fs::read(root.join("sample.7z")).unwrap();
    let rows = package::unpack(&root, &item(), &data).unwrap();
    assert_eq!(rows["default.xex"], b"dummy");
    assert_eq!(rows["setup.ini"], b"config");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn inventory_distinguishes_script_contents_from_manual_folders() {
    let root = std::env::temp_dir().join(format!("homebrew-inventory-{}", std::process::id()));
    let utility = root.join("Hdd1/Aurora/User/Scripts/Utility/Test");
    fs::create_dir_all(&utility).unwrap();
    fs::write(utility.join("Main.lua"), b"scriptVersion = 1").unwrap();
    let f = fake::start(&root, "xbox", "xbox").unwrap();
    let c = Console {
        host: "127.0.0.1".into(),
        port: f.addr.port(),
        ..Default::default()
    };
    let mut ftp = c.connect().unwrap();
    let mut script = item();
    script.category = "Utility".into();
    script.folder = "Test".into();
    script.prefix = "repo/UtilityScripts/Test/".into();
    script.main_hash = sha(b"scriptVersion = 1");
    let cat = Catalog {
        items: vec![script, item()],
        ..Default::default()
    };
    save(&root.join("catalog.json"), &cat).unwrap();
    let read = |ftp: &mut Ftp| {
        let inv = scan(ftp, &c, &job()).unwrap();
        save(&root.join(format!("{}.json", identity(&c))), &inv).unwrap();
        listing(&root, Some(&c)).unwrap()
    };
    let listing = read(&mut ftp);
    assert_eq!(listing["items"][0]["state"], "Script matches");
    assert_eq!(listing["items"][1]["state"], "Missing");
    fs::write(utility.join("Main.lua"), b"scriptVersion = 2").unwrap();
    assert_eq!(read(&mut ftp)["items"][0]["state"], "Script differs");
    fs::write(utility.join("Main.lua"), b"scriptVersion = 6.1").unwrap();
    fs::write(root.join("Hdd1/Aurora/Aurora.xex"), b"test").unwrap();
    assert_eq!(read(&mut ftp)["items"][0]["state"], "Newer installed");
    let files = BTreeMap::from([("Main.lua".into(), b"scriptVersion = 5".to_vec())]);
    let res = install::plan(
        &mut ftp,
        &c,
        &cat.items[0],
        &files,
        "local".into(),
        "digest".into(),
        &job(),
    );
    assert!(
        res.err()
            .unwrap()
            .to_string()
            .contains("Keeping installed version 6.1")
    );
    ftp.quit();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn custom_skins_and_title_scoped_trainers() {
    let mut i = item();
    let c = Console {
        aurora_path: "Game".into(),
        ..Default::default()
    };
    i.category = "Skins".into();
    i.folder = "Default.XZP".into();
    assert!(i.target(&c).is_err());
    i.folder = "Custom.xzp".into();
    assert_eq!(i.target(&c).unwrap(), "/Game/Skins/Custom.xzp");
    assert!(package::unpack(Path::new("."), &i, b"bad").is_err());
    assert_eq!(
        package::unpack(Path::new("."), &i, b"XUIZ0001")
            .unwrap()
            .len(),
        1
    );
    i.category = "Trainers".into();
    assert!(i.target(&c).is_err());
    i.folder = "545407F2".into();
    assert_eq!(i.target(&c).unwrap(), "/Game/User/Trainers/545407F2");
}

#[test]
fn lua_comparison_is_conservative() {
    assert!(catalog::newer("6.1", "5"));
    assert!(catalog::newer("v6.10", "6.9"));
    assert!(!catalog::newer("v6.0", "6"));
    assert!(!catalog::newer("unknown", "6"));
    assert_eq!(
        catalog::lua_hash(b"\xef\xbb\xbfa\r\nb\r\n"),
        catalog::lua_hash(b"a\nb")
    );
    assert_ne!(catalog::lua_hash(b"a\nb"), catalog::lua_hash(b"a b"));
}

#[test]
fn dashboard_review_uses_existing_tools_folder_and_rejects_duplicates() {
    let dir = std::env::temp_dir().join(format!("dashboard-test-{}", std::process::id()));
    let tools = dir.join("Hdd1/Tools/Series360");
    fs::create_dir_all(&tools).unwrap();
    fs::write(tools.join("default.xex"), b"original").unwrap();
    let f = fake::start(&dir, "xbox", "xbox").unwrap();
    let c = Console {
        host: "127.0.0.1".into(),
        port: f.addr.port(),
        ..Default::default()
    };
    let mut ftp = c.connect().unwrap();
    let job = job();
    let mut cat = Catalog::default();
    catalog::extras(&mut cat);
    let dashboard = cat.items.iter().find(|i| i.bundled_series()).unwrap();
    assert!(cat.items.iter().all(|i| {
        i.category != "Skins"
            || i.target(&Console {
                aurora_path: "Game".into(),
                ..Default::default()
            })
            .is_ok()
    }));
    let files = BTreeMap::from([("default.xex".into(), b"updated".to_vec())]);
    let plan = |ftp: &mut Ftp| {
        install::plan(
            ftp,
            &c,
            dashboard,
            &files,
            "Series360".into(),
            "fixture".into(),
            &job,
        )
    };
    assert_eq!(plan(&mut ftp).unwrap().destination, "/Hdd1/Tools/Series360");
    fs::write(tools.join("LEIA-ME.txt"), b"Series360 0.12.146\n").unwrap();
    assert!(plan(&mut ftp).is_err());
    fs::remove_file(tools.join("LEIA-ME.txt")).unwrap();
    fs::create_dir_all(dir.join("Hdd1/Apps/Series360")).unwrap();
    assert!(plan(&mut ftp).is_err());
    assert_eq!(fs::read(tools.join("default.xex")).unwrap(), b"original");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn manager_and_zip_checks() {
    let mut i = item();
    i.source = "Local package".into();
    i.url = "AnyLink360_Manager.xex".into();
    let path = Path::new(".");
    let xex = b"XEX2 sample executable for test";
    assert!(package::unpack(path, &i, b"invalid").is_err());
    assert_eq!(
        package::unpack(path, &i, xex).unwrap()["AnyLink360_Manager.xex"],
        xex
    );
    i.url = "Emulator.zip".into();
    for name in ["../default.xex", "Test/../../default.xex", "manual.txt"] {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xex).unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        assert!(package::unpack(path, &i, &bytes).is_err());
    }
}

#[test]
fn manager_setup_is_staged_until_installed() {
    let dir = std::env::temp_dir().join(format!("anylink-test-{}", std::process::id()));
    let apps = dir.join("Hdd1/Apps");
    let stage = apps.join("AnyLink360_Manager");
    let installed = apps.join("AnyLink 360 Manager");
    fs::create_dir_all(&stage).unwrap();
    let f = fake::start(&dir, "xbox", "xbox").unwrap();
    let c = Console {
        host: "127.0.0.1".into(),
        port: f.addr.port(),
        ..Default::default()
    };
    let mut ftp = c.connect().unwrap();
    let job = job();
    let status = |ftp: &mut Ftp| {
        let snapshot = scan(ftp, &c, &job).unwrap();
        save(&dir.join(format!("{}.json", identity(&c))), &snapshot).unwrap();
        let listing = listing(&dir, Some(&c)).unwrap();
        listing["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["title"] == "AnyLink360 Manager")
            .unwrap()["state"]
            .clone()
    };
    assert_eq!(status(&mut ftp), "Missing");
    fs::write(stage.join("AnyLink360_Manager.xex"), b"standalone").unwrap();
    assert_eq!(status(&mut ftp), "Staged");
    fs::create_dir_all(&installed).unwrap();
    fs::write(installed.join("default.xex"), b"installed").unwrap();
    assert_eq!(status(&mut ftp), "Detected");
    let mut cat = Catalog::default();
    catalog::extras(&mut cat);
    let i = cat.items.iter().find(|i| i.manager()).unwrap();
    assert_eq!(i.version, "6.1.0");
    let cache = dir.join(format!("{}.xex", i.digest));
    fs::write(&cache, vec![0; 4_988_928]).unwrap();
    let err = catalog::package(&dir, i, false).unwrap_err();
    assert!(
        err.to_string()
            .contains("Cached AnyLink360 Manager changed")
    );
    let files = package::unpack(&dir, i, b"XEX2 manager mock fixture").unwrap();
    assert!(
        install::plan(
            &mut ftp,
            &c,
            i,
            &files,
            "AnyLink360".into(),
            "fixture".into(),
            &job
        )
        .is_err()
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn omni360_installs_once_without_changing_boot_or_existing_builds() {
    let dir = std::env::temp_dir().join(format!("omni-install-{}", std::process::id()));
    let root = dir.join("Hdd1");
    fs::create_dir_all(root.join("Apps")).unwrap();
    fs::write(root.join("launch.ini"), b"Aurora").unwrap();
    let server = fake::start(&dir, "xbox", "xbox").unwrap();
    let c = Console {
        host: "127.0.0.1".into(),
        port: server.addr.port(),
        ..Default::default()
    };
    let mut ftp = c.connect().unwrap();
    let mut cat = Catalog::default();
    catalog::extras(&mut cat);
    let app = cat.items.iter().find(|i| i.omni()).unwrap();
    assert_eq!(app.filename(), "Omni360.xex");
    let cache = dir.join(format!("{}.xex", app.digest));
    fs::write(&cache, b"XEX2 invalid cached data").unwrap();
    assert!(catalog::package(&dir, app, false).is_err());
    assert!(package::unpack(&dir, app, b"invalid").is_err());
    let demo = b"XEX2 synthetic dashboard fixture";
    let files = package::unpack(&dir, app, demo).unwrap();
    assert_eq!(files.len(), 1);
    let job = job();
    let review =
        |ftp: &mut Ftp| install::plan(ftp, &c, app, &files, app.source.clone(), sha(demo), &job);
    let plan = review(&mut ftp).unwrap();
    assert_eq!(plan.destination, "/Hdd1/Apps/Omni360");
    assert_eq!(plan.upload, demo.len() as u64);
    install::apply(&mut ftp, &plan, &files, &job, || Ok(())).unwrap();
    let path = root.join("Apps/Omni360/Omni360.xex");
    assert_eq!(fs::read(&path).unwrap(), demo);
    assert_eq!(review(&mut ftp).unwrap().upload, 0);
    fs::write(&path, b"another build").unwrap();
    assert!(review(&mut ftp).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"another build");
    assert_eq!(fs::read(root.join("launch.ini")).unwrap(), b"Aurora");
    ftp.quit();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn local_ports_match_omni_downloads_and_scan() {
    let dir = std::env::temp_dir().join(format!("ports-{}", std::process::id()));
    let imports = dir.join("import/Ports");
    fs::create_dir_all(&imports).unwrap();
    for name in ["Example.zip", "Other.7z", "Ignore.xex"] {
        fs::write(imports.join(name), b"fixture").unwrap();
    }
    let mut cat = Catalog::default();
    catalog::imports(&dir, &mut cat).unwrap();
    assert_eq!(cat.items.len(), 2);
    let port = &cat.items[0];
    assert_eq!(port.category, "Ports");
    assert!(catalog::accepts_zip(&port.category));
    let target = port.target(&Console::default()).unwrap();
    assert_eq!(target, "/Hdd1/Ports/Example");
    let installed = dir.join("Hdd1/Ports/Example");
    fs::create_dir_all(&installed).unwrap();
    fs::write(installed.join("default.xex"), b"fixture").unwrap();
    let server = fake::start(&dir, "xbox", "xbox").unwrap();
    let c = Console {
        host: "127.0.0.1".into(),
        port: server.addr.port(),
        ..Default::default()
    };
    let mut ftp = c.connect().unwrap();
    assert!(
        scan(&mut ftp, &c, &job())
            .unwrap()
            .paths
            .contains_key(&target)
    );
    ftp.quit();
    fs::remove_dir_all(dir).unwrap();
}
