use crate::error::{AetherError, Result};
use crate::protocol::DownloadContext;
use crate::util::{filename_from_url, sanitize_filename, verify_checksum};
use futures_util::{SinkExt, StreamExt};
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use url::Url;

pub fn suggested_filename(raw_url: &str) -> String {
    Url::parse(raw_url)
        .ok()
        .and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "filename" || k == "name")
                .map(|(_, v)| sanitize_filename(&v))
        })
        .unwrap_or_else(|| {
            Url::parse(raw_url)
                .map(|u| filename_from_url(&u))
                .unwrap_or_else(|_| "websocket-stream.bin".to_string())
        })
}

pub async fn download(ctx: DownloadContext) -> Result<()> {
    let (mut socket, _response) = connect_async(&ctx.task.url)
        .await
        .map_err(|e| AetherError::Network(format!("WebSocket connect failed: {e}")))?;
    tokio::fs::create_dir_all(&ctx.parts_dir).await?;
    let part_file = ctx.parts_dir.join("part_0000.bin");
    let mut file = tokio::fs::File::create(&part_file).await?;
    let total = ctx.task.total_bytes;

    while let Some(msg) = socket.next().await {
        ctx.control.wait_if_paused().await?;
        match msg {
            Ok(Message::Binary(data)) => {
                ctx.account(data.len() as u64, total).await?;
                file.write_all(&data).await?;
            }
            Ok(Message::Text(text)) => {
                let bytes = text.into_bytes();
                ctx.account(bytes.len() as u64, total).await?;
                file.write_all(&bytes).await?;
            }
            Ok(Message::Close(_)) => break,
            Ok(Message::Ping(ping)) => {
                let _ = socket.send(Message::Pong(ping)).await;
            }
            Ok(_) => {}
            Err(e) => return Err(AetherError::Network(format!("WebSocket stream error: {e}"))),
        }
    }
    file.flush().await?;
    drop(file);

    let final_path = PathBuf::from(&ctx.task.save_path);
    if let Some(parent) = final_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    if let Some(checksum) = &ctx.task.checksum {
        verify_checksum(&part_file, checksum).await?;
    }
    tokio::fs::rename(&part_file, &final_path).await?;
    let _ = tokio::fs::remove_dir_all(&ctx.parts_dir).await;
    Ok(())
}
