//! Integration test for browser download interception with auth headers.
//! Starts a self-contained HTTP server that enforces Cookie / Referer checks
//! and supports Range, then drives the real Engine end-to-end.

use aether_core::{ChecksumSpec, Engine, NewTaskRequest, TaskStatus};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const COOKIE: &str = "aether_session=demo_token_12345";
const SIZE: usize = 256 * 1024;

fn payload() -> Vec<u8> {
    (0..SIZE).map(|i| ((i * 31 + 7) % 251) as u8).collect()
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

async fn spawn_server() -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        let body = payload();
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { break };
            let body = body.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = match sock.read(&mut buf).await {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut lines = req.lines();
                let request_line = lines.next().unwrap_or("");
                let mut headers: Vec<(String, String)> = Vec::new();
                for line in lines {
                    if line.trim().is_empty() { break; }
                    if let Some((k, v)) = line.split_once(':') {
                        headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
                    }
                }
                let get = |name: &str| headers.iter()
                    .find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_default();
                let path = request_line.split_whitespace().nth(1).unwrap_or("/");
                let head_only = request_line.starts_with("HEAD");

                let (status, reason, extra, chunk): (&str, &str, String, Vec<u8>) = match path {
                    "/file/auth.bin" if !get("cookie").contains(COOKIE) => {
                        ("401", "Unauthorized", String::new(), b"login required".to_vec())
                    }
                    "/file/referer.bin" if get("referer").is_empty() => {
                        ("403", "Forbidden", String::new(), b"referer required".to_vec())
                    }
                    "/file/normal.bin" | "/file/auth.bin" | "/file/referer.bin" => {
                        let total = body.len();
                        let (start, end, code, rng) = if let Some(r) = get("range").strip_prefix("bytes=") {
                            let spec = r.split(',').next().unwrap_or("");
                            let mut it = spec.split('-');
                            let s = it.next().unwrap_or("").parse::<usize>().unwrap_or(0);
                            let e = it.next().and_then(|x| x.parse::<usize>().ok())
                                .map(|x| x.min(total - 1)).unwrap_or(total - 1);
                            let rng = if s <= e && s < total {
                                format!("Content-Range: bytes {s}-{e}/{total}\r\n")
                            } else { String::new() };
                            (s, e, "206 Partial Content", rng)
                        } else {
                            (0, total - 1, "200 OK", String::new())
                        };
                        let extra = format!(
                            "Content-Type: application/octet-stream\r\n\
                             Content-Disposition: attachment; filename=\"file.bin\"\r\n\
                             Accept-Ranges: bytes\r\n\
                             ETag: \"{}\"\r\n{rng}",
                            &sha256_hex(&body)[..16]
                        );
                        (code, "OK", extra, body[start..=end].to_vec())
                    }
                    _ => ("404", "Not Found", String::new(), b"not found".to_vec()),
                };
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
                    chunk.len()
                );
                let _ = sock.write_all(head.as_bytes()).await;
                if !head_only {
                    let _ = sock.write_all(&chunk).await;
                }
                let _ = sock.flush().await;
            });
        }
    });
    (port, handle)
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aether-capture-test-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn wait_terminal(engine: &Engine, id: &str) -> TaskStatus {
    for _ in 0..120 {
        if let Some(t) = engine.get_task(id).unwrap() {
            if t.status.is_terminal() {
                return t.status;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("task {id} did not reach terminal state in time");
}

#[tokio::test(flavor = "multi_thread")]
async fn browser_capture_with_cookie_and_referer() {
    let (port, server) = spawn_server().await;
    let data_dir = temp_dir("engine");
    let out_dir = temp_dir("out");
    let engine = Engine::new(&data_dir).unwrap();
    let mut settings = engine.settings();
    settings.download_dir = out_dir.to_string_lossy().to_string();
    settings.max_connections_per_task = 4;
    engine.update_settings(settings).unwrap();
    engine.start();

    let expected = sha256_hex(&payload());

    // 1. Cookie-gated download succeeds with the browser's cookie header.
    let t = engine.add_task(NewTaskRequest {
        url: format!("http://127.0.0.1:{port}/file/auth.bin"),
        headers: Some(serde_json::json!({ "Cookie": COOKIE })),
        checksum: Some(ChecksumSpec { algo: "sha256".into(), expected: expected.clone() }),
        ..Default::default()
    }).await.unwrap();
    assert_eq!(wait_terminal(&engine, &t.id).await, TaskStatus::Completed);
    assert_eq!(sha256_hex(&std::fs::read(&t.save_path).unwrap()), expected);

    // 2. Referer-gated download succeeds with the referrer forwarded.
    let t = engine.add_task(NewTaskRequest {
        url: format!("http://127.0.0.1:{port}/file/referer.bin"),
        referrer: Some(format!("http://127.0.0.1:{port}/")),
        checksum: Some(ChecksumSpec { algo: "sha256".into(), expected: expected.clone() }),
        ..Default::default()
    }).await.unwrap();
    assert_eq!(wait_terminal(&engine, &t.id).await, TaskStatus::Completed);
    assert_eq!(sha256_hex(&std::fs::read(&t.save_path).unwrap()), expected);

    // 3. Without the cookie, the server rejects the request -> task fails cleanly.
    let t = engine.add_task(NewTaskRequest {
        url: format!("http://127.0.0.1:{port}/file/auth.bin"),
        ..Default::default()
    }).await.unwrap();
    assert_eq!(wait_terminal(&engine, &t.id).await, TaskStatus::Failed);

    server.abort();
    let _ = std::fs::remove_dir_all(&data_dir);
    let _ = std::fs::remove_dir_all(&out_dir);
}
