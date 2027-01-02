use std::{fs, io::Write, net::SocketAddr, path::PathBuf};

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
    routing::get,
};
use http_body_util::BodyExt;
use rustybox::web::{self, Config};
use serde_json::{Value, json};
use tower::ServiceExt;

struct Env {
    app: Router,
    root: PathBuf,
}

fn env(name: &str) -> Env {
    let base = std::env::temp_dir().join(format!("rustybox_content_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("data/trainers")).unwrap();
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

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default();
        for (n, d) in files {
            z.start_file(*n, o).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap();
    }
    buf.into_inner()
}

/// A stand-in for db.arisen.studio. Its JSON has a byte-order mark, like the real one.
async fn fake_arisen() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let b = base.clone();
    let json_route = |body: String| {
        get(move || {
            let mut v = vec![0xEF, 0xBB, 0xBF];
            v.extend(body.clone().into_bytes());
            async move { v }
        })
    };
    let trainer_zip = zip_of(&[
        (
            "Trainer(RETROBYTE).xex",
            b"XEX2 mock trainer bytes for testing",
        ),
        ("readme.txt", b"hi"),
    ]);
    let patches = zip_of(&[(
        "4D530805 - Alan Wake.patch.toml",
        b"title_id = \"4D530805\"",
    )]);
    let app = Router::new()
        .route("/data/categories.json", json_route(r#"{"Categories":[{"Title":"Alan Wake","Id":"aw","Type":"game","Regions":["4D530805"]}]}"#.into()))
        .route("/data/xbox360/game-mods.json", json_route(format!(r#"{{"Library":[{{"Platform":"XBOX","CategoryId":"aw","Id":7,"Name":"Flashlight Mod","CreatedBy":"x","Version":"1","DownloadFiles":[{{"Name":"Flashlight","Url":"{b}/files/mod.zip","InstallPaths":["Hdd:\\Arisen Studio\\{{CATEGORYID}}\\{{NAME}}\\Flash.xex"]}}]}}]}}"#)))
        .route("/data/xbox360/homebrew.json", json_route(r#"{"Library":[]}"#.into()))
        .route("/data/xbox360/trainers.json", json_route(format!(r#"{{"Library":[{{"TitleId":"4D530805","Trainers":[{{"Name":"Trainer(RETROBYTE)","Type":"Aurora","Description":"Quick toggle","Url":"{b}/files/trainer.zip","InstallPaths":["{{AURORAPATH}}\\User\\Trainers\\4D530805\\Trainer(RETROBYTE)\\Trainer(RETROBYTE).xex"]}}]}},{{"TitleId":"41560817","Trainers":[{{"Name":"Evil","Url":"https://evil.example/x.zip","InstallPaths":["Hdd:\\x\\"]}}]}}]}}"#)))
        .route("/data/xbox360/game-cheats.json", json_route(r#"{"GameCheats":[{"Region":"4D530805","Game":"Alan Wake","Version":"1","Cheats":[{"Name":"God mode","Offsets":[]}]}]}"#.into()))
        .route("/data/game-saves.json", json_route(r#"{"GameSaves":[{"Platform":"PS3","Id":1,"CategoryId":"x","Name":"ps3 save","DownloadFiles":[]},{"Platform":"XBOX","Id":2,"CategoryId":"aw","Name":"Xbox save","Region":"4D530805","DownloadFiles":[]}]}"#.into()))
        .route("/data/xbox360/game-patches.zip", get(move || { let p = patches.clone(); async move { p } }))
        .route("/files/mod.zip", get(move || { let z = zip_of(&[("Flash.xex", b"flash"), ("../escape.txt", b"no")]); async move { z } }))
        .route("/files/trainer.zip", get(move || { let z = trainer_zip.clone(); async move { z } }));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    base
}

#[tokio::test]
async fn the_database_is_fetched_searched_and_installed_on_the_console() {
    let base = fake_arisen().await;
    // SAFETY: this is the only test in this binary, so nothing else reads the environment meanwhile.
    unsafe { std::env::set_var("RUSTYBOX_ARISEN_BASE", &base) };
    let e = env("db");
    let srv_root = e.root.parent().unwrap().join("fakeconsole");
    let _ = fs::remove_dir_all(&srv_root);
    rustybox::console::seed_mock(&srv_root).unwrap();
    let srv = rustybox::console::fake::start(&srv_root, "xbox", "xbox").unwrap();
    let (_, c) = call(
        &e.app,
        "POST",
        "/api/consoles",
        Some(json!({"name": "Xbox", "host": "127.0.0.1", "port": srv.addr.port()})),
    )
    .await;
    let cid = c["id"].as_u64().unwrap();

    // Nothing yet, then fetched.
    let (_, s) = call(&e.app, "GET", "/api/content/status", None).await;
    assert_eq!(s["fetched"], Value::Null);
    let (st, v) = call(&e.app, "POST", "/api/content/refresh", None).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let j = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(j["job"]["status"], "done", "{j}");
    let (_, s) = call(&e.app, "GET", "/api/content/status", None).await;
    assert_eq!(s["counts"]["mods"], 1);
    assert_eq!(s["counts"]["trainers"], 2);
    assert_eq!(s["counts"]["saves"], 1, "PS3 saves are left out: {s}");
    assert_eq!(s["counts"]["patches"], 1);
    assert_eq!(s["counts"]["cheats"], 1);

    // Search by name, game and title ID; the mod got its game from the category.
    let (_, l) = call(&e.app, "GET", "/api/content?kind=mods&q=alan", None).await;
    assert_eq!(l["total"], 1, "{l}");
    assert_eq!(l["items"][0]["title_id"], "4D530805");
    assert_eq!(l["items"][0]["game"], "Alan Wake");
    let (_, l) = call(&e.app, "GET", "/api/content?kind=trainers&q=41560817", None).await;
    assert_eq!(l["total"], 1);
    // "Only games I own": no library has any games yet.
    let (_, l) = call(&e.app, "GET", "/api/content?kind=trainers&owned=true", None).await;
    assert_eq!(l["total"], 0);
    let (st, _) = call(&e.app, "GET", "/api/content?kind=bogus", None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Install a trainer: the plan says where it goes; nothing is sent until Start.
    let (_, l) = call(
        &e.app,
        "GET",
        "/api/content?kind=trainers&q=retrobyte",
        None,
    )
    .await;
    let id = l["items"][0]["id"].as_str().unwrap().to_string();
    let body = json!({"console_id": cid, "id": id});
    let (st, p) = call(
        &e.app,
        "POST",
        "/api/content/install/plan",
        Some(body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p}");
    assert_eq!(p["plan"]["ok"], true);
    assert_eq!(
        p["plan"]["files"][0]["targets"][0],
        "/Hdd1/Aurora/User/Trainers/4D530805/Trainer(RETROBYTE)/Trainer(RETROBYTE).xex"
    );
    assert!(!srv_root.join("Hdd1/Aurora/User/Trainers/4D530805").exists());
    let (_, v) = call(&e.app, "POST", "/api/content/install/start", Some(body)).await;
    let j = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(j["job"]["status"], "done", "{j}");
    let installed = srv_root
        .join("Hdd1/Aurora/User/Trainers/4D530805/Trainer(RETROBYTE)/Trainer(RETROBYTE).xex");
    assert_eq!(
        fs::read(installed).unwrap(),
        b"XEX2 mock trainer bytes for testing"
    );

    // A mod with placeholders in its path; a zip entry trying to escape is dropped.
    let (_, l) = call(&e.app, "GET", "/api/content?kind=mods", None).await;
    let body = json!({"console_id": cid, "id": l["items"][0]["id"]});
    let (_, v) = call(&e.app, "POST", "/api/content/install/start", Some(body)).await;
    let j = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(j["job"]["status"], "done", "{j}");
    assert_eq!(
        fs::read(srv_root.join("Hdd1/Arisen Studio/aw/Flashlight Mod/Flash.xex")).unwrap(),
        b"flash"
    );
    assert!(
        !srv_root.join("Hdd1/Arisen Studio/aw/escape.txt").exists()
            && !srv_root.join("Hdd1/Arisen Studio/escape.txt").exists()
    );

    // The database can't send RustyBox to download from anywhere else.
    let (_, l) = call(&e.app, "GET", "/api/content?kind=trainers&q=evil", None).await;
    let (_, v) = call(
        &e.app,
        "POST",
        "/api/content/install/start",
        Some(json!({"console_id": cid, "id": l["items"][0]["id"]})),
    )
    .await;
    let j = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(j["job"]["status"], "failed", "{j}");
    assert!(
        j["job"]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Refusing to download"),
        "{j}"
    );
    // Cheats are data: nothing to install.
    let (_, l) = call(&e.app, "GET", "/api/content?kind=cheats", None).await;
    assert_eq!(l["items"][0]["cheats"][0], "God mode");
    let (st, _) = call(
        &e.app,
        "POST",
        "/api/content/install/plan",
        Some(json!({"console_id": cid, "id": l["items"][0]["id"]})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Keep a download in a library, then install from the library.
    let (_, lb) = call(&e.app, "POST", "/api/libraries", Some(json!({"name": "Trainers", "kind": "trainers", "paths": [{"path": e.root.join("trainers").to_string_lossy(), "label": "t", "writable": true}]}))).await;
    let lid = lb["id"].as_i64().unwrap();
    let (_, lib) = call(&e.app, "GET", &format!("/api/libraries/{lid}"), None).await;
    let pid = lib["paths"][0]["id"].as_i64().unwrap();
    let (_, l) = call(
        &e.app,
        "GET",
        "/api/content?kind=trainers&q=retrobyte",
        None,
    )
    .await;
    let (_, v) = call(
        &e.app,
        "POST",
        "/api/content/download",
        Some(json!({"id": l["items"][0]["id"], "library_id": lid, "path_id": pid})),
    )
    .await;
    let j = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(j["job"]["status"], "done", "{j}");
    assert!(
        e.root
            .join("trainers/4D530805/Trainer(RETROBYTE)/trainer.zip")
            .is_file()
    );
    let (_, items) = call(&e.app, "GET", &format!("/api/libraries/{lid}/items"), None).await;
    let it = items["items"][0].clone();
    // Discover a second copy using the same versioned mirror layout as the live library.
    use sha2::{Digest, Sha256};
    let url = l["items"][0]["files"][0]["url"].as_str().unwrap();
    let hash: String = Sha256::digest(url.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mirrored = e
        .root
        .join("trainers/4D530805/Trainer(RETROBYTE)/unversioned")
        .join(&hash[..12]);
    fs::create_dir_all(&mirrored).unwrap();
    fs::copy(
        e.root
            .join("trainers/4D530805/Trainer(RETROBYTE)/trainer.zip"),
        mirrored.join("trainer.zip"),
    )
    .unwrap();
    for tid in ["4D530805", "41560817"] {
        let path = e
            .root
            .join("trainers/WBs360StudioTui/LocalTrainers")
            .join(tid);
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("Trainer(RETROBYTE).xex"),
            b"XEX2 mock trainer loose for testing",
        )
        .unwrap();
    }
    // Only the right mod category, version and URL may match.
    let mods = e.root.join("mods");
    let hash = sha2::Sha256::digest(format!("{base}/files/mod.zip"))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    for (category, version, url) in [
        ("aw", "1", &hash[..12]),
        ("aw", "2", &hash[..12]),
        ("aw", "1", "111111111111"),
        ("gta5", "1", &hash[..12]),
    ] {
        let dir = mods
            .join(category)
            .join("Flashlight Mod")
            .join(version)
            .join(url);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("mod.zip"),
            zip_of(&[("flash.xex", b"XEX2 local mod fixture for testing")]),
        )
        .unwrap();
    }
    let (st, _) = call(
        &e.app,
        "POST",
        "/api/libraries",
        Some(json!({"name":"Mods","kind":"mods","paths":[{"path":mods,"writable":false}]})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (_, res) = call(&e.app, "POST", "/api/content/check", Some(json!({}))).await;
    assert_eq!(
        wait_job(&e.app, res["job"].as_u64().unwrap()).await["job"]["status"],
        "done"
    );
    let (_, found) = call(
        &e.app,
        "GET",
        "/api/content?kind=mods&downloaded=true",
        None,
    )
    .await;
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["items"][0]["copies"][0].as_array().unwrap().len(), 1);
    let (_, list) = call(
        &e.app,
        "GET",
        "/api/content?kind=trainers&downloaded=true",
        None,
    )
    .await;
    assert_eq!(list["total"], 1, "{list}");
    let row = &list["items"][0];
    assert_eq!(row["mode"], "Aurora");
    assert_eq!(row["description"], "Quick toggle");
    assert_eq!(
        call(&e.app, "GET", "/api/content?kind=trainers&q=toggle", None)
            .await
            .1["total"],
        1
    );
    let (_, cached) = call(&e.app, "POST", "/api/content/check", Some(json!({}))).await;
    assert!(cached["checked"].as_u64().is_some(), "{cached}");
    let copies = row["copies"][0].as_array().unwrap();
    assert!(
        copies
            .iter()
            .all(|c| c["sha256"].as_str().is_some_and(|s| s.len() == 64))
    );
    assert_eq!(copies.len(), 3, "{copies:?}");
    let (_, status) = call(&e.app, "GET", "/api/content/status", None).await;
    let health = &status["health"];
    assert_eq!(health["paths"], 4, "{status}");
    assert_eq!(health["affected"], 0);
    assert_eq!(health["warnings"], 0);
    assert!(health["checks"].as_u64().unwrap() >= 4);
    assert!(
        copies[0]["relpath"]
            .as_str()
            .unwrap()
            .contains("unversioned")
    );
    let (_, missing) = call(
        &e.app,
        "GET",
        "/api/content?kind=trainers&downloaded=false",
        None,
    )
    .await;
    assert_eq!(missing["total"], 1);
    let (_, second) = call(
        &e.app,
        "POST",
        "/api/consoles",
        Some(
            json!({"name":"Alias","host":"127.0.0.1","port":srv.addr.port(),"aurora_path":"Game"}),
        ),
    )
    .await;
    let mut req = json!({"console_id":second["id"],"id":row["id"],"copies":[copies[0]["key"]]});
    let (status, plan) = call(
        &e.app,
        "POST",
        "/api/content/install/plan",
        Some(req.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(
        plan["plan"]["files"][0]["targets"][0],
        "/Game/User/Trainers/4D530805/Trainer(RETROBYTE)/Trainer(RETROBYTE).xex"
    );
    let dest =
        srv_root.join("Game/User/Trainers/4D530805/Trainer(RETROBYTE)/Trainer(RETROBYTE).xex");
    fs::create_dir_all(srv_root.join("Game")).unwrap();
    let (_, start) = call(
        &e.app,
        "POST",
        "/api/content/install/start",
        Some(req.clone()),
    )
    .await;
    let fail = wait_job(&e.app, start["job"].as_u64().unwrap()).await;
    assert_eq!(fail["job"]["status"], "failed", "{fail}");
    assert!(!dest.exists());
    fs::write(srv_root.join("Game/Aurora.xex"), b"aurora").unwrap();
    let (_, start) = call(
        &e.app,
        "POST",
        "/api/content/install/start",
        Some(req.clone()),
    )
    .await;
    let result = wait_job(&e.app, start["job"].as_u64().unwrap()).await;
    assert_eq!(result["job"]["status"], "done", "{result}");
    assert!(result.to_string().contains("Used indexed file"));
    assert_eq!(
        fs::read(&dest).unwrap(),
        b"XEX2 mock trainer bytes for testing"
    );
    let alias = second["id"].as_u64().unwrap();
    let trainers = format!("/api/content?kind=trainers&console_id={alias}&xbox=installed");
    let (_, installed) = call(&e.app, "GET", &trainers, None).await;
    assert_eq!(installed["total"], 1, "{installed}");
    assert_eq!(installed["inventory"]["scanned"], 0);
    let manual = srv_root.join("Hdd1/Trainers/4d530805");
    fs::create_dir_all(&manual).unwrap();
    let loose = manual.join("trainer(retrobyte).XEX");
    fs::rename(&dest, &loose).unwrap();
    fs::write(manual.join("unknown.xex"), b"other").unwrap();
    let scan = || async {
        let (_, j) = call(
            &e.app,
            "POST",
            "/api/content/xbox/scan",
            Some(json!({"console_id":alias})),
        )
        .await;
        wait_job(&e.app, j["job"].as_u64().unwrap()).await
    };
    let mod_file = srv_root.join("Hdd1/Arisen Studio/aw/Flashlight Mod/Flash.xex");
    let marker = mod_file.with_file_name("version.txt");
    fs::write(&marker, "v0.9").unwrap();
    let updates = format!("/api/content?kind=mods&console_id={alias}&xbox=update&downloaded=true");
    let j = scan().await;
    assert_eq!(j["job"]["status"], "done", "{j}");
    let (_, older) = call(&e.app, "GET", &updates, None).await;
    assert_eq!(older["total"], 1, "{older}");
    assert_eq!(older["items"][0]["xbox"]["version"], "0.9");
    assert_eq!(older["items"][0]["xbox"]["offered"], "1");
    assert_eq!(older["items"][0]["xbox"]["installed"], true);
    fs::write(&marker, "1.1").unwrap();
    let (_, manuals) = call(&e.app, "GET", &trainers, None).await;
    assert_eq!(manuals["total"], 1, "{manuals}");
    assert_eq!(
        manuals["items"][0]["xbox"]["paths"][0],
        "/Hdd1/Trainers/4d530805/trainer(retrobyte).XEX"
    );
    assert_eq!(manuals["updates"], 0);
    assert_eq!(manuals["items"][0]["downloaded"], true);
    assert!(manuals["inventory"]["unmatched"].as_u64().unwrap() >= 1);
    assert_eq!(
        fs::read(&loose).unwrap(),
        b"XEX2 mock trainer bytes for testing"
    );
    // A failed rescan must not turn a cached manual install into a missing one.
    fs::rename(
        srv_root.join("Game/Aurora.xex"),
        srv_root.join("Game/Inactive"),
    )
    .unwrap();
    assert_eq!(scan().await["job"]["status"], "failed");
    assert_eq!(call(&e.app, "GET", &trainers, None).await.1["total"], 1);
    fs::rename(
        srv_root.join("Game/Inactive"),
        srv_root.join("Game/Aurora.xex"),
    )
    .unwrap();
    fs::copy(&loose, &dest).unwrap();
    assert_eq!(scan().await["job"]["status"], "done");
    assert_eq!(call(&e.app, "GET", &trainers, None).await.1["total"], 0);
    assert_eq!(call(&e.app, "GET", &updates, None).await.1["total"], 0);
    // An older marker must not replace a confirmed catalog install version.
    fs::write(&marker, "0.9").unwrap();
    let (_, install) = call(
        &e.app,
        "POST",
        "/api/content/install/start",
        Some(json!({"console_id":alias,"id":older["items"][0]["id"]})),
    )
    .await;
    let done = wait_job(&e.app, install["job"].as_u64().unwrap()).await;
    assert_eq!(done["job"]["status"], "done", "{done}");
    assert_eq!(scan().await["job"]["status"], "done");
    assert_eq!(call(&e.app, "GET", &updates, None).await.1["total"], 0);
    fs::remove_file(&marker).unwrap();
    fs::write(&mod_file, b"other").unwrap(); // Same length, different contents.
    let (_, review) = call(
        &e.app,
        "GET",
        &trainers.replace("installed", "review"),
        None,
    )
    .await;
    assert_eq!(review["items"][0]["xbox"]["review"], true);
    assert_eq!(
        review["items"][0]["xbox"]["paths"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    fs::remove_file(&loose).unwrap();
    fs::remove_file(&dest).unwrap();
    assert_eq!(scan().await["job"]["status"], "done");
    let (_, changed) = call(
        &e.app,
        "GET",
        &updates.replace("update&", "installed&"),
        None,
    )
    .await;
    assert_eq!(changed["items"][0]["xbox"]["version"], "", "{changed}");
    assert_eq!(changed["updates"], 0);
    let (_, absent) = call(
        &e.app,
        "GET",
        &trainers.replace("installed", "missing"),
        None,
    )
    .await;
    assert_eq!(absent["total"], 1, "{absent}");
    assert_eq!(absent["items"][0]["downloaded"], true);
    // The other console has a distinct snapshot.
    let (_, separate) = call(
        &e.app,
        "GET",
        &format!("/api/content?kind=trainers&console_id={cid}"),
        None,
    )
    .await;
    assert_eq!(separate["inventory"]["scanned"], 0);
    req["copies"] = json!(["wrong-key"]);
    assert_eq!(
        call(&e.app, "POST", "/api/content/install/start", Some(req))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    // Local file: the plan suggests the Aurora trainers folder from its place in the library.
    let local = json!({"console_id": cid, "local": {"library_id": lid, "item_id": it["id"]}});
    let (st, p) = call(&e.app, "POST", "/api/content/install/plan", Some(local)).await;
    assert_eq!(st, StatusCode::OK, "{p}");
    assert!(
        p["dest"]
            .as_str()
            .unwrap()
            .contains("User/Trainers/4D530805"),
        "{p}"
    );
    // And actually install from the library: the zip is unpacked into the suggested folder.
    let (_, v) = call(
        &e.app,
        "POST",
        "/api/content/install/start",
        Some(json!({"console_id": cid, "local": {"library_id": lid, "item_id": it["id"]}})),
    )
    .await;
    let j = wait_job(&e.app, v["job"].as_u64().unwrap()).await;
    assert_eq!(j["job"]["status"], "done", "{j}");
    let dir = srv_root
        .join("Hdd1/Aurora/User/Trainers/4D530805")
        .join(p["dest"].as_str().unwrap().rsplit('/').next().unwrap());
    assert_eq!(
        fs::read(dir.join("Trainer(RETROBYTE).xex")).unwrap(),
        b"XEX2 mock trainer bytes for testing"
    );
    assert!(dir.join("readme.txt").is_file());
    // A damaged mirror must stay visible without hiding a usable second copy.
    fs::write(mirrored.join("trainer.zip"), b"not a zip").unwrap();
    let (_, res) = call(&e.app, "POST", "/api/content/scan", Some(json!({}))).await;
    assert_eq!(
        wait_job(&e.app, res["job"].as_u64().unwrap()).await["job"]["status"],
        "done"
    );
    let (_, review) = call(
        &e.app,
        "GET",
        "/api/content?kind=trainers&issues=true",
        None,
    )
    .await;
    assert_eq!(review["total"], 1);
    assert_eq!(review["items"][0]["downloaded"], true);
    let invalid = review["items"][0]["copies"][0]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| !c["problem"].is_null())
        .unwrap();
    assert!(invalid["sha256"].is_null());
    assert_eq!(
        call(
            &e.app,
            "POST",
            "/api/content/install/plan",
            Some(json!({"console_id":cid,"id":row["id"],"copies":[invalid["key"]]}))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let mut delete = json!({"id":row["id"],"key":invalid["key"]});
    let (status, preview) = call(&e.app, "POST", "/api/content/delete", Some(delete.clone())).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert!(mirrored.join("trainer.zip").is_file());
    delete["reviewed"] = json!("stale");
    assert_eq!(
        call(&e.app, "POST", "/api/content/delete", Some(delete.clone()))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert!(mirrored.join("trainer.zip").is_file());
    delete["reviewed"] = preview["reviewed"].clone();
    let (_, r) = call(&e.app, "POST", "/api/content/delete", Some(delete)).await;
    assert_eq!(
        wait_job(&e.app, r["job"].as_u64().unwrap()).await["job"]["status"],
        "done"
    );
    assert!(!mirrored.join("trainer.zip").exists());
    assert!(
        e.root
            .join("trainers/4D530805/Trainer(RETROBYTE)/trainer.zip")
            .is_file()
    );
    assert_eq!(
        call(
            &e.app,
            "POST",
            "/api/content/delete",
            Some(
                json!({"id":found["items"][0]["id"],"key":found["items"][0]["copies"][0][0]["key"]})
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}
