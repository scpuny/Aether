use aether_core::{DownloadTask, Engine, EngineSettings, NewTaskRequest};
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcInfo {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub version: String,
}

type IpcState = Arc<(Engine, String)>;

pub async fn start_ipc(engine: Engine) -> anyhow::Result<(IpcInfo, tokio::task::JoinHandle<()>)> {
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
    let port = listener.local_addr()?.port();
    let token = Uuid::new_v4().to_string();
    let info = IpcInfo {
        port,
        token: token.clone(),
        pid: std::process::id(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    };

    let state: IpcState = Arc::new((engine, token));
    let app = Router::new()
        .route("/health", get(health))
        .route("/enqueue", post(enqueue))
        .route("/tasks", get(tasks))
        .route("/settings", get(settings).post(update_settings))
        .route("/update/check", get(update_check))
        .with_state(state);

    let handle = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!("local IPC server stopped: {e}");
        }
    });
    Ok((info, handle))
}

fn authorized(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|token| token == expected)
}

async fn health() -> &'static str {
    "ok"
}

async fn enqueue(
    State(state): State<IpcState>,
    headers: HeaderMap,
    Json(req): Json<NewTaskRequest>,
) -> Result<Json<DownloadTask>, StatusCode> {
    if !authorized(&headers, &state.1) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    state
        .0
        .add_task(req)
        .await
        .map(Json)
        .map_err(|e| {
            tracing::warn!("IPC enqueue rejected: {e}");
            StatusCode::BAD_REQUEST
        })
}

async fn tasks(
    State(state): State<IpcState>,
    headers: HeaderMap,
) -> Result<Json<Vec<DownloadTask>>, StatusCode> {
    if !authorized(&headers, &state.1) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    state.0.list_tasks().map(Json).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn settings(
    State(state): State<IpcState>,
    headers: HeaderMap,
) -> Result<Json<EngineSettings>, StatusCode> {
    if !authorized(&headers, &state.1) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(Json(state.0.settings()))
}

async fn update_check(
    State(state): State<IpcState>,
    headers: HeaderMap,
) -> Result<Json<crate::updater::UpdateCheck>, StatusCode> {
    if !authorized(&headers, &state.1) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(Json(crate::updater::check_for_updates().await))
}

#[derive(Debug, Deserialize)]
struct SettingsPatch {
    auto_capture_browser: bool,
}

async fn update_settings(
    State(state): State<IpcState>,
    headers: HeaderMap,
    Json(patch): Json<SettingsPatch>,
) -> Result<Json<EngineSettings>, StatusCode> {
    if !authorized(&headers, &state.1) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let mut current = state.0.settings();
    current.auto_capture_browser = patch.auto_capture_browser;
    state
        .0
        .update_settings(current)
        .map(Json)
        .map_err(|e| {
            tracing::warn!("IPC settings update rejected: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}
