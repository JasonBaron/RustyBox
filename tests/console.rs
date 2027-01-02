use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use rustybox::{
    web::{self, Config},
    xbox::stfs,
};
use serde_json::{Value, json};
use tower::ServiceExt;

struct Env {
    app: Router,
    root: PathBuf,
}

fn env(name: &str) -> Env {
    let base = std::env::temp_dir().join(format!("rustybox_import_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    for d in ["inbox", "isos", "god", "extra"] {
        fs::create_dir_all(base.join("data").join(d)).unwrap();
    }
    let root = fs::canonicalize(base.join("data")).unwrap();
    let cfg = Config {
        config_dir: base.join("config"),
        roots: vec![root.clone()],
        abgx360: None,
        dotenv: Default::default(),
        igdb_urls: None,
        mock: false,
        auth: None,
    };
    Env {
        app: web::router(web::build_state(cfg).unwrap()),
        root,
    }
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    let b = match body {
        Some(j) => {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(j.to_string())
        }
        None => Body::empty(),
    };
    let mut req = req.body(b).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo("127.0.0.1:1".parse::<SocketAddr>().unwrap()));
    let res = app.clone().oneshot(req).await.unwrap();
    let s = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (s, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn p(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

fn write_god(dir: &Path, title: u32, name: &str, parts: u32, data: &[usize]) {
    let ct = dir.join(format!("{title:08X}")).join("00007000");
    fs::create_dir_all(ct.join("ABCDEF01.data")).unwrap();
    let mut c = stfs::build(b"LIVE", 0x7000, title, 1, name, name);
    c[0x3A0..0x3A4].copy_from_slice(&parts.to_le_bytes());
    fs::write(ct.join("ABCDEF01"), c).unwrap();
    for (i, n) in data.iter().enumerate() {
        fs::write(ct.join(format!("ABCDEF01.data/Data{i:04}")), vec![9u8; *n]).unwrap();
    }
}

async fn wait_job(app: &Router, id: u64) -> Value {
    for _ in 0..600 {
        let (_, j) = call(app, "GET", &format!("/api/jobs/{id}"), None).await;
        if matches!(
            j["job"]["status"].as_str().unwrap(),
            "done" | "failed" | "cancelled"
        ) {
            return j;
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    panic!("job {id} did not finish");
}

async fn settle(app: &Router) {
    for _ in 0..600 {
        let (_, jobs) = call(app, "GET", "/api/jobs", None).await;
        if jobs.as_array().unwrap().iter().all(|j| {
            matches!(
                j["status"].as_str().unwrap(),
                "done" | "failed" | "cancelled"
            )
        }) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    panic!("jobs did not settle");
}

/// (library id, path id)
async fn lib(e: &Env, name: &str, kind: &str, dir: &str, writable: bool) -> (i64, i64) {
    let (s, v) = call(&e.app, "POST", "/api/libraries", Some(json!({"name": name, "kind": kind, "paths": [{"path": p(&e.root.join(dir)), "label": dir, "writable": writable}]}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id = v["id"].as_i64().unwrap();
    let (_, l) = call(&e.app, "GET", &format!("/api/libraries/{id}"), None).await;
    (id, l["paths"][0]["id"].as_i64().unwrap())
}

fn cons_url(id: u32, tail: &str) -> String {
    format!("/api/consoles/{id}{tail}")
}

async fn make_console(e: &Env, port: u16) -> u32 {
    let (s, v) = call(&e.app, "POST", "/api/consoles", Some(json!({"name": "Living room", "host": "127.0.0.1", "port": port, "user": "xbox", "password": "xbox"}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(
        v.get("password").is_none(),
        "the password never goes to the browser: {v}"
    );
    assert_eq!(v["password_set"], true);
    v["id"].as_u64().unwrap() as u32
}

#[tokio::test]
async fn offline_status_and_failed_scan_keep_cached_inventory() {
    let e = env("offline_console");
    let id = make_console(&e, 1).await;
    let cache = e
        .root
        .parent()
        .unwrap()
        .join(format!("config/console-{id}-games.json"));
    fs::write(&cache,br#"{"scanned":123,"games":[{"title_id":"4D5307F1","name":"Fable II","path":"/Hdd1/Games/4D5307F1","content":[],"size":1024}]}"#).unwrap();
    let (_, offline) = call(&e.app, "GET", &cons_url(id, "/status"), None).await;
    assert_eq!(offline["state"], "offline");
    let (_, v) = call(&e.app, "POST", &cons_url(id, "/scan"), None).await;
    let j = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(j["job"]["status"], "failed");
    let (_, inv) = call(&e.app, "GET", &cons_url(id, "/inventory?library=0"), None).await;
    assert_eq!(inv["stale"], true);
    assert_eq!(inv["scanned"], 123);
    assert_eq!(inv["console_games"][0]["title_id"], "4D5307F1");
}

#[tokio::test]
async fn a_console_can_be_browsed_scanned_compared_and_sent_games() {
    let e = env("console");
    let srv_root = e.root.parent().unwrap().join("fakeconsole");
    let _ = fs::remove_dir_all(&srv_root);
    rustybox::console::seed_mock(&srv_root).unwrap();
    let srv = rustybox::console::fake::start(&srv_root, "xbox", "xbox").unwrap();
    let id = make_console(&e, srv.addr.port()).await;

    let (_, online) = call(&e.app, "GET", &cons_url(id, "/status"), None).await;
    assert_eq!(online["state"], "online");
    // Test the connection: the drives are listed. A wrong password is explained.
    let (s, v) = call(
        &e.app,
        "POST",
        "/api/consoles/test",
        Some(json!({"id": id, "name": "x", "host": "127.0.0.1", "port": srv.addr.port()})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(
        v["drives"].as_array().unwrap().iter().any(|d| d == "Hdd1"),
        "{v}"
    );
    let (s, v) = call(&e.app, "POST", "/api/consoles/test", Some(json!({"name": "x", "host": "127.0.0.1", "port": srv.addr.port(), "user": "xbox", "password": "wrong"}))).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "{v}");
    assert_eq!(v["error"], "CONSOLE_LOGIN");
    // Nothing listening: a clear message rather than a hang.
    let (s, v) = call(&e.app, "POST", "/api/consoles/test", Some(json!({"name": "x", "host": "127.0.0.1", "port": 1, "user": "xbox", "password": "xbox"}))).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY, "{v}");
    assert_eq!(v["error"], "CONSOLE_UNREACHABLE");

    // Browse, make a folder, rename it, and delete only after a confirmation preview.
    let (_, v) = call(&e.app, "GET", &cons_url(id, "/ls?path=Hdd1:%5CGames"), None).await;
    assert_eq!(v["path"], "/Hdd1/Games");
    assert_eq!(v["entries"].as_array().unwrap().len(), 2, "{v}");
    let (s, _) = call(
        &e.app,
        "POST",
        &cons_url(id, "/mkdir"),
        Some(json!({"path": "Hdd1/Games/Temp/Deep"})),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(
        &e.app,
        "POST",
        &cons_url(id, "/rename"),
        Some(json!({"from": "Hdd1/Games/Temp", "to": "Hdd1/Games/Temp2"})),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(srv_root.join("Hdd1/Games/Temp2/Deep").is_dir());
    let (s, _) = call(
        &e.app,
        "POST",
        &cons_url(id, "/mkdir"),
        Some(json!({"path": "Hdd1"})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "never the top of a drive");
    let (_, pre) = call(
        &e.app,
        "POST",
        &cons_url(id, "/delete"),
        Some(json!({"path": "Hdd1/Games/Temp2"})),
    )
    .await;
    assert_eq!(pre["is_dir"], true);
    assert!(
        srv_root.join("Hdd1/Games/Temp2").exists(),
        "a preview deletes nothing"
    );
    let (_, v) = call(
        &e.app,
        "POST",
        &cons_url(id, "/delete"),
        Some(json!({"path": "Hdd1/Games/Temp2", "confirm": true})),
    )
    .await;
    wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert!(!srv_root.join("Hdd1/Games/Temp2").exists());

    // Scan, then compare with a library that has Alan Wake, Fable II and an ISO game.
    let (_, v) = call(&e.app, "POST", &cons_url(id, "/scan"), None).await;
    wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    let (_, g) = call(&e.app, "GET", &cons_url(id, "/games"), None).await;
    assert_eq!(g["games"].as_array().unwrap().len(), 2, "{g}");
    write_god(
        &e.root.join("god/Alan Wake"),
        0x4D53_0805,
        "Alan Wake",
        2,
        &[100, 100],
    );
    write_god(
        &e.root.join("god/Fable II"),
        0x4D53_07F1,
        "Fable II",
        2,
        &[4000, 4000],
    );
    let god = lib(&e, "GODs", "god", "god", true).await;
    call(
        &e.app,
        "POST",
        &format!("/api/libraries/{}/scan", god.0),
        None,
    )
    .await;
    settle(&e.app).await;
    let (_, c) = call(
        &e.app,
        "GET",
        &cons_url(id, &format!("/compare?library={}", god.0)),
        None,
    )
    .await;
    assert_eq!(c["both"].as_array().unwrap().len(), 1, "{c}");
    assert_eq!(c["only_library"].as_array().unwrap().len(), 1, "{c}");
    assert_eq!(
        c["only_console"].as_array().unwrap().len(),
        1,
        "Gears is only on the console: {c}"
    );
    let fable = c["only_library"][0].clone();

    // Plan, then send Fable II.
    let body = json!({"items": [{"library_id": god.0, "item_id": fable["item_id"]}], "layout": "name_titleid"});
    let (s, plan) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/plan"),
        Some(body.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{plan}");
    assert_eq!(plan["ok"], true, "{plan}");
    assert_eq!(
        plan["entries"][0]["output"], "/Hdd1/Games/Fable II/4D5307F1",
        "{plan}"
    );
    assert!(
        !srv_root.join("Hdd1/Games/Fable II").exists(),
        "planning changes nothing"
    );
    let (s, v) = call(&e.app, "POST", &cons_url(id, "/send/start"), Some(body)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let j = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(j["job"]["status"], "done", "{j}");
    let on = srv_root.join("Hdd1/Games/Fable II/4D5307F1/00007000/ABCDEF01.data/Data0000");
    assert_eq!(fs::metadata(on).unwrap().len(), 4000);

    let (status, evidence) = call(&e.app, "GET", &cons_url(id, "/deployments"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(evidence["manifests"][0]["state"], "complete");
    assert_eq!(
        evidence["manifests"][0]["files"][0]["verification"],
        "size_checked"
    );
    let (status, index) = call(&e.app, "GET", &cons_url(id, "/index"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(index["index"]["remote_synced_at"].is_number(), "{index}");

    let selection = json!({
        "items":[{"library_id":god.0,"item_id":fable["item_id"]}],
        "exact_source":true,"repair":true,"checksum_readback":true,"layout":"name_titleid",
        "packages":{(fable["item_id"].to_string()):["00007000/ABCDEF01"]},
        "targets":{(fable["item_id"].to_string()):[{"path":"/Hdd1/Games/Fable II/4D5307F1/00007000/ABCDEF01","media_id":"00000001","disc":1}]}
    });
    let receipt = srv_root.join("Hdd1/Games/Fable II/4D5307F1/RustyBox.json");
    let before = fs::read(&receipt).unwrap();
    let (s, v) = call(
        &e.app,
        "POST",
        &cons_url(id, "/verify"),
        Some(json!({"selection":selection})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let report = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(report["job"]["status"], "done", "{report}");
    let event = report["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "console_verify")
        .unwrap();
    assert_eq!(event["data"]["verified"], 3);
    assert_eq!(event["data"]["upload_bytes"], 0);
    assert_eq!(before, fs::read(&receipt).unwrap());
    let mut changed = event["data"]["selection"].clone();
    changed["reviewed_console"][2] = json!(1);
    let (status, _) = call(&e.app, "POST", &cons_url(id, "/send/start"), Some(changed)).await;
    assert!(!status.is_success());
    let mut unsafe_selection = selection.clone();
    unsafe_selection["replace"] = json!(true);
    let (s, _) = call(
        &e.app,
        "POST",
        &cons_url(id, "/verify"),
        Some(json!({"selection":unsafe_selection})),
    )
    .await;
    assert!(!s.is_success());
    // The old Alan Wake on the console is under another name and has a save beside it; replace it.
    let old = srv_root.join("Hdd1/Games/Alan Wake/4D530805");
    fs::create_dir_all(old.join("00000001")).unwrap();
    fs::write(old.join("00000001/save.bin"), b"progress").unwrap();
    let (_, items) = call(
        &e.app,
        "GET",
        &format!("/api/libraries/{}/items?q=Alan", god.0),
        None,
    )
    .await;
    let aw = items["items"][0]["id"].clone();
    let rbody = json!({"items": [{"library_id": god.0, "item_id": aw}], "replace": true, "layout": "titleid"});
    let (_, plan) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/plan"),
        Some(rbody.clone()),
    )
    .await;
    let steps = plan["entries"][0]["steps"].to_string();
    assert!(
        steps.contains("Remove the old copy") && steps.contains("/Hdd1/Games/Alan Wake/4D530805"),
        "{steps}"
    );
    let (_, v) = call(&e.app, "POST", &cons_url(id, "/send/start"), Some(rbody)).await;
    let j = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(j["job"]["status"], "done", "{j}");
    assert_eq!(
        fs::read(old.join("00000001/save.bin")).unwrap(),
        b"progress",
        "saves are never touched"
    );
    assert!(
        srv_root.join("Hdd1/Games/4D530805/00007000").is_dir(),
        "the new copy is in the layout asked for"
    );
    assert!(
        !old.join("00007000").exists(),
        "the old game files are gone"
    );

    // A USB stick can't take a file over 4 GB: refused in the plan, not halfway through.
    let (_, v) = call(&e.app, "PUT", &cons_url(id, ""), Some(json!({"name": "Living room", "host": "127.0.0.1", "port": srv.addr.port(), "game_paths": ["Hdd1/Games", "Usb0/Games"], "user": "xbox", "password": ""}))).await;
    assert_eq!(v["game_paths"].as_array().unwrap().len(), 2, "{v}");
    let (s, _) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/plan"),
        Some(json!({"items": [{"library_id": god.0, "item_id": aw}], "dest": "Usb0/Games"})),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/plan"),
        Some(json!({"items": [{"library_id": god.0, "item_id": aw}], "dest": "Hdd1/Elsewhere"})),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::BAD_REQUEST,
        "only the console's own games folders: {v}"
    );

    // Fetch a console folder into a library folder here.
    let (_, v) = call(&e.app, "POST", &cons_url(id, "/fetch"), Some(json!({"path": "Hdd1/Games/Gears of War", "library_id": god.0, "path_id": god.1, "rel": "From console/Gears of War"}))).await;
    let j = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(j["job"]["status"], "done", "{j}");
    assert!(
        e.root
            .join("god/From console/Gears of War/4D5307D5/00007000/A1B2C3D4E5.data/Data0000")
            .is_file()
    );

    // Removing the console forgets it, and its password file entry with it.
    let (s, _) = call(&e.app, "DELETE", &cons_url(id, ""), None).await;
    assert_eq!(s, StatusCode::OK);
    let (_, l) = call(&e.app, "GET", "/api/consoles", None).await;
    assert_eq!(l.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn games_in_a_folder_such_as_a_usb_stick_can_be_sent_straight_to_the_console() {
    let e = env("consolefolder");
    let srv_root = e.root.parent().unwrap().join("fakeconsole2");
    let _ = fs::remove_dir_all(&srv_root);
    rustybox::console::seed_mock(&srv_root).unwrap();
    let srv = rustybox::console::fake::start(&srv_root, "xbox", "xbox").unwrap();
    let id = make_console(&e, srv.addr.port()).await;
    // A "stick" with a GOD game on it, mounted inside an allowed folder.
    write_god(
        &e.root.join("inbox/Stick/Alan Wake"),
        0x4D53_0805,
        "Alan Wake",
        2,
        &[2000, 2000],
    );
    fs::write(e.root.join("inbox/Stick/readme.txt"), b"hi").unwrap();
    let folder = p(&e.root.join("inbox/Stick"));
    let (st, scan) = call(
        &e.app,
        "POST",
        "/api/import/scan",
        Some(json!({"source": {"kind": "folder", "path": folder}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{scan}");
    let cand = scan["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["title_id"] == "4D530805")
        .unwrap();
    let body =
        json!({"folder": {"path": folder, "select": [cand["id"]]}, "layout": "name_titleid"});
    let (st, plan) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/plan"),
        Some(body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{plan}");
    assert_eq!(plan["ok"], true, "{plan}");
    assert_eq!(
        plan["entries"][0]["output"], "/Hdd1/Games/Alan Wake/4D530805",
        "{plan}"
    );
    // Something that isn't in the folder is refused rather than guessed at.
    let (st, _) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/plan"),
        Some(json!({"folder": {"path": folder, "select": ["Nope"]}})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (_, v) = call(&e.app, "POST", &cons_url(id, "/send/start"), Some(body)).await;
    let j = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(j["job"]["status"], "done", "{j}");
    let data = srv_root.join("Hdd1/Games/Alan Wake/4D530805/00007000/ABCDEF01.data/Data0000");
    assert_eq!(fs::metadata(data).unwrap().len(), 2000);
}

#[tokio::test]
async fn iso_disc_batch_converts_temporarily_and_keeps_one_title_layout() {
    let e = env("iso_pipeline");
    for disc in [1u8, 2] {
        let bytes = rustybox::xbox::xiso::build_simple_disc(&rustybox::xbox::xex::build(
            0x11223300 + disc as u32,
            0x4D530805,
            disc,
            2,
        ));
        fs::write(
            e.root.join(format!(
                "isos/disc{disc}.{}",
                if disc == 1 { "iso" } else { "xiso" }
            )),
            bytes,
        )
        .unwrap();
    }
    let library = lib(&e, "Original ISOs", "iso", "isos", false).await;
    call(
        &e.app,
        "POST",
        &format!("/api/libraries/{}/scan", library.0),
        None,
    )
    .await;
    settle(&e.app).await;
    let server_root = e.root.parent().unwrap().join("console");
    fs::create_dir_all(server_root.join("Hdd1")).unwrap();
    let server = rustybox::console::fake::start_with(
        &server_root,
        "xbox",
        "xbox",
        rustybox::console::fake::Quirks {
            xcrc: true,
            ..Default::default()
        },
    )
    .unwrap();
    let id = make_console(&e, server.addr.port()).await;
    let (status, inventory) =
        call(&e.app, "GET", &cons_url(id, "/inventory?library=0"), None).await;
    assert_eq!(status, StatusCode::OK, "{inventory}");
    assert_eq!(inventory["items"].as_array().unwrap().len(), 2);
    let refs: Vec<_> = inventory["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| json!({"library_id":i["library_id"],"item_id":i["item_id"]}))
        .collect();
    let request = json!({"items":refs,"layout":"titleid","after_copy":"restart_aurora"});
    let (status, _) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/start"),
        Some(request.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    fs::create_dir_all(server_root.join("Hdd1/Aurora")).unwrap();
    fs::write(server_root.join("Hdd1/Aurora/Aurora.xex"), b"mock").unwrap();
    let (_, plan) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/plan"),
        Some(request.clone()),
    )
    .await;
    assert_eq!(plan["ok"], true, "{plan}");
    assert_eq!(plan["actions"]["restart_aurora"], true);
    assert_eq!(plan["actions"]["reboot"], true);
    for entry in plan["entries"].as_array().unwrap() {
        assert_eq!(entry["output"], "/Hdd1/Games/4D530805");
        assert_eq!(entry["converts_iso"], true);
    }
    let (status, result) = call(&e.app, "POST", &cons_url(id, "/send/start"), Some(request)).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let job = wait_job(&e.app, result["job"].as_u64().unwrap()).await;
    assert_eq!(job["job"]["status"], "done", "{job}");
    assert_eq!(
        server.actions.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "{job}"
    );
    let (_, inventory) = call(&e.app, "GET", &cons_url(id, "/inventory?library=0"), None).await;
    assert_eq!(
        inventory["console_games"][0]["packages"][0]["verified_at_upload"], true,
        "{inventory}"
    );
    let (_, games) = call(&e.app, "GET", &cons_url(id, "/games"), None).await;
    assert_eq!(games["games"].as_array().unwrap().len(), 1);
    assert_eq!(games["games"][0]["packages"].as_array().unwrap().len(), 2);
    let (_, evidence) = call(&e.app, "GET", &cons_url(id, "/index"), None).await;
    assert_eq!(
        evidence["index"]["deployments"].as_array().unwrap().len(),
        1,
        "{evidence}"
    );
    assert_eq!(
        evidence["index"]["deployments"][0]["files"]
            .as_array()
            .unwrap()
            .len(),
        4,
        "{evidence}"
    );
    assert!(e.root.join("isos/disc1.iso").exists());
    assert!(e.root.join("isos/disc2.xiso").exists());
    let scratch = e.root.parent().unwrap().join("config/conversion-temp");
    assert_eq!(fs::read_dir(scratch).unwrap().count(), 0);
    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let target = to.join(e.file_name());
            if e.path().is_dir() {
                copy_tree(&e.path(), &target);
            } else {
                fs::copy(e.path(), target).unwrap();
            }
        }
    }
    copy_tree(
        &server_root.join("Hdd1/Games/4D530805"),
        &e.root.join("god/4D530805"),
    );
    let gods = lib(&e, "Reusable GOD", "god", "god", false).await;
    call(
        &e.app,
        "POST",
        &format!("/api/libraries/{}/scan", gods.0),
        None,
    )
    .await;
    settle(&e.app).await;
    let second = inventory["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["disc"] == 2)
        .unwrap();
    let (_,reuse)=call(&e.app,"POST",&cons_url(id,"/send/plan"),Some(json!({"items":[{"library_id":second["library_id"],"item_id":second["item_id"]}],"layout":"titleid"}))).await;
    assert_eq!(reuse["ok"], true, "{reuse}");
    assert_eq!(reuse["entries"][0]["converts_iso"], false, "{reuse}");
    assert_eq!(reuse["entries"][0]["package_count"], 1);
    assert_eq!(reuse["entries"][0]["disc"], 2);
    assert!(
        reuse["entries"][0]["steps"]
            .to_string()
            .contains("Reuse an existing GOD")
    );
    // Direct GOD selection must use the chosen header, even if the library indexed disc 1.
    let (_, inventory) = call(&e.app, "GET", &cons_url(id, "/inventory?library=0"), None).await;
    let god = inventory["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "god")
        .unwrap();
    let package = |disc: u8| {
        god["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["disc"] == disc)
            .unwrap()["path"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let first = package(1);
    let second = package(2);
    let key = god["item_id"].to_string();
    let mut direct = json!({"items":[{"library_id":gods.0, "item_id":god["item_id"]}], "packages":{(key.clone()):[second]}, "layout":"titleid"});
    let plan_url = cons_url(id, "/send/plan");
    let (_, plan) = call(&e.app, "POST", &plan_url, Some(direct.clone())).await;
    assert_eq!(plan["ok"], true, "{plan}");
    assert_eq!(plan["entries"][0]["disc"], 2);
    assert_eq!(plan["entries"][0]["package_paths"], json!([second]));
    assert_eq!(
        plan["entries"][0]["source_bytes"],
        plan["entries"][0]["bytes"]
    );
    direct["replace"] = json!(true);
    let (_, same) = call(&e.app, "POST", &plan_url, Some(direct.clone())).await;
    assert_eq!(same["ok"], true, "{same}");
    direct["layout"] = json!("name_titleid");
    let (_, moved) = call(&e.app, "POST", &plan_url, Some(direct.clone())).await;
    assert_eq!(moved["ok"], false, "{moved}");
    assert!(
        moved["entries"][0]["problems"]
            .to_string()
            .contains("other discs")
    );
    // A missing part on disc 1 must not block sending a healthy disc 2.
    fs::remove_file(e.root.join(format!("god/4D530805/{first}.data/Data0000"))).unwrap();
    direct["replace"] = json!(false);
    let (_, healthy) = call(&e.app, "POST", &plan_url, Some(direct.clone())).await;
    assert_eq!(healthy["ok"], true, "{healthy}");
    direct["packages"][&key] = json!([first]);
    let (_, damaged) = call(&e.app, "POST", &plan_url, Some(direct.clone())).await;
    assert_eq!(damaged["ok"], false, "{damaged}");
    direct["packages"][&key] = json!([second, second]);
    let (status, _) = call(&e.app, "POST", &plan_url, Some(direct)).await;
    assert!(status.is_client_error());
}

#[tokio::test]
async fn retry_uses_only_the_failed_item_and_rechecks_current_space_and_source() {
    let e = env("retry_one");
    let root = e.root.parent().unwrap().join("console");
    let blocked = root.join("Hdd1/Games/4D530805/00007000/ABCDEF01");
    fs::create_dir_all(blocked.parent().unwrap()).unwrap();
    fs::write(&blocked, b"preserve").unwrap();
    let server = rustybox::console::fake::start(&root, "xbox", "xbox").unwrap();
    let id = make_console(&e, server.addr.port()).await;
    for title in [0x4D5307F1, 0x4D530805] {
        write_god(&e.root.join("god"), title, "Game", 1, &[1000]);
    }
    let (lib, _) = lib(&e, "Games", "god", "god", false).await;
    call(&e.app, "POST", &format!("/api/libraries/{lib}/scan"), None).await;
    settle(&e.app).await;
    let (_, inventory) = call(&e.app, "GET", &cons_url(id, "/inventory?library=0"), None).await;
    let items: Vec<_> = inventory["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| json!({"library_id":lib,"item_id":i["item_id"]}))
        .collect();
    let (_, start) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/start"),
        Some(json!({"items":items})),
    )
    .await;
    let job = start["job"].as_u64().unwrap();
    let result = wait_job(&e.app, job).await;
    assert_eq!(result["job"]["status"], "failed", "{result}");
    assert_eq!(fs::read(&blocked).unwrap(), b"preserve");
    let url = format!("/api/jobs/{job}");
    let (_, pending) = call(&e.app, "GET", &format!("{url}/recovery"), None).await;
    assert_eq!(pending["items"].as_array().unwrap().len(), 1, "{pending}");
    assert_eq!(pending["items"][0]["index"], 1);
    let (s, _) = call(&e.app, "POST", &format!("{url}/retry/0/start"), None).await;
    assert!(s.is_client_error());
    fs::remove_file(&blocked).unwrap();
    let (_, plan) = call(&e.app, "POST", &format!("{url}/retry/1/plan"), None).await;
    assert_eq!(plan["entries"].as_array().unwrap().len(), 1, "{plan}");
    assert_eq!(plan["entries"][0]["title_id"], "4D530805");
    assert!(plan["capacity"]["available_bytes"].is_number());
    let (_, retry) = call(&e.app, "POST", &format!("{url}/retry/1/start"), None).await;
    let end = wait_job(&e.app, retry["job"].as_u64().unwrap()).await;
    assert_eq!(end["job"]["status"], "done", "{end}");
    assert!(blocked.exists());
    assert!(
        end["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "upload" && e["file_done"] == e["file_bytes"])
    );
    let (_, delta) = call(
        &e.app,
        "GET",
        &format!("{url}?from={}", result["next"]),
        None,
    )
    .await;
    assert_eq!(delta["events"], json!([]));
}

#[tokio::test]
async fn package_installer_routes_by_header_and_preserves_existing_content() {
    use rustybox::{content::install, transfer::Loc};
    let e = env("package_install");
    let root = e.root.join("extra");
    let loc = Loc::Local(root.clone());
    for (content, dir) in [
        (2, "00000002"),
        (0xD0000, "000D0000"),
        (0xB0000, "000B0000"),
    ] {
        fs::write(
            root.join("pkg"),
            stfs::build(b"LIVE", content, 0x1234ABCD, 0, "", ""),
        )
        .unwrap();
        let spec = install::package(loc.clone(), "pkg").unwrap();
        assert_eq!(
            spec.files[0].targets[0],
            format!("/Hdd1/Content/0000000000000000/1234ABCD/{dir}/pkg")
        );
    }
    for (magic, content) in [(b"CON ", 2), (b"PIRS", 0x7000), (b"LIVE", 1)] {
        fs::write(
            root.join("pkg"),
            stfs::build(magic, content, 0x1234ABCD, 0, "", ""),
        )
        .unwrap();
        assert!(install::package(loc.clone(), "pkg").is_err());
    }
    let data = stfs::build(b"PIRS", 2, 0x1234ABCD, 0, "", "");
    fs::write(root.join("pkg"), &data).unwrap();
    let lib = lib(&e, "Packages", "packages", "extra", false).await;
    call(
        &e.app,
        "POST",
        &format!("/api/libraries/{}/scan", lib.0),
        None,
    )
    .await;
    settle(&e.app).await;
    let (_, items) = call(
        &e.app,
        "GET",
        &format!("/api/libraries/{}/items", lib.0),
        None,
    )
    .await;
    let server_root = e.root.parent().unwrap().join("console");
    fs::create_dir_all(server_root.join("Hdd1")).unwrap();
    let server = rustybox::console::fake::start(&server_root, "xbox", "xbox").unwrap();
    let id = make_console(&e, server.addr.port()).await;
    let req =
        json!({"console_id":id,"local":{"library_id":lib.0,"item_id":items["items"][0]["id"]}});
    let (_, plan) = call(
        &e.app,
        "POST",
        "/api/content/install/plan",
        Some(req.clone()),
    )
    .await;
    assert_eq!(plan["fixed"], true, "{items} {plan}");
    let target = server_root.join("Hdd1/Content/0000000000000000/1234ABCD/00000002/pkg");
    for expected in ["done", "failed"] {
        let (_, job) = call(
            &e.app,
            "POST",
            "/api/content/install/start",
            Some(req.clone()),
        )
        .await;
        let info = wait_job(&e.app, job["job"].as_u64().unwrap()).await;
        assert_eq!(info["job"]["status"], expected, "{info}");
        if expected == "done" {
            assert_eq!(fs::read(&target).unwrap(), data);
            fs::write(&target, b"existing").unwrap();
        }
    }
    assert_eq!(fs::read(&target).unwrap(), b"existing");
}

// A tiny ZArchive containing a single default.xex, using a real Zstd block.
fn zar_fixture(xex: &[u8]) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let mut block = xex.to_vec();
    block.resize(65536, 0);
    let mut data = zstd::bulk::compress(&block, 1).unwrap();
    let size = data.len();
    data.resize(size.next_multiple_of(8), 0);
    let records = data.len();
    data.resize(records + 40, 0);
    data[records + 8..records + 10].copy_from_slice(&((size - 1) as u16).to_be_bytes());
    let names = data.len();
    data.extend_from_slice(b"\x0bdefault.xex");
    let tree = data.len();
    for v in [0x7fffffffu32, 1, 1, 0, 0x80000000, 0, xex.len() as u32, 0] {
        data.extend_from_slice(&v.to_be_bytes())
    }
    let end = data.len();
    for field in [0, size, records, 40, names, 12, tree, 32, end, 0, end, 0] {
        data.extend_from_slice(&(field as u64).to_be_bytes())
    }
    data.extend_from_slice(&[0; 32]);
    data.extend_from_slice(&((end + 144) as u64).to_be_bytes());
    data.extend_from_slice(&0x61BF3A01_169F52D6u64.to_be_bytes());
    let hash = Sha256::digest(&data);
    data[end + 96..end + 128].copy_from_slice(&hash);
    data
}

#[tokio::test]
async fn archive_disc_selection_integrity_and_cleanup() {
    use rustybox::xbox::{xex, xiso};
    use std::io::Write;
    let e = env("archive_pipeline");
    let root = e.root.join("extra");
    let xex = |d: u8| xex::build(0x11223300 + d as u32, 0x4D530805, d, 2);
    let zar = zar_fixture(&xex(1));
    fs::write(root.join("different name.ZAR"), &zar).unwrap();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for d in [1, 2] {
        zip.start_file(
            format!("nested/disc{d}.iso"),
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(&xiso::build_simple_disc(&xex(d))).unwrap();
    }
    let zip = zip.finish().unwrap().into_inner();
    fs::write(root.join("two.zip"), &zip).unwrap();
    fs::write(
        e.root.join("isos/local.iso"),
        xiso::build_simple_disc(&xex(1)),
    )
    .unwrap();
    let archive = lib(&e, "Archive", "archive", "extra", false).await;
    let iso = lib(&e, "ISO", "iso", "isos", false).await;
    let (s, _) = call(
        &e.app,
        "PUT",
        &format!("/api/libraries/{}/paths/{}", archive.0, archive.1),
        Some(json!({"writable":true})),
    )
    .await;
    assert!(!s.is_success());
    for (lid, _) in [archive, iso] {
        let (_, v) = call(&e.app, "POST", &format!("/api/libraries/{lid}/scan"), None).await;
        let job = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
        assert_eq!(job["job"]["status"], "done", "{job}");
    }
    let (_, games) = call(&e.app, "GET", "/api/games", None).await;
    assert_eq!(games["total"], 1, "{games}");
    assert_eq!(
        games["games"][0]["copies"].as_array().unwrap().len(),
        4,
        "{games}"
    );
    let server_root = e.root.parent().unwrap().join("console");
    fs::create_dir_all(server_root.join("Hdd1")).unwrap();
    let server = rustybox::console::fake::start_with(
        &server_root,
        "xbox",
        "xbox",
        rustybox::console::fake::Quirks {
            xcrc: true,
            ..Default::default()
        },
    )
    .unwrap();
    let id = make_console(&e, server.addr.port()).await;
    let (_, inventory) = call(&e.app, "GET", &cons_url(id, "/inventory?library=0"), None).await;
    let refs: Vec<_> = inventory["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "zar" || i["kind"] == "zip" && i["disc"] == 2)
        .map(|i| json!({"library_id":i["library_id"],"item_id":i["item_id"]}))
        .collect();
    assert_eq!(refs.len(), 2, "{inventory}");
    let scratch = e.root.parent().unwrap().join("config/conversion-temp");
    let mut damaged = zar.clone();
    let len = damaged.len();
    damaged[len - 48] ^= 1;
    fs::write(root.join("different name.ZAR"), damaged).unwrap();
    let (s, v) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/start"),
        Some(json!({"items":[refs[0]],"layout":"titleid"})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let job = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(job["job"]["status"], "failed", "{job}");
    assert!(job.to_string().contains("SHA-256"), "{job}");
    assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
    assert!(!server_root.join("Hdd1/Games/4D530805").exists());
    fs::write(root.join("different name.ZAR"), &zar).unwrap();
    let (s, v) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/start"),
        Some(json!({"items":refs,"layout":"titleid"})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let job = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(job["job"]["status"], "done", "{job}");
    let (_, games) = call(&e.app, "GET", &cons_url(id, "/games"), None).await;
    assert_eq!(
        games["games"][0]["packages"].as_array().unwrap().len(),
        2,
        "{games}"
    );
    assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
    let receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(server_root.join("Hdd1/Games/4D530805/RustyBox.json")).unwrap(),
    )
    .unwrap();
    let files = receipt["files"].as_object().unwrap();
    assert_eq!(
        files.keys().filter(|path| path.contains(".data/")).count(),
        2
    );
    assert!(files.values().all(|e| e["method"] == "ftp_xcrc"));
    assert_eq!(fs::read(root.join("different name.ZAR")).unwrap(), zar);
    assert_eq!(fs::read(root.join("two.zip")).unwrap(), zip);
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    assert_eq!(server.actions.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[test]
fn archives_refuse_unsafe_paths_and_check_cancellation() {
    use rustybox::{archive, convert::Ctl};
    use std::io::Write;
    let e = env("archive_bad");
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("../game.iso", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"test").unwrap();
    fs::write(
        e.root.join("unsafe.zip"),
        zip.finish().unwrap().into_inner(),
    )
    .unwrap();
    assert!(archive::members(&e.root, "unsafe.zip").is_err());
    let mut zar = zar_fixture(&rustybox::xbox::xex::build(1, 2, 1, 1));
    let name = zar.windows(11).position(|w| w == b"default.xex").unwrap();
    let path = e.root.join("game.zar");
    fs::write(&path, &zar).unwrap();
    let src = archive::Source::open(&e.root, "game.zar", zar.len() as u64).unwrap();
    let dest = e.root.join("extra");
    assert!(
        src.stage(
            &dest,
            &Ctl {
                cancelled: &|| true,
                progress: &|_, _| {}
            }
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    zar[name..name + 11].copy_from_slice(b"../game.xex");
    fs::write(path, &zar).unwrap();
    assert!(archive::Source::open(&e.root, "game.zar", zar.len() as u64).is_err());
}

#[tokio::test]
async fn audit_requires_exact_recovery_and_current_evidence() {
    use rustybox::xbox::{xex, xiso};
    use std::io::Write;
    let e = env("audit_retention");
    let game = xex::build(0x11223344, 0x4D530805, 1, 2);
    let disc = xiso::build_simple_disc(&game);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("archived.iso", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&disc).unwrap();
    let zip = zip.finish().unwrap().into_inner();
    let dir = e.root.join("extra");
    fs::write(dir.join("disc.zip"), &zip).unwrap();
    let mut bad = zar_fixture(&game);
    fs::write(dir.join("layout.zar"), &bad).unwrap();
    let n = bad.len();
    bad[n - 9] ^= 1;
    fs::write(dir.join("corrupt.zar"), &bad).unwrap();
    let isos = e.root.join("isos");
    fs::write(isos.join("exact.iso"), &disc).unwrap();
    fs::write(e.root.join("inbox/protected.iso"), &disc).unwrap();
    let mut variant = disc.clone();
    variant[0] ^= 1;
    fs::write(isos.join("layout.iso"), &variant).unwrap();
    let mut other = game.clone();
    other.push(42);
    fs::write(isos.join("variant.iso"), xiso::build_simple_disc(&other)).unwrap();
    fs::write(
        isos.join("missing.iso"),
        xiso::build_simple_disc(&xex::build(1234, 4321, 1, 1)),
    )
    .unwrap();
    for (kind, path, writable) in [
        ("iso", "isos", true),
        ("iso", "inbox", false),
        ("archive", "extra", false),
    ] {
        let (id, _) = lib(&e, path, kind, path, writable).await;
        let (_, v) = call(&e.app, "POST", &format!("/api/libraries/{id}/scan"), None).await;
        assert_eq!(
            wait_job(&e.app, v["job"].as_u64().unwrap()).await["job"]["status"],
            "done"
        );
    }
    settle(&e.app).await;
    let api = "/api/library-audit";
    let (_, start) = call(&e.app, "GET", api, None).await;
    assert_eq!(start["candidates"], 0);
    let quick: Vec<_> = start["isos"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["zar_pair"].is_number())
        .collect();
    assert_eq!(quick.len(), 1, "{start}");
    assert!(quick[0]["path"].as_str().unwrap().ends_with("/layout.iso"));
    assert!(quick[0]["proof"].is_null());
    for _ in 0..2 {
        let (_, v) = call(&e.app, "POST", api, Some(json!({}))).await;
        let job = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
        assert_eq!(job["job"]["status"], "done", "{job}");
        let (_, r) = call(&e.app, "GET", api, None).await;
        assert_eq!(r["candidates"], 1, "{r}");
        assert_eq!(r["candidate_bytes"], disc.len());
        for (name, status) in [
            ("exact.iso", "candidate"),
            ("protected.iso", "protected"),
            ("layout.iso", "content_only"),
            ("variant.iso", "different"),
            ("missing.iso", "no_archive"),
        ] {
            let row = r["isos"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["path"].as_str().unwrap().ends_with(&format!("/{name}")))
                .unwrap();
            assert_eq!(row["status"], status, "{row}");
            assert_eq!(row["zar_pair"].is_number(), name == "layout.iso", "{row}");
            if name == "exact.iso" {
                assert_eq!(row["missing_archive_discs"], json!([2]));
            }
        }
        let archives = r["archives"].as_array().unwrap();
        assert_eq!(archives.len(), 3);
        assert_eq!(
            archives.iter().filter(|a| a["proof"].is_object()).count(),
            2,
            "{r}"
        );
        assert!(
            archives
                .iter()
                .any(|a| a["path"].as_str().unwrap().ends_with("corrupt.zar")
                    && a["problem"].is_string())
        );
    }
    assert_eq!(fs::read(isos.join("exact.iso")).unwrap(), disc);
    assert_eq!(fs::read(dir.join("disc.zip")).unwrap(), zip);
    assert_eq!(fs::read(dir.join("corrupt.zar")).unwrap(), bad);
    assert_eq!(
        fs::read_dir(e.root.parent().unwrap().join("config/conversion-temp"))
            .unwrap()
            .count(),
        0
    );
    fs::write(dir.join("disc.zip"), vec![0; zip.len()]).unwrap();
    let (_, r) = call(&e.app, "GET", api, None).await;
    assert_eq!(r["candidates"], 0, "{r}");
}

#[tokio::test]
async fn audit_handles_empty_zero_filled_directories_but_rejects_bad_entries() {
    use rustybox::xbox::{xex, xiso};
    let e = env("audit_empty_folder");
    let mut image = xiso::build_simple_disc(&xex::build(0x11223344, 0x4D530805, 1, 1));
    let root = 40 * 2048;
    let size = 32 * 2048 + 24;
    image[size..size + 4].copy_from_slice(&48u32.to_le_bytes());
    image[root + 2..root + 4].copy_from_slice(&7u16.to_le_bytes());
    image[root + 32..root + 36].copy_from_slice(&41u32.to_le_bytes());
    image[root + 36..root + 40].copy_from_slice(&2048u32.to_le_bytes());
    image[root + 40..root + 46].copy_from_slice(b"\x10\x04test");
    let dir = e.root.join("isos");
    let file = dir.join("empty.iso");
    let (lib_id, _) = lib(&e, "ISO", "iso", "isos", true).await;
    let api = "/api/library-audit";
    for (first, expected) in [(0, "no_archive"), (1, "error")] {
        image[41 * 2048] = first;
        fs::write(&file, &image).unwrap();
        let (_, v) = call(
            &e.app,
            "POST",
            &format!("/api/libraries/{lib_id}/scan"),
            None,
        )
        .await;
        wait_job(&e.app, v["job"].as_u64().unwrap()).await;
        settle(&e.app).await;
        let (_, v) = call(&e.app, "POST", api, Some(json!({"force":true}))).await;
        wait_job(&e.app, v["job"].as_u64().unwrap()).await;
        let (_, r) = call(&e.app, "GET", api, None).await;
        assert_eq!(r["isos"][0]["status"], expected, "{r}");
    }
}

#[test]
fn installer_metadata_keeps_the_execution_id_and_flags_it_for_review() {
    use rustybox::xbox::{meta, xex, xiso};
    let mut img = xiso::build_simple_disc(&xex::build(0x52623622, 0xffed2000, 1, 1));
    let root = 40 * 2048;
    let name = b"ExpansionInstaller.ini";
    img[32 * 2048 + 24..32 * 2048 + 28].copy_from_slice(&64u32.to_le_bytes());
    img[root + 2..root + 4].copy_from_slice(&7u16.to_le_bytes());
    img[root + 41] = name.len() as u8;
    img[root + 42..root + 42 + name.len()].copy_from_slice(name);
    let m = meta::read_iso(&img.as_slice()).unwrap();
    assert_eq!(m.title_id, "FFED2000");
    assert!(m.health.unwrap().contains("Expansion installer"));
}

// Run the application in a child so RomM configuration cannot leak into
// concurrent tests. Neither process has a mounted game library.
#[tokio::test]
async fn romm_api_index_and_transfer() {
    use rustybox::xbox::{xex, xiso};
    use std::io::{BufRead, BufReader, Write};
    if std::env::var_os("RB_TEST_ROMM_CHILD").is_none() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let xex = |d: u8| xex::build(0x11223300 + d as u32, 0x4D530805, d, 2);
        let zar = zar_fixture(&xex(1));
        let iso = xiso::build_simple_disc(&xex(2));
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        zip.start_file("second.iso", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&iso).unwrap();
        let zip = zip.finish().unwrap().into_inner();
        let mut rom = json!({"id":17,"platform_id":62,"name":"RomM title","summary":"From RomM",
            "metadatum":{"first_release_date":1370304000000_i64,"genres":["RPG"]},
            "path_cover_small":"/assets/romm/resources/roms/62/17/cover/small.png?ts=123",
            "path_cover_large":"/assets/romm/resources/roms/62/17/cover/big.png?ts=123",
            "full_path":"roms/xbox360/test","fs_size_bytes":123,"missing_from_fs":false,"files":[]});
        for (id, name, n) in [
            (71, "one.zar", zar.len()),
            (72, "two.zip", zip.len()),
            (73, "two.iso", iso.len()),
            (74, "missing.iso", iso.len()),
        ] {
            rom["files"].as_array_mut().unwrap().push(json!({"id":id,"rom_id":17,"file_size_bytes":n,
                "full_path":format!("roms/xbox360/test/{name}"),"missing_from_fs":false,"last_modified":"v1"}));
        }
        let server = std::thread::spawn(move || {
            let mut reads = 0;
            let mut full = vec![];
            let mut checks = 0;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let headers: Vec<_> = BufReader::new(&stream)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|h| !h.is_empty())
                    .collect();
                let path = headers[0].split_whitespace().nth(1).unwrap();
                if path == "/stop" {
                    break;
                }
                assert!(
                    headers
                        .iter()
                        .any(|h| h.eq_ignore_ascii_case("authorization: Bearer test-only"))
                );
                let mut status = "200 OK";
                let mut extra = String::new();
                let body = if path == "/api/platforms" {
                    br#"[{"id":62,"fs_slug":"xbox360"}]"#.to_vec()
                } else if path.starts_with("/api/roms?") {
                    json!({"items":[rom],"total":1}).to_string().into_bytes()
                } else if path == "/assets/romm/resources/roms/62/17/cover/big.png" {
                    let mut cursor = std::io::Cursor::new(Vec::new());
                    image::RgbaImage::from_pixel(7, 10, image::Rgba([220u8, 70, 20, 255]))
                        .write_to(&mut cursor, image::ImageFormat::Png)
                        .unwrap();
                    cursor.into_inner()
                } else if path == "/api/roms/17" {
                    checks += 1;
                    let mut reply = rom.clone();
                    if checks == 1 {
                        reply["files"][0]["last_modified"] = json!("v2");
                    }
                    reply.to_string().into_bytes()
                } else {
                    let number = path
                        .strip_prefix("/api/roms/17/content/download?file_ids=")
                        .unwrap();
                    if number == "74" {
                        write!(
                            stream,
                            "HTTP/1.1 404 Not Found
Connection: close
Content-Length: 0

"
                        )
                        .unwrap();
                        continue;
                    }
                    let data = match number {
                        "71" => &zar,
                        "72" => &zip,
                        "73" => &iso,
                        _ => panic!("{number}"),
                    };
                    if let Some(range) = headers
                        .iter()
                        .map(|h| h.to_ascii_lowercase())
                        .find(|h| h.starts_with("range: bytes="))
                    {
                        reads += 1;
                        let (a, b) = range[13..].split_once('-').unwrap();
                        let (a, b) = (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap());
                        status = "206 Partial Content";
                        extra = format!("Content-Range: bytes {a}-{b}/{}\r\n", data.len());
                        data[a..=b].to_vec()
                    } else {
                        full.push(number.to_owned());
                        data.clone()
                    }
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            }
            assert!(reads >= 3);
            assert_eq!(full, ["71", "72"]);
        });
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "romm_api_index_and_transfer", "--nocapture"])
            .env("RB_TEST_ROMM_CHILD", "1")
            .env("RUSTYBOX_ROMM_MODE", "api")
            .env("RUSTYBOX_ROMM_URL", &url)
            .env("RUSTYBOX_ROMM_TOKEN", "test-only")
            .env("RUSTYBOX_ROMM_ROOT", "/no/such/mount")
            .env_remove("RUSTYBOX_TEMP_DIR")
            .status()
            .unwrap();
        let _ = ureq::get(&format!("{url}/stop")).call();
        server.join().unwrap();
        assert!(status.success());
        return;
    }
    let e = env("romm_only");
    let (_, v) = call(
        &e.app,
        "POST",
        "/api/romm/archives?quick=true",
        Some(json!({})),
    )
    .await;
    let job = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(job["job"]["status"], "done", "{job}");
    let (_, v) = call(&e.app, "GET", "/api/romm", None).await;
    assert_eq!(v["indexed"], 2, "{v}");
    assert_eq!(v["unavailable"], 1, "{v}");
    assert_eq!(v["unavailable_paths"], json!(["test/missing.iso"]));

    let (_, v) = call(&e.app, "POST", "/api/romm/archives", Some(json!({}))).await;
    let job = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(job["job"]["status"], "done", "{job}");
    let (_, v) = call(&e.app, "POST", "/api/romm/refresh", Some(json!({}))).await;
    assert_eq!(v["indexed"], 3, "{v}");
    assert_eq!(v["unavailable_paths"], json!(["test/missing.iso"]));
    let (_, v) = call(&e.app, "GET", "/api/games?q=RomM", None).await;
    assert_eq!(v["total"], 1, "{v}");
    let info = &v["games"][0]["info"];
    assert_eq!(info["summary"], "From RomM");
    assert_eq!(info["release"], 1370304000);
    assert_eq!(info["cover"], "17");
    assert_eq!(info["url"], "/rom/17?tab=media&subtab=walkthrough");
    let server_root = e.root.parent().unwrap().join("console");
    fs::create_dir_all(server_root.join("Hdd1")).unwrap();
    let server = rustybox::console::fake::start_with(
        &server_root,
        "xbox",
        "xbox",
        rustybox::console::fake::Quirks {
            xcrc: true,
            ..Default::default()
        },
    )
    .unwrap();
    let id = make_console(&e, server.addr.port()).await;
    let (_, v) = call(&e.app, "GET", &cons_url(id, "/inventory?library=0"), None).await;
    let mut req = json!({"layout":"titleid","items":[],"catalog_sources":{},"exact_source":true});
    for i in v["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] != "iso")
    {
        assert_eq!(i["name"], "RomM title");
        req["items"]
            .as_array_mut()
            .unwrap()
            .push(json!({"library_id":i["library_id"],"item_id":i["item_id"]}));
        req["catalog_sources"][i["item_id"].to_string()] = i["catalog_source"].clone();
    }
    assert_eq!(req["items"].as_array().unwrap().len(), 2, "{v}");
    let scratch = e.root.parent().unwrap().join("config/conversion-temp");
    let aurora = server_root.join("Hdd1/Aurora");
    let data = aurora.join("Data/GameData");
    fs::create_dir_all(&data).unwrap();
    fs::write(aurora.join("Aurora.xex"), b"test").unwrap();
    req["artwork"] = json!("missing");
    req["retain_god"] = json!(true);
    let mut first = req.clone();
    let removed = first["items"].as_array_mut().unwrap().pop().unwrap();
    first["catalog_sources"]
        .as_object_mut()
        .unwrap()
        .remove(&removed["item_id"].to_string());
    for (request, expected) in [(first, "failed"), (req, "done")] {
        let (s, v) = call(&e.app, "POST", &cons_url(id, "/send/start"), Some(request)).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let job = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
        assert_eq!(job["job"]["status"], expected, "{job}");
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
        if expected == "done" {
            let url = format!("/api/jobs/{}", v["job"]);
            let (_, pending) = call(&e.app, "GET", &format!("{url}/recovery"), None).await;
            assert_eq!(pending["covers"], 1, "{pending} {job}");
            assert_eq!(fs::read_dir(&data).unwrap().count(), 0);
            let folder = data.join("4D530805_0000000B");
            fs::create_dir(&folder).unwrap();
            let (status, retry) = call(&e.app, "POST", &format!("{url}/artwork"), None).await;
            assert_eq!(status, StatusCode::OK, "{retry}");
            let result = wait_job(&e.app, retry["job"].as_u64().unwrap()).await;
            assert_eq!(result["job"]["status"], "done", "{result}");
            let cover = fs::read(folder.join("GC4D530805.asset")).unwrap();
            assert_eq!(cover.len(), 2048 + 0xa0000);
            assert_eq!(&cover[..4], b"RXEA");
            let (status, _) = call(&e.app, "POST", &format!("{url}/artwork"), None).await;
            assert_ne!(status, StatusCode::OK);
            // A fresh, artwork-only job works even without pending transfer
            // recovery. The mock RomM server rejects extra game downloads.
            let art = cons_url(id, "/artwork");
            let (status, review) = call(&e.app, "GET", &art, None).await;
            assert_eq!(status, StatusCode::OK, "{review}");
            assert_eq!(review["games"].as_array().unwrap().len(), 1);
            assert_eq!(review["games"][0]["title_id"], "4D530805");
            assert_eq!(review["games"][0]["skip"], Value::Null);
            let request =
                json!({"revision":review["revision"],"mode":"missing","titles":["4D530805"]});
            for (key, value) in [
                ("revision", json!("stale")),
                ("mode", json!("off")),
                ("titles", json!([])),
                ("titles", json!(["4D530805", "4D530805"])),
                ("titles", json!(["../Game"])),
                ("rom", json!(32)),
            ] {
                let mut bad = request.clone();
                bad[key] = value;
                let (status, _) = call(&e.app, "POST", &art, Some(bad)).await;
                assert!(status.is_client_error(), "{key}");
            }
            let dest = folder.join("GC4D530805.asset");
            fs::write(&dest, b"custom").unwrap();
            for mode in ["missing", "replace"] {
                let mut req = request.clone();
                req["mode"] = json!(mode);
                let (status, start) = call(&e.app, "POST", &art, Some(req)).await;
                assert_eq!(status, StatusCode::OK, "{start}");
                let job = start["job"].as_u64().unwrap();
                let done = wait_job(&e.app, job).await;
                assert_eq!(done["job"]["status"], "done", "{done}");
                if mode == "missing" {
                    assert_eq!(fs::read(&dest).unwrap(), b"custom");
                } else {
                    assert_eq!(fs::read(&dest).unwrap(), cover);
                    assert_eq!(
                        fs::read(folder.join(format!("rb4D530805-{job:x}.bak"))).unwrap(),
                        b"custom"
                    );
                }
            }
            assert_eq!(server.actions.load(std::sync::atomic::Ordering::SeqCst), 0);
            assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
        }
        if expected == "failed" {
            assert!(!server_root.join("Hdd1/Games/4D530805").exists());
        }
    }
    let (_, games) = call(&e.app, "GET", &cons_url(id, "/games"), None).await;
    assert_eq!(
        games["games"][0]["packages"].as_array().unwrap().len(),
        2,
        "{games}"
    );
}

#[tokio::test]
async fn restart_reviews_all_unfinished_without_replaying_dashboard_action() {
    let e = env("restart_batch");
    let base = e.root.parent().unwrap().to_owned();
    let root = base.join("console");
    let titles = ["4D530805", "4D530806", "4D530807"];
    for tid in titles {
        write_god(
            &e.root.join("god"),
            u32::from_str_radix(tid, 16).unwrap(),
            tid,
            1,
            &[1000],
        );
    }
    for tid in &titles[1..] {
        let h = root.join(format!("Hdd1/Games/{tid}/00007000/ABCDEF01"));
        fs::create_dir_all(h.parent().unwrap()).unwrap();
        fs::write(h, b"blocked").unwrap();
    }
    let server = rustybox::console::fake::start(&root, "xbox", "xbox").unwrap();
    let id = make_console(&e, server.addr.port()).await;
    let (lib, _) = lib(&e, "Games", "god", "god", false).await;
    call(&e.app, "POST", &format!("/api/libraries/{lib}/scan"), None).await;
    settle(&e.app).await;
    let (_, inventory) = call(&e.app, "GET", &cons_url(id, "/inventory?library=0"), None).await;
    let items: Vec<_> = inventory["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| json!({"library_id":lib,"item_id":i["item_id"]}))
        .collect();
    let (_, start) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/start"),
        Some(json!({"items":items,"after_copy":"reboot"})),
    )
    .await;
    let job = start["job"].as_u64().unwrap();
    let end = wait_job(&e.app, job).await;
    assert_eq!(end["job"]["status"], "failed", "{end}");
    drop(e.app);
    // Recreate an abrupt shutdown after the last persisted per-item checkpoint.
    let db = rusqlite::Connection::open(base.join("config/rustybox.db")).unwrap();
    db.execute(
        "UPDATE job_history SET status='running',finished=NULL WHERE id=?1",
        [job as i64],
    )
    .unwrap();
    drop(db);
    let app = web::router(
        web::build_state(Config {
            config_dir: base.join("config"),
            roots: vec![e.root],
            abgx360: None,
            dotenv: Default::default(),
            igdb_urls: None,
            mock: false,
            auth: None,
        })
        .unwrap(),
    );
    for tid in &titles[1..] {
        fs::remove_file(root.join(format!("Hdd1/Games/{tid}/00007000/ABCDEF01"))).unwrap();
    }
    let url = format!("/api/jobs/{job}/retry/all");
    let (_, plan) = call(&app, "POST", &format!("{url}/plan"), None).await;
    assert_eq!(plan["entries"].as_array().unwrap().len(), 2, "{plan}");
    assert!(
        plan["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["title_id"] != titles[0])
    );
    let (_, retry) = call(&app, "POST", &format!("{url}/start"), None).await;
    let end = wait_job(&app, retry["job"].as_u64().unwrap()).await;
    assert_eq!(end["job"]["status"], "done", "{end}");
    assert_eq!(server.actions.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn xex_import_reviews_extracted_disc_and_keeps_original_and_existing_outputs() {
    let e = env("xex_import");
    let root = e.root.join("xbox");
    let dir = root.join("Hdd1/Games/Test");
    fs::create_dir_all(dir.join("Media")).unwrap();
    let xex = rustybox::xbox::xex::build(1, 0x4d53_0805, 1, 1);
    fs::write(dir.join("default.xex"), &xex).unwrap();
    fs::write(dir.join("Media/test.bin"), [3; 16384]).unwrap();
    let srv = rustybox::console::fake::start(&root, "xbox", "xbox").unwrap();
    let id = make_console(&e, srv.addr.port()).await;
    let plan = cons_url(id, "/xex/plan");
    let start = cons_url(id, "/xex/start");
    let (lib_id, pid) = lib(&e, "GOD", "god", "god", true).await;
    let (_, iso) = lib(&e, "ISO", "iso", "isos", true).await;
    let (_, readonly) = lib(&e, "Read only", "iso", "extra", false).await;
    let request = |pid| json!({"path_id":pid,"source":"/Hdd1/Games/Test"});
    assert!(
        !call(&e.app, "POST", &plan, Some(request(readonly)))
            .await
            .0
            .is_success()
    );
    assert!(
        !call(&e.app, "POST", &start, Some(request(pid)))
            .await
            .0
            .is_success()
    );
    let mut unsafe_req = request(pid);
    unsafe_req["source"] = json!("/Hdd1/Games/../Test");
    assert!(
        !call(&e.app, "POST", &plan, Some(unsafe_req))
            .await
            .0
            .is_success()
    );
    for dest in [pid, iso] {
        let mut body = request(dest);
        let (code, review) = call(&e.app, "POST", &plan, Some(body.clone())).await;
        assert_eq!(code, StatusCode::OK, "{review}");
        assert_eq!(review["files"], 2);
        assert_eq!(review["title_id"], "4D530805");
        let output = PathBuf::from(review["output"].as_str().unwrap());
        assert!(!output.exists());
        body["reviewed"] = review;
        let (code, j) = call(&e.app, "POST", &start, Some(body)).await;
        assert_eq!(code, StatusCode::OK, "{j}");
        let job = wait_job(&e.app, j["job"].as_u64().unwrap()).await;
        assert_eq!(job["job"]["status"], "done", "{job}");
        assert!(output.exists());
        assert!(
            !call(&e.app, "POST", &plan, Some(request(dest)))
                .await
                .0
                .is_success()
        );
    }
    let (_, items) = call(
        &e.app,
        "GET",
        &format!("/api/libraries/{lib_id}/items"),
        None,
    )
    .await;
    assert!(items.to_string().contains("4D530805"), "{items}");
    // Use the ordinary, separately reviewed Send flow to reinstall the indexed GOD.
    let send = json!({"items":[{"library_id":lib_id,"item_id":items["items"][0]["id"]}],
        "checksum_readback":true,"layout":"titleid","replace":false,"after_copy":"none"});
    let (_, preview) = call(
        &e.app,
        "POST",
        &cons_url(id, "/send/plan"),
        Some(send.clone()),
    )
    .await;
    assert_eq!(preview["ok"], true, "{preview}");
    let (code, started) = call(&e.app, "POST", &cons_url(id, "/send/start"), Some(send)).await;
    assert_eq!(code, StatusCode::OK, "{started}");
    let finished = wait_job(&e.app, started["job"].as_u64().unwrap()).await;
    assert_eq!(finished["job"]["status"], "done", "{finished}");
    let dest = preview["entries"][0]["output"]
        .as_str()
        .unwrap()
        .trim_start_matches('/');
    assert!(root.join(dest).join("00007000").is_dir());
    assert_eq!(fs::read(dir.join("default.xex")).unwrap(), xex);
    assert_eq!(
        fs::read(dir.join("Media/test.bin")).unwrap(),
        vec![3; 16384]
    );
}
