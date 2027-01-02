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
    let base =
        std::env::temp_dir().join(format!("rustybox_emulators_{name}_{}", std::process::id()));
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

async fn execute(app: &Router, body: Value) -> Value {
    let (status, start) = call(app, "POST", "/api/homebrew", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{start}");
    wait_job(app, start["job"].as_u64().unwrap()).await
}
fn review(job: &Value) -> Value {
    assert_eq!(job["job"]["status"], "done", "{job}");
    job["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "homebrew_review")
        .unwrap()["data"]
        .clone()
}

#[tokio::test]
async fn review_emulator_and_copy_from_romm() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    // SAFETY: only test in a single-threaded runtime, before starting workers.
    unsafe {
        std::env::set_var(
            "RUSTYBOX_ROMM_URL",
            format!("http://{}", listener.local_addr().unwrap()),
        );
        std::env::set_var("RUSTYBOX_ROMM_TOKEN", "fixture");
        std::env::set_var("RUSTYBOX_ROMM_MODE", "api");
    }
    let bytes = zip_of(&[("Demo.nes", b"game bytes"), ("Manual.txt", b"ignore")]);
    let game = json!({"id":21,"name":"Demo","platform_id":9,"missing_from_fs":false,"files":[
      {"id":42,"rom_id":21,"category":"game","missing_from_fs":false,"full_path":"nes/Demo.zip","file_size_bytes":bytes.len()},
      {"id":43,"rom_id":21,"category":"game","missing_from_fs":true,"full_path":"nes/Missing.nes","file_size_bytes":27},
      {"id":44,"rom_id":21,"category":"game","missing_from_fs":false,"full_path":"nes/Other.xex","file_size_bytes":27}
    ]});
    let page = json!({"total":1,"items":[game]});
    let romm = Router::new()
        .route(
            "/api/platforms",
            get(|| async {
                axum::Json(json!([{"id":9,"name":"NES","rom_count":1},{"id":8,"name":"NES","missing_from_fs":true},{"id":7,"name":"Empty","rom_count":0},{"id":10,"name":"Xbox","slug":"xbox360"}]))
            }),
        )
        .route("/api/roms", get(move || async move { axum::Json(page) }))
        .route("/api/roms/21", get(move || async move { axum::Json(game) }))
        .route(
            "/api/roms/21/content/download",
            get(move || async move { bytes }),
        );
    tokio::spawn(async move { axum::serve(listener, romm).await.unwrap() });
    let e = env("romm");
    let dir = e.root.parent().unwrap().join("fakeconsole");
    rustybox::console::seed_mock(&dir).unwrap();
    let srv = rustybox::console::fake::start(&dir, "xbox", "xbox").unwrap();
    let app = &e.app;
    let (_, c) = call(
        app,
        "POST",
        "/api/consoles",
        Some(json!({"name":"Xbox","host":"127.0.0.1","port":srv.addr.port()})),
    )
    .await;
    let cid = &c["id"];
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/homebrew/import?category=Emulators&name=Demo.zip")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(zip_of(&[(
            "Release/default.xex",
            b"XEX2 mock application for testing",
        )])))
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo("127.0.0.1:1".parse::<SocketAddr>().unwrap()));
    let res = app.clone().oneshot(req).await.unwrap();
    let j: Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let imported = wait_job(app, j["job"].as_u64().unwrap()).await;
    assert_eq!(imported["job"]["status"], "done", "{imported}");
    let url = format!("/api/homebrew?console_id={cid}");
    let (_, cat) = call(app, "GET", &url, None).await;
    let entry = cat["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["title"] == "Demo")
        .unwrap();
    let mut package = json!({"console_id":cid,"action":"review","item":entry["id"]});
    let plan = review(&execute(app, package.clone()).await);
    let target = dir.join("Hdd1/Emulators/Demo");
    assert!(!target.exists());
    assert_eq!(plan["directories"].as_array().unwrap().len(), 3);
    package["action"] = json!("apply");
    package["revision"] = plan["revision"].clone();
    let installed = execute(app, package).await;
    assert_eq!(installed["job"]["status"], "done", "{installed}");
    assert!(target.join("default.xex").is_file());
    for name in ["Saves", "Screenshots", "Roms"] {
        assert!(target.join(name).is_dir());
    }
    fs::create_dir_all(dir.join("Hdd1/Emulators/Manual")).unwrap();
    execute(app, json!({"action":"scan","console_id":cid})).await;
    let (_, cat) = call(app, "GET", &url, None).await;
    assert_eq!(cat["emulators"], json!(["Demo", "Manual"]));
    let (_, platforms) = call(app, "GET", "/api/homebrew/romm", None).await;
    assert_eq!(
        platforms["platforms"],
        json!([{"id":9,"name":"NES","count":1}])
    );
    let (_, page) = call(app, "GET", "/api/homebrew/romm?platform=9&offset=0", None).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let download = &page["items"][0]["download"];
    let mut batch =
        json!({"console_id":cid,"action":"review","roms":{"folder":"Demo","files":[download]}});
    let rom = target.join("Roms/Demo - 42.nes");
    let plan = review(&execute(app, batch.clone()).await);
    assert!(!rom.exists());
    assert_eq!(plan["changes"][0]["action"], "Add");
    batch["action"] = json!("apply");
    batch["revision"] = plan["revision"].clone();
    fs::write(&rom, b"existing").unwrap();
    assert_eq!(execute(app, batch.clone()).await["job"]["status"], "failed");
    assert_eq!(fs::read(&rom).unwrap(), b"existing");
    fs::remove_file(&rom).unwrap();
    let copy = execute(app, batch.clone()).await;
    assert_eq!(copy["job"]["status"], "done", "{copy}");
    assert_eq!(fs::read(&rom).unwrap(), b"game bytes");
    fs::write(&rom, b"custom").unwrap();
    batch["action"] = json!("review");
    assert_eq!(
        review(&execute(app, batch.clone()).await)["changes"][0]["action"],
        "Preserve"
    );
    batch["roms"]["files"][0]["path"] = json!("nes/Forged.zip");
    assert_eq!(execute(app, batch).await["job"]["status"], "failed");
    assert_eq!(fs::read(&rom).unwrap(), b"custom");
    fs::remove_dir_all(e.root.parent().unwrap()).unwrap();
}
