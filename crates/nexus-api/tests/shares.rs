//! Share links end to end, against a stand-in Send service on this computer
//! that keeps what it receives, so the test can decrypt it like a recipient.

use axum::Router;
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::connect_info::MockConnectInfo;
use axum::extract::{Path, State};
use axum::http::{Method, Request, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{any, get, post};
use axum::Json;
use http_body_util::BodyExt;
use nexus_api::net::NetRuntime;
use nexus_api::share;
use nexus_api::{AppState, NodeInfo};
use nexus_common::events::EventBus;
use nexus_database::Database;
use nexus_devices::NodeIdentity;
use nexus_indexer::Indexer;
use nexus_network::{P2pConfig, P2pNode};
use nexus_storage::StorageManager;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

// ---------------------------------------------------------------------------
// A stand-in Send service

#[derive(Default, Clone)]
struct Stored {
    meta: String,
    auth: String,
    dlimit: u64,
    data: Vec<u8>,
}

#[derive(Clone)]
struct Mock {
    base: String,
    files: Arc<Mutex<HashMap<String, Stored>>>,
}

const OWNER: &str = "owner-token";

async fn mock_ws(State(m): State<Mock>, ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(move |sock| mock_upload(m, sock))
}

async fn mock_upload(m: Mock, mut sock: WebSocket) {
    let Some(Ok(Message::Text(hello))) = sock.recv().await else { return };
    let hello: Value = serde_json::from_str(&hello).unwrap();
    let id = format!("f{}", m.files.lock().unwrap().len() + 1);
    let reply = json!({ "url": format!("{}/download/{id}/", m.base), "ownerToken": OWNER, "id": id });
    sock.send(Message::Text(reply.to_string().into())).await.unwrap();
    let mut data = Vec::new();
    while let Some(Ok(msg)) = sock.recv().await {
        if let Message::Binary(b) = msg {
            if b.len() == 1 && b[0] == 0 {
                break;
            }
            data.extend_from_slice(&b);
        }
    }
    let stored = Stored {
        meta: hello["fileMetadata"].as_str().unwrap().to_string(),
        auth: hello["authorization"].as_str().unwrap().trim_start_matches("send-v1 ").to_string(),
        dlimit: hello["dlimit"].as_u64().unwrap(),
        data,
    };
    m.files.lock().unwrap().insert(id, stored);
    sock.send(Message::Text(r#"{"ok":true}"#.into())).await.unwrap();
}

fn owned(m: &Mock, id: &str, body: &Value) -> Option<Stored> {
    (body["owner_token"] == OWNER).then(|| m.files.lock().unwrap().get(id).cloned()).flatten()
}

async fn mock_owner(State(m): State<Mock>, Path((what, id)): Path<(String, String)>, Json(body): Json<Value>) -> axum::response::Response {
    let Some(file) = owned(&m, &id, &body) else { return StatusCode::NOT_FOUND.into_response() };
    match what.as_str() {
        "info" => Json(json!({ "dlimit": file.dlimit, "dtotal": 0, "ttl": 3_000_000 })).into_response(),
        "delete" => {
            m.files.lock().unwrap().remove(&id);
            StatusCode::OK.into_response()
        }
        "password" => {
            m.files.lock().unwrap().get_mut(&id).unwrap().auth = body["auth"].as_str().unwrap().to_string();
            StatusCode::OK.into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn mock_send() -> Mock {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let m = Mock { base: format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port()), files: Default::default() };
    let app = Router::new()
        .route(
            "/config",
            get(|| async {
                Json(json!({ "LIMITS": { "MAX_FILE_SIZE": 1_000_000, "MAX_DOWNLOADS": 20, "MAX_EXPIRE_SECONDS": 86400 } }))
            }),
        )
        .route("/api/ws", any(mock_ws))
        .route("/api/{what}/{id}", post(mock_owner))
        .with_state(m.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    m
}

// ---------------------------------------------------------------------------
// The node

struct Harness {
    app: Router,
    state: nexus_api::SharedState,
    data: tempfile::TempDir,
    storage: tempfile::TempDir,
}

async fn harness() -> Harness {
    harness_with(P2pConfig::loopback()).await
}

async fn harness_with(config: P2pConfig) -> Harness {
    let data = tempfile::tempdir().unwrap();
    let storage = tempfile::tempdir().unwrap();
    let db = Database::open_in_memory().await.unwrap();
    let device = db.ensure_local_device("test-node", "windows").await.unwrap();
    let events = EventBus::default();
    let indexer = Indexer::new(db.clone(), events.clone(), vec![data.path().to_path_buf()]);
    let identity = Arc::new(NodeIdentity::generate());
    let p2p = Arc::new(P2pNode::start(identity.secret_bytes(), config).await.unwrap());
    let state = Arc::new(AppState::new(
        db.clone(),
        StorageManager::new(db.clone(), device.id.clone(), vec![data.path().to_path_buf()]),
        indexer,
        events,
        blake3::hash(b"test-local-token"),
        NodeInfo { device_id: device.id, version: "test", hostname: "test".into() },
        data.path().to_path_buf(),
        identity,
        NetRuntime::new(p2p, true),
    ));
    nexus_api::p2p::spawn_server(state.clone(), nexus_api::router(state.clone(), None));
    let app = nexus_api::router(state.clone(), None).layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 50000))));
    Harness { app, state, data, storage }
}

async fn call(app: &Router, method: Method, uri: &str, token: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri).header(header::HOST, "127.0.0.1:47100");
    if let Some(t) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let req = match body {
        Some(b) => req.header(header::CONTENT_TYPE, "application/json").body(Body::from(b.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn login(app: &Router, username: &str, password: &str) -> String {
    let (s, v) = call(app, Method::POST, "/api/v1/auth/login", None, Some(json!({ "username": username, "password": password }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    v["token"].as_str().unwrap().to_string()
}

async fn wait_for(app: &Router, token: &str, id: &str) -> Value {
    for _ in 0..200 {
        let (_, list) = call(app, Method::GET, "/api/v1/shares", Some(token), None).await;
        let link = list.as_array().unwrap().iter().find(|l| l["id"] == id).cloned().unwrap();
        if link["status"] != "uploading" {
            return link;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the upload did not finish");
}

async fn item(app: &Router, token: &str, root: &str, path: &str, name: &str) -> String {
    let (_, v) = call(app, Method::GET, &format!("/api/v1/files?root_id={root}&path={path}"), Some(token), None).await;
    v["items"].as_array().unwrap().iter().find(|i| i["filename"] == name).unwrap()["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn links_are_encrypted_and_can_be_taken_down() {
    let send = mock_send().await;
    let h = harness().await;
    let app = &h.app;

    let content: Vec<u8> = (0..(share::CHUNK * 2 + 777)).map(|i| (i % 253) as u8).collect();
    std::fs::write(h.storage.path().join("report.bin"), &content).unwrap();
    std::fs::write(h.storage.path().join("empty.txt"), b"").unwrap();
    std::fs::create_dir(h.storage.path().join("pics")).unwrap();
    std::fs::write(h.storage.path().join("pics").join("a.txt"), b"first picture").unwrap();
    std::fs::create_dir(h.storage.path().join("pics").join("more")).unwrap();
    std::fs::write(h.storage.path().join("pics").join("more").join("b.jpg"), [0xFF, 0xD8, 0xFF]).unwrap();

    let (s, _) = call(app, Method::POST, "/api/v1/setup", None,
        Some(json!({ "node_name": "Desk", "username": "owner", "password": "correct horse" }))).await;
    assert_eq!(s, StatusCode::OK);
    let token = login(app, "owner", "correct horse").await;
    let t = token.as_str();
    let (s, v) = call(app, Method::POST, "/api/v1/storage/roots", Some(t), Some(json!({ "path": h.storage.path().to_string_lossy() }))).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let root = v["id"].as_str().unwrap().to_string();
    for _ in 0..100 {
        let (_, v) = call(app, Method::GET, &format!("/api/v1/storage/roots/{root}/stats"), Some(t), None).await;
        if v["scanning"] == false && v["scan"]["status"] == "idle" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let report = item(app, t, &root, "", "report.bin").await;
    let empty = item(app, t, &root, "", "empty.txt").await;
    let pics = item(app, t, &root, "", "pics").await;

    // Only Send services: an address that is not HTTPS is refused.
    let (s, _) = call(app, Method::PUT, "/api/v1/shares/services", Some(t), Some(json!({ "send_url": "http://example.com" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, v) = call(app, Method::PUT, "/api/v1/shares/services", Some(t), Some(json!({ "send_url": send.base }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["send"]["MAX_DOWNLOADS"], 20);

    // Requests that cannot work are refused before anything is uploaded.
    for body in [
        json!({ "file_id": report, "provider": "dropbox" }),
        json!({ "file_id": report, "provider": "tempsh", "password": "pw" }),
        json!({ "file_id": empty }),
    ] {
        let (s, v) = call(app, Method::POST, "/api/v1/shares", Some(t), Some(body)).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    }
    assert!(send.files.lock().unwrap().is_empty());

    // A file with a password.
    let (s, v) = call(app, Method::POST, "/api/v1/shares", Some(t),
        Some(json!({ "file_id": report, "provider": "send", "expires_secs": 3600, "downloads": 2, "password": "open sesame" }))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    assert_eq!(v["status"], "uploading");
    let link = wait_for(app, t, v["id"].as_str().unwrap()).await;
    assert_eq!(link["status"], "active", "{link}");
    assert!(link.get("owner_token").is_none() && link.get("remote_id").is_none(), "secrets stay on the node");
    let url = link["url"].as_str().unwrap();
    let (address, secret) = url.split_once('#').unwrap();
    assert!(address.starts_with(&send.base));
    let stored = send.files.lock().unwrap().get("f1").cloned().unwrap();
    assert_eq!(stored.dlimit, 2);
    // The service holds only encrypted data; the link's secret opens it.
    assert_ne!(&stored.data[..64], &content[..64]);
    assert_eq!(share::decrypt(secret, &stored.data).unwrap(), content);
    let meta = share::decrypt_metadata(secret, &share::b64_decode(&stored.meta)).unwrap();
    assert_eq!(meta["name"], "report.bin");
    assert_eq!(meta["size"], content.len());
    // With a password, downloading needs a key made from it, not the link alone.
    assert_eq!(stored.auth, share::b64(&share::password_auth_key("open sesame", url)));

    // A folder becomes one zip file.
    let (s, v) = call(app, Method::POST, "/api/v1/shares", Some(t), Some(json!({ "file_id": pics, "provider": "send" }))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let folder = wait_for(app, t, v["id"].as_str().unwrap()).await;
    assert_eq!(folder["status"], "active", "{folder}");
    assert_eq!(folder["name"], "pics.zip");
    let secret = folder["url"].as_str().unwrap().split_once('#').unwrap().1.to_string();
    let stored = send.files.lock().unwrap().get("f2").cloned().unwrap();
    let zip = share::decrypt(&secret, &stored.data).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    let mut a = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("pics/a.txt").unwrap(), &mut a).unwrap();
    assert_eq!(a, "first picture");
    assert!(archive.by_name("pics/more/b.jpg").is_ok());

    // Checking with the service.
    let (s, list) = call(app, Method::POST, "/api/v1/shares/refresh", Some(t), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 2);

    // Someone who may only look cannot make links or see them.
    let (s, _) = call(app, Method::POST, "/api/v1/users", Some(t),
        Some(json!({ "username": "guest", "password": "guest password", "role": "viewer" }))).await;
    assert_eq!(s, StatusCode::CREATED);
    let guest = login(app, "guest", "guest password").await;
    let (s, _) = call(app, Method::GET, "/api/v1/shares", Some(&guest), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = call(app, Method::POST, "/api/v1/shares", Some(&guest), Some(json!({ "file_id": report }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // An editor sees only their own links.
    let (s, _) = call(app, Method::POST, "/api/v1/users", Some(t),
        Some(json!({ "username": "editor", "password": "editor password", "role": "editor" }))).await;
    assert_eq!(s, StatusCode::CREATED);
    let editor = login(app, "editor", "editor password").await;
    let (_, list) = call(app, Method::GET, "/api/v1/shares", Some(&editor), None).await;
    assert_eq!(list, json!([]));
    let (s, _) = call(app, Method::DELETE, &format!("/api/v1/shares/{}", link["id"].as_str().unwrap()), Some(&editor), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(app, Method::PUT, "/api/v1/shares/services", Some(&editor), Some(json!({ "send_url": send.base }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Taking a link down deletes the file from the service.
    let (s, _) = call(app, Method::DELETE, &format!("/api/v1/shares/{}", link["id"].as_str().unwrap()), Some(t), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(!send.files.lock().unwrap().contains_key("f1"));
    let (_, list) = call(app, Method::GET, "/api/v1/shares", Some(t), None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
}

// ---------------------------------------------------------------------------
// Links from this PC

/// Sends one request the way the link page does and reads the answer: the
/// JSON header and whatever follows it.
async fn ask(conn: &nexus_network::Connection, body: Value) -> (Value, Vec<u8>) {
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let body = body.to_string();
    send.write_all(&(body.len() as u32).to_be_bytes()).await.unwrap();
    send.write_all(body.as_bytes()).await.unwrap();
    send.finish().unwrap();
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await.unwrap();
    let mut header = vec![0u8; u32::from_be_bytes(len) as usize];
    recv.read_exact(&mut header).await.unwrap();
    let rest = recv.read_to_end(64 * 1024 * 1024).await.unwrap();
    (serde_json::from_slice(&header).unwrap(), rest)
}

#[tokio::test]
async fn links_from_this_pc_are_served_by_the_node() {
    // Loopback only, with a relay of its own configured: such links carry
    // the relay's address, and relays are not turned off.
    let config = P2pConfig {
        relay: nexus_network::RelayChoice::Custom(vec!["https://127.0.0.1:9/".into()]),
        ..P2pConfig::loopback()
    };
    let h = harness_with(config).await;
    let app = &h.app;
    let content: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(h.storage.path().join("report.bin"), &content).unwrap();
    std::fs::create_dir(h.storage.path().join("pics")).unwrap();
    std::fs::write(h.storage.path().join("pics").join("a.txt"), b"first picture").unwrap();

    let (s, _) = call(app, Method::POST, "/api/v1/setup", None,
        Some(json!({ "node_name": "Desk", "username": "owner", "password": "correct horse" }))).await;
    assert_eq!(s, StatusCode::OK);
    let token = login(app, "owner", "correct horse").await;
    let t = token.as_str();
    let (s, v) = call(app, Method::POST, "/api/v1/storage/roots", Some(t), Some(json!({ "path": h.storage.path().to_string_lossy() }))).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let root = v["id"].as_str().unwrap().to_string();
    for _ in 0..100 {
        let (_, v) = call(app, Method::GET, &format!("/api/v1/storage/roots/{root}/stats"), Some(t), None).await;
        if v["scanning"] == false && v["scan"]["status"] == "idle" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let report = item(app, t, &root, "", "report.bin").await;
    let pics = item(app, t, &root, "", "pics").await;

    // The page links open: HTTPS only, and the default until one is set.
    let (_, v) = call(app, Method::GET, "/api/v1/shares/services", Some(t), None).await;
    assert_eq!(v["page_url"], nexus_api::links::DEFAULT_PAGE);
    assert!(v["pc_problem"].is_null(), "{v}");
    let (s, _) = call(app, Method::PUT, "/api/v1/shares/services", Some(t), Some(json!({ "page_url": "http://me.example/link" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, v) = call(app, Method::PUT, "/api/v1/shares/services", Some(t), Some(json!({ "page_url": "https://me.example/link" }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["page_url"], "https://me.example/link/");

    // temp.sh is gone.
    let (s, _) = call(app, Method::POST, "/api/v1/shares", Some(t), Some(json!({ "file_id": report, "provider": "tempsh" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // A file: the link works at once, and nothing is uploaded.
    let (s, link) = call(app, Method::POST, "/api/v1/shares", Some(t),
        Some(json!({ "file_id": report, "downloads": 2, "password": "open sesame" }))).await;
    assert_eq!(s, StatusCode::CREATED, "{link}");
    assert_eq!((link["status"].as_str(), link["provider"].as_str()), (Some("active"), Some("pc")));
    assert!(link.get("token_hash").is_none() && link.get("password_hash").is_none(), "secrets stay on the node");
    let url = link["url"].as_str().unwrap();
    let (page, fragment) = url.split_once('#').unwrap();
    assert_eq!(page, "https://me.example/link/");
    let parts: Vec<&str> = fragment.split('.').collect();
    assert_eq!(parts.len(), 5, "version, computer, link, token and relay: {fragment}");
    assert_eq!(parts[0], "1");
    assert_eq!(parts[1], nexus_network::key_string(&h.state.net.p2p.id()));
    assert_eq!(parts[2], link["id"].as_str().unwrap());
    assert_eq!(share::b64_decode(parts[4]), b"https://127.0.0.1:9/");
    let (id, secret) = (parts[2], parts[3]);

    // A browser connects with the link protocol.
    let browser = P2pNode::start([42u8; 32], P2pConfig::loopback()).await.unwrap();
    let conn = browser
        .connect_with(h.state.net.p2p.id(), &h.state.net.p2p.hints(), nexus_api::links::LINK_ALPN)
        .await
        .unwrap();

    let (v, _) = ask(&conn, json!({ "link": id, "token": "wrong", "op": "info" })).await;
    assert_eq!(v["error"], "not_found", "a wrong token learns nothing: {v}");
    let (v, _) = ask(&conn, json!({ "link": id, "token": secret, "op": "info" })).await;
    assert_eq!(v["error"], "password");
    assert!(v.get("name").is_none(), "the name stays hidden without the password");
    let (v, _) = ask(&conn, json!({ "link": id, "token": secret, "op": "info", "password": "guess" })).await;
    assert_eq!(v["error"], "wrong_password");
    let (v, _) = ask(&conn, json!({ "link": id, "token": secret, "op": "info", "password": "open sesame" })).await;
    assert_eq!((v["ok"].as_bool(), v["name"].as_str(), v["size"].as_u64()), (Some(true), Some("report.bin"), Some(content.len() as u64)));

    // Two downloads, the second resumed part way: then it is used up.
    let (v, body) = ask(&conn, json!({ "link": id, "token": secret, "op": "get", "password": "open sesame" })).await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(body, content);
    let (_, body) = ask(&conn, json!({ "link": id, "token": secret, "op": "get", "password": "open sesame", "offset": 1000 })).await;
    assert_eq!(body, &content[1000..]);
    let mut used = false;
    for _ in 0..50 {
        let (v, _) = ask(&conn, json!({ "link": id, "token": secret, "op": "info", "password": "open sesame" })).await;
        if v["error"] == "expired" {
            used = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(used, "a link with 2 downloads stops after 2");
    let (_, list) = call(app, Method::GET, "/api/v1/shares", Some(t), None).await;
    let listed = list.as_array().unwrap().iter().find(|l| l["id"] == id).unwrap();
    assert_eq!((listed["downloaded"].as_i64(), listed["status"].as_str()), (Some(2), Some("expired")));

    // A folder is packed once and served as a zip, for good when asked.
    let (s, v) = call(app, Method::POST, "/api/v1/shares", Some(t), Some(json!({ "file_id": pics, "expires_secs": 0 }))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let folder = wait_for(app, t, v["id"].as_str().unwrap()).await;
    assert_eq!(folder["status"], "active", "{folder}");
    assert_eq!(folder["expires_at"].as_i64(), Some(nexus_api::links::NEVER));
    let fragment = folder["url"].as_str().unwrap().split_once('#').unwrap().1.to_string();
    let parts: Vec<&str> = fragment.split('.').collect();
    let (fid, fsecret) = (parts[2], parts[3]);
    let (v, zip) = ask(&conn, json!({ "link": fid, "token": fsecret, "op": "get" })).await;
    assert_eq!((v["name"].as_str(), v["mime"].as_str()), (Some("pics.zip"), Some("application/zip")));
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    let mut a = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("pics/a.txt").unwrap(), &mut a).unwrap();
    assert_eq!(a, "first picture");
    let kept = h.data.path().join("links").join(format!("{fid}.zip"));
    assert!(kept.exists());

    // Taking it down stops it at once and removes the zip.
    let (s, _) = call(app, Method::DELETE, &format!("/api/v1/shares/{fid}"), Some(t), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(!kept.exists());
    let (v, _) = ask(&conn, json!({ "link": fid, "token": fsecret, "op": "get" })).await;
    assert_eq!(v["error"], "not_found");
}

/// The parts of a link's address: the link's id and its secret.
fn parts_of(link: &Value) -> (String, String) {
    let fragment = link["url"].as_str().unwrap().split_once('#').unwrap().1.to_string();
    let parts: Vec<&str> = fragment.split('.').collect();
    (parts[2].to_string(), parts[3].to_string())
}

#[tokio::test]
async fn review_links_show_a_file_and_take_comments() {
    let config = P2pConfig {
        relay: nexus_network::RelayChoice::Custom(vec!["https://127.0.0.1:9/".into()]),
        ..P2pConfig::loopback()
    };
    let h = harness_with(config).await;
    let app = &h.app;
    std::fs::write(h.storage.path().join("script.txt"), b"Scene one. A quiet street.").unwrap();
    image::RgbImage::from_fn(1600, 1200, |x, y| image::Rgb([(x % 255) as u8, (y % 255) as u8, 90]))
        .save(h.storage.path().join("poster.png"))
        .unwrap();
    std::fs::create_dir(h.storage.path().join("cuts")).unwrap();
    let ffmpeg = nexus_api::video::ffmpeg();
    if let Some(ffmpeg) = &ffmpeg {
        let made = std::process::Command::new(ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=size=640x360:rate=24:duration=9", "-pix_fmt", "yuv420p"])
            .arg(h.storage.path().join("cut.mp4"))
            .status()
            .unwrap();
        assert!(made.success());
    }

    let (s, _) = call(app, Method::POST, "/api/v1/setup", None,
        Some(json!({ "node_name": "Desk", "username": "owner", "password": "correct horse" }))).await;
    assert_eq!(s, StatusCode::OK);
    let token = login(app, "owner", "correct horse").await;
    let t = token.as_str();
    let (s, v) = call(app, Method::POST, "/api/v1/storage/roots", Some(t), Some(json!({ "path": h.storage.path().to_string_lossy() }))).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let root = v["id"].as_str().unwrap().to_string();
    for _ in 0..100 {
        let (_, v) = call(app, Method::GET, &format!("/api/v1/storage/roots/{root}/stats"), Some(t), None).await;
        if v["scanning"] == false && v["scan"]["status"] == "idle" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let script = item(app, t, &root, "", "script.txt").await;
    let poster = item(app, t, &root, "", "poster.png").await;
    let cuts = item(app, t, &root, "", "cuts").await;
    let comments = format!("/api/v1/files/{script}/comments");
    let say = |body: Value| call(app, Method::POST, &comments, Some(t), Some(body));

    let (_, v) = call(app, Method::GET, "/api/v1/shares/services", Some(t), None).await;
    assert_eq!(v["review"], true);
    let (s, _) = call(app, Method::POST, "/api/v1/shares", Some(t), Some(json!({ "file_id": cuts, "review": {} }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "a folder has nothing to review");

    // Written before the link was made, so its guests do not see it.
    let (s, _) = say(json!({ "body": "Too long, I think" })).await;
    assert_eq!(s, StatusCode::CREATED);
    tokio::time::sleep(Duration::from_millis(5)).await;
    let (s, link) = call(app, Method::POST, "/api/v1/shares", Some(t),
        Some(json!({ "file_id": script, "review": {}, "password": "open sesame", "downloads": 1 }))).await;
    assert_eq!(s, StatusCode::CREATED, "{link}");
    assert_eq!((link["review"].as_bool(), link["can_download"].as_bool()), (Some(true), Some(false)), "{link}");
    let (id, secret) = parts_of(&link);
    let (s, other) = call(app, Method::POST, "/api/v1/shares", Some(t),
        Some(json!({ "file_id": script, "review": { "download": true, "earlier_comments": true } }))).await;
    assert_eq!(s, StatusCode::CREATED, "{other}");
    let (id2, secret2) = parts_of(&other);
    let (_, v) = call(app, Method::GET, &format!("{comments}/audience"), Some(t), None).await;
    assert_eq!(v["review_links"], 2, "{v}");

    let browser = P2pNode::start([42u8; 32], P2pConfig::loopback()).await.unwrap();
    let conn = browser
        .connect_with(h.state.net.p2p.id(), &h.state.net.p2p.hints(), nexus_api::links::LINK_ALPN)
        .await
        .unwrap();
    let (ana, ben) = ("a".repeat(32), "b".repeat(32));
    let first = |mut body: Value| {
        body["link"] = json!(id);
        body["token"] = json!(secret);
        if body.get("password").is_none() {
            body["password"] = json!("open sesame");
        }
        ask(&conn, body)
    };
    let second = |mut body: Value| {
        body["link"] = json!(id2);
        body["token"] = json!(secret2);
        ask(&conn, body)
    };

    // The password protects everything, the comments too.
    for op in ["info", "comments", "comment", "get"] {
        let (v, rest) = first(json!({ "op": op, "password": "", "guest": ana, "name": "Ana", "body": "Hi" })).await;
        assert_eq!(v["error"], "password", "{op}: {v}");
        assert!(rest.is_empty());
    }
    let (v, _) = first(json!({ "op": "info" })).await;
    assert_eq!((v["ok"].as_bool(), v["review"]["kind"].as_str()), (Some(true), Some("text")), "{v}");
    assert_eq!((v["review"]["can_download"].as_bool(), v["review"]["whole"].as_bool()), (Some(false), Some(true)));

    // Text is shown by its own bytes, but not offered as a download.
    let (v, _) = first(json!({ "op": "get" })).await;
    assert_eq!(v["error"], "view_only", "{v}");
    let (v, body) = first(json!({ "op": "get", "view": true, "offset": 6, "length": 3 })).await;
    assert_eq!((v["length"].as_u64(), body.as_slice()), (Some(3), &b"one"[..]), "{v}");
    let (v, body) = second(json!({ "op": "get" })).await;
    assert_eq!((v["ok"].as_bool(), body.len()), (Some(true), 26), "{v}");

    // Writing: a name, something to say, and a key of one's own.
    for (body, error) in [
        (json!({ "guest": ana, "name": " ", "body": "Hi" }), "name"),
        (json!({ "guest": ana, "name": "Ana", "body": "  " }), "empty"),
        (json!({ "guest": "x", "name": "Ana", "body": "Hi" }), "bad_request"),
        (json!({ "guest": ana, "name": "Ana", "body": "y".repeat(4001) }), "too_long"),
        (json!({ "guest": ana, "name": "Ana", "body": "Hi", "at_ms": -4 }), "bad_request"),
    ] {
        let mut body = body;
        body["op"] = json!("comment");
        let (v, _) = first(body).await;
        assert_eq!(v["error"], error, "{v}");
    }
    let mut events = h.state.events.subscribe();
    let (v, _) = first(json!({ "op": "comment", "guest": ana, "name": "  Ana  Lima ", "body": "Love it", "at_ms": 1500 })).await;
    assert_eq!(v["ok"], true, "{v}");
    let told = loop {
        match events.try_recv() {
            Ok(e) => {
                let v = serde_json::to_value(&e).unwrap();
                if v["type"] == "comment.added" {
                    break v;
                }
            }
            Err(e) => panic!("no event about the comment: {e:?}"),
        }
    };
    assert_eq!((told["author"].as_str(), told["file_id"].as_str()), (Some("Ana Lima"), Some(script.as_str())));
    let (v, _) = second(json!({ "op": "comment", "guest": ben, "name": "Ben", "body": "Through the other link" })).await;
    assert_eq!(v["ok"], true, "{v}");
    let (s, _) = say(json!({ "body": "Thanks!" })).await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, _) = say(json!({ "body": "Do not tell them the price", "visible_to": [] })).await;
    assert_eq!(s, StatusCode::CREATED);

    // Each link shows its own guests and what people here wrote since it was
    // made; nothing private, whoever asks.
    let read = |(v, body): (Value, Vec<u8>)| {
        assert_eq!(v["length"].as_u64(), Some(body.len() as u64), "{v}");
        let list: Vec<Value> = serde_json::from_slice(&body).unwrap();
        list
    };
    let bodies = |list: &[Value]| list.iter().map(|c| c["body"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let seen = read(first(json!({ "op": "comments", "guest": ana })).await);
    assert_eq!(bodies(&seen), ["Love it", "Thanks!"]);
    assert_eq!((seen[0]["mine"].as_bool(), seen[0]["guest"].as_bool(), seen[0]["at_ms"].as_i64()), (Some(true), Some(true), Some(1500)));
    assert_eq!((seen[1]["mine"].as_bool(), seen[1]["guest"].as_bool()), (Some(false), Some(false)));
    assert!(!seen.iter().any(|c| c.to_string().contains("author_key")), "{seen:?}");
    let seen2 = read(second(json!({ "op": "comments", "guest": ben })).await);
    assert_eq!(bodies(&seen2), ["Too long, I think", "Through the other link", "Thanks!"]);

    // Here, everyone's, with who is a guest.
    let (_, v) = call(app, Method::GET, &comments, Some(t), None).await;
    let list = v.as_array().unwrap();
    assert_eq!(list.len(), 5, "{v}");
    let by_ana = list.iter().find(|c| c["author"] == "Ana Lima").unwrap();
    assert_eq!((by_ana["guest"].as_bool(), by_ana["can_delete"].as_bool()), (Some(true), Some(true)));
    let private = list.iter().find(|c| c["body"] == "Do not tell them the price").unwrap();
    assert_eq!(private["visible_to"], json!([]));
    let (_, v) = call(app, Method::GET, "/api/v1/shares", Some(t), None).await;
    let listed = v.as_array().unwrap().iter().find(|l| l["id"] == id.as_str()).unwrap().clone();
    assert_eq!((listed["comments"].as_i64(), listed["downloaded"].as_i64()), (Some(1), Some(0)), "looking is not downloading: {listed}");

    // Guests take back what they wrote, and nothing else.
    let (anas, thanks) = (seen[0]["id"].clone(), seen[1]["id"].clone());
    let (v, _) = first(json!({ "op": "uncomment", "guest": ben, "comment": anas })).await;
    assert_eq!(v["error"], "not_found", "{v}");
    let (v, _) = first(json!({ "op": "uncomment", "guest": ana, "comment": thanks })).await;
    assert_eq!(v["error"], "not_found", "{v}");
    let (v, _) = second(json!({ "op": "uncomment", "guest": ana, "comment": anas })).await;
    assert_eq!(v["error"], "not_found", "not through another link: {v}");
    let (v, _) = first(json!({ "op": "uncomment", "guest": ana, "comment": anas })).await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(bodies(&read(first(json!({ "op": "comments", "guest": ana })).await)), ["Thanks!"]);

    // An ordinary link answers none of this.
    let (_, plain) = call(app, Method::POST, "/api/v1/shares", Some(t), Some(json!({ "file_id": script }))).await;
    let (pid, psecret) = parts_of(&plain);
    let (v, _) = ask(&conn, json!({ "link": pid, "token": psecret, "op": "info" })).await;
    assert!(v["ok"] == true && v.get("review").is_none(), "{v}");
    for op in ["comments", "comment", "piece", "preview"] {
        let (v, _) = ask(&conn, json!({ "link": pid, "token": psecret, "op": op, "guest": ana, "name": "Ana", "body": "Hi" })).await;
        assert_eq!(v["error"], "bad_request", "{op}: {v}");
    }

    // A photo comes as a preview; the original is not given out.
    let (_, link) = call(app, Method::POST, "/api/v1/shares", Some(t), Some(json!({ "file_id": poster, "review": {} }))).await;
    let (iid, isecret) = parts_of(&link);
    let photo = |op: &'static str, view: bool| ask(&conn, json!({ "link": iid, "token": isecret, "op": op, "view": view }));
    let (v, _) = photo("info", false).await;
    assert_eq!((v["review"]["kind"].as_str(), v["review"]["preview"].as_bool(), v["review"]["whole"].as_bool()), (Some("image"), Some(true), Some(false)), "{v}");
    let (v, body) = photo("preview", false).await;
    assert_eq!(v["length"].as_u64(), Some(body.len() as u64), "{v}");
    let small = image::load_from_memory(&body).unwrap();
    assert!(small.width() <= 1024 && small.width() >= 800, "{}", small.width());
    let (v, _) = photo("get", true).await;
    assert_eq!(v["error"], "view_only", "{v}");

    // A video comes in pieces.
    if ffmpeg.is_some() {
        let cut = item(app, t, &root, "", "cut.mp4").await;
        let (_, link) = call(app, Method::POST, "/api/v1/shares", Some(t), Some(json!({ "file_id": cut, "review": {} }))).await;
        let (vid, vsecret) = parts_of(&link);
        let (v, _) = ask(&conn, json!({ "link": vid, "token": vsecret, "op": "info" })).await;
        let review = &v["review"];
        assert_eq!((review["kind"].as_str(), review["whole"].as_bool()), (Some("video"), Some(false)), "{v}");
        assert!((8900..=9200).contains(&review["duration_ms"].as_i64().unwrap()), "{v}");
        let quality = review["qualities"][0]["name"].as_u64().unwrap();
        let last = review["pieces"].as_u64().unwrap() - 1;
        let (v, body) = ask(&conn, json!({ "link": vid, "token": vsecret, "op": "piece", "v": quality, "n": last })).await;
        assert_eq!((v["length"].as_u64(), body.first()), (Some(body.len() as u64), Some(&0x47)), "an MPEG-TS piece: {v}");
        let (v, _) = ask(&conn, json!({ "link": vid, "token": vsecret, "op": "piece", "v": quality, "n": last + 5 })).await;
        assert_eq!(v["error"], "failed", "{v}");
        let (v, _) = ask(&conn, json!({ "link": vid, "token": vsecret, "op": "get", "view": true })).await;
        assert_eq!(v["error"], "view_only", "{v}");
    }

    // Down, it answers nothing, and the comments stay with the file.
    let (s, _) = call(app, Method::DELETE, &format!("/api/v1/shares/{id2}"), Some(t), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (v, _) = second(json!({ "op": "comments", "guest": ben })).await;
    assert_eq!(v["error"], "not_found");
    let (_, v) = call(app, Method::GET, &comments, Some(t), None).await;
    assert!(v.as_array().unwrap().iter().any(|c| c["author"] == "Ben" && c["guest"] == true), "{v}");
    let (_, v) = call(app, Method::GET, "/api/v1/activity/find?q=ana%20lima", Some(t), None).await;
    assert_eq!((v["entries"][0]["action"].as_str(), v["entries"][0]["username"].as_str()), (Some("comment.added"), Some("Ana Lima (guest)")), "{v}");
}
