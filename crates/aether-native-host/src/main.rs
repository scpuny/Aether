use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt, stdin, stdout};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Deserialize)]
struct Incoming {
    #[serde(rename = "type")]
    kind: String,
    url: Option<String>,
    filename: Option<String>,
    browser: Option<String>,
    referrer: Option<String>,
    #[serde(default)]
    headers: Option<Value>,
    #[serde(rename = "_seq", default)]
    seq: Option<u64>,
    value: Option<bool>,
}

fn ipc_endpoint() -> Result<(String, String)> {
    let path = dirs::config_dir()
        .ok_or_else(|| anyhow!("cannot resolve config directory"))?
        .join("aether")
        .join("ipc.json");
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("Aether desktop is not running (missing {})", path.display()))?;
    let info: Value = serde_json::from_str(&text)?;
    let port = info
        .get("port")
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow!("invalid IPC port"))?;
    let token = info
        .get("token")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("invalid IPC token"))?;
    Ok((format!("http://127.0.0.1:{port}"), token.to_string()))
}

async fn read_frame<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > 1024 * 1024 {
        anyhow::bail!("native messaging frame too large: {len}");
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;
    Ok(Some(buf))
}

async fn write_frame<W: AsyncWriteExt + Unpin>(writer: &mut W, value: &Value) -> Result<()> {
    let data = serde_json::to_vec(value)?;
    writer.write_all(&(data.len() as u32).to_le_bytes()).await?;
    writer.write_all(&data).await?;
    writer.flush().await?;
    Ok(())
}

async fn handle(msg: Incoming) -> Value {
    match msg.kind.as_str() {
        "ping" => json!({ "type": "pong", "version": env!("CARGO_PKG_VERSION") }),
        "download" => {
            let Some(url) = msg.url.filter(|u| !u.trim().is_empty()) else {
                return json!({ "type": "ack", "ok": false, "error": "missing url" });
            };
            let (base, token) = match ipc_endpoint() {
                Ok(v) => v,
                Err(e) => return json!({ "type": "ack", "ok": false, "error": e.to_string() }),
            };
            let client = reqwest::Client::new();
            let payload = json!({
                "url": url,
                "filename": msg.filename,
                "save_path": null,
                "connections": null,
                "checksum": null,
                "source": format!("browser:{}", msg.browser.unwrap_or_else(|| "unknown".to_string())),
                "start_immediately": true,
                "referrer": msg.referrer,
                "headers": msg.headers
            });
            match client
                .post(format!("{base}/enqueue"))
                .bearer_auth(token)
                .json(&payload)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    let task: Value = resp.json().await.unwrap_or(json!({}));
                    json!({ "type": "ack", "ok": true, "task_id": task.get("id") })
                }
                Ok(resp) => json!({
                    "type": "ack",
                    "ok": false,
                    "error": format!("desktop rejected request: HTTP {}", resp.status())
                }),
                Err(e) => json!({ "type": "ack", "ok": false, "error": e.to_string() }),
            }
        }
        "status" => match ipc_endpoint() {
            Ok((base, token)) => {
                let client = reqwest::Client::new();
                match client.get(format!("{base}/tasks")).bearer_auth(&token).send().await {
                    Ok(resp) if resp.status().is_success() => {
                        let tasks: Value = resp.json().await.unwrap_or(json!([]));
                        let settings = match client
                            .get(format!("{base}/settings"))
                            .bearer_auth(&token)
                            .send()
                            .await
                        {
                            Ok(resp) if resp.status().is_success() => {
                                match resp.json::<Value>().await {
                                    Ok(s) => json!({
                                        "auto_capture_browser": s
                                            .get("auto_capture_browser")
                                            .and_then(Value::as_bool)
                                            .unwrap_or(true)
                                    }),
                                    Err(_) => json!({}),
                                }
                            }
                            _ => json!({}),
                        };
                        json!({ "type": "status", "tasks": tasks, "settings": settings })
                    }
                    Ok(resp) => json!({ "type": "status", "error": format!("HTTP {}", resp.status()) }),
                    Err(e) => json!({ "type": "status", "error": e.to_string() }),
                }
            }
            Err(e) => json!({ "type": "status", "error": e.to_string() }),
        },
        "set_auto_capture" => {
            let Some(enabled) = msg.value else {
                return json!({ "type": "ack", "ok": false, "error": "missing value" });
            };
            let (base, token) = match ipc_endpoint() {
                Ok(v) => v,
                Err(e) => return json!({ "type": "ack", "ok": false, "error": e.to_string() }),
            };
            match reqwest::Client::new()
                .post(format!("{base}/settings"))
                .bearer_auth(token)
                .json(&json!({ "auto_capture_browser": enabled }))
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => json!({ "type": "ack", "ok": true }),
                Ok(resp) => json!({
                    "type": "ack",
                    "ok": false,
                    "error": format!("desktop rejected settings: HTTP {}", resp.status())
                }),
                Err(e) => json!({ "type": "ack", "ok": false, "error": e.to_string() }),
            }
        }
        other => json!({ "type": "error", "error": format!("unknown message type: {other}") }),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")))
        .with_writer(std::io::stderr)
        .init();

    let mut reader = stdin();
    let mut writer = stdout();
    while let Some(frame) = read_frame(&mut reader).await? {
        match serde_json::from_slice::<Incoming>(&frame) {
            Ok(msg) => {
                let seq = msg.seq;
                let mut response = handle(msg).await;
                if let Some(seq) = seq {
                    response["_seq"] = json!(seq);
                }
                write_frame(&mut writer, &response).await?;
            }
            Err(e) => {
                write_frame(&mut writer, &json!({ "type": "error", "error": e.to_string() })).await?;
            }
        }
    }
    Ok(())
}
