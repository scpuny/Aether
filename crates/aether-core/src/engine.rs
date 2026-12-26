use crate::db::Store;
use crate::error::{AetherError, Result};
use crate::model::{DownloadTask, EngineEvent, EngineSettings, NewTaskRequest, Protocol, TaskStatus};
use crate::netmon::{NetMonitor, NetRate};
use crate::protocol::{DownloadContext, TaskControl};
use crate::util::{filename_from_url, unique_path, RateLimiter};
use chrono::Utc;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tracing::{debug, error, warn};
use uuid::Uuid;

const SAMPLE_INTERVAL: Duration = Duration::from_millis(500);

struct Inner {
    store: Store,
    data_dir: PathBuf,
    settings: RwLock<EngineSettings>,
    limiter: RateLimiter,
    events: broadcast::Sender<EngineEvent>,
    controls: Mutex<HashMap<String, TaskControl>>,
    active: Mutex<HashSet<String>>,
    /// Bytes downloaded during the current sampling window, keyed by task id.
    window_bytes: Mutex<HashMap<String, u64>>,
    /// Latest in-memory downloaded byte count, keyed by task id.
    progress: Mutex<HashMap<String, u64>>,
    /// Host network interface counter sampler.
    netmon: Mutex<NetMonitor>,
}

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

impl Engine {
    pub fn new(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        let store = Store::open(&data_dir.join("aether.db"))?;
        let settings = store.load_settings()?;
        let limiter = RateLimiter::new(settings.speed_limit_bps);
        let (events, _) = broadcast::channel(1024);
        Ok(Self {
            inner: Arc::new(Inner {
                store,
                data_dir: data_dir.to_path_buf(),
                settings: RwLock::new(settings),
                limiter,
                events,
                controls: Mutex::new(HashMap::new()),
                active: Mutex::new(HashSet::new()),
                window_bytes: Mutex::new(HashMap::new()),
                progress: Mutex::new(HashMap::new()),
                netmon: Mutex::new(NetMonitor::new()),
            }),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.inner.events.subscribe()
    }

    fn emit(&self, event: EngineEvent) {
        let _ = self.inner.events.send(event);
    }

    pub fn settings(&self) -> EngineSettings {
        self.inner.settings.read().clone()
    }

    pub fn update_settings(&self, settings: EngineSettings) -> Result<EngineSettings> {
        self.inner.store.save_settings(&settings)?;
        *self.inner.settings.write() = settings.clone();
        self.inner.limiter.set_limit(settings.speed_limit_bps);
        self.emit(EngineEvent::SettingsChanged { settings: settings.clone() });
        self.schedule();
        Ok(settings)
    }

    pub fn list_tasks(&self) -> Result<Vec<DownloadTask>> {
        self.inner.store.list_tasks()
    }

    pub fn get_task(&self, id: &str) -> Result<Option<DownloadTask>> {
        self.inner.store.get_task(id)
    }

    pub async fn add_task(&self, req: NewTaskRequest) -> Result<DownloadTask> {
        let url = req.url.trim().to_string();
        if url.is_empty() {
            return Err(AetherError::InvalidUrl("empty URL".to_string()));
        }
        let protocol = Protocol::detect(&url);
        if protocol == Protocol::Magnet {
            let info = crate::protocol::magnet::parse_magnet(&url)?;
            return Err(AetherError::UnsupportedProtocol(format!(
                "BitTorrent magnet link recognized (info_hash={}, name={:?}); \
                 a BT engine plugin must be installed to transfer it",
                info.info_hash,
                info.display_name
            )));
        }

        let probe = crate::protocol::probe_with_options(
            &url,
            req.referrer.as_deref(),
            req.headers.as_ref(),
        )
        .await
        .ok();
        let parsed = url::Url::parse(&url).ok();
        let filename = req
            .filename
            .filter(|s| !s.trim().is_empty())
            .map(|s| crate::util::sanitize_filename(&s))
            .or_else(|| probe.as_ref().map(|p| p.filename.clone()))
            .or_else(|| parsed.as_ref().map(filename_from_url))
            .unwrap_or_else(|| format!("download_{}", Uuid::new_v4().simple()));

        let settings = self.settings();
        let dir = req
            .save_path
            .as_ref()
            .and_then(|p| Path::new(p).parent())
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from(&settings.download_dir));
        std::fs::create_dir_all(&dir)?;
        let save_path = match req.save_path {
            Some(p) => PathBuf::from(p),
            None => unique_path(&dir, &filename),
        };

        let now = Utc::now();
        let task = DownloadTask {
            id: Uuid::new_v4().to_string(),
            url,
            protocol,
            filename: save_path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or(filename),
            save_path: save_path.to_string_lossy().to_string(),
            total_bytes: probe.as_ref().and_then(|p| p.total_bytes),
            downloaded_bytes: 0,
            status: if req.start_immediately == Some(false) {
                TaskStatus::Paused
            } else {
                TaskStatus::Queued
            },
            connections: req
                .connections
                .unwrap_or(settings.max_connections_per_task)
                .clamp(1, 32),
            speed_bps: 0,
            checksum: req.checksum,
            source: req.source,
            referrer: req.referrer,
            headers: req.headers,
            error: None,
            retries: 0,
            created_at: now,
            started_at: None,
            completed_at: None,
        };

        self.inner.store.insert_task(&task)?;
        self.emit(EngineEvent::TaskCreated { task: task.clone() });
        self.schedule();
        Ok(task)
    }

    pub fn pause_task(&self, id: &str) -> Result<()> {
        let mut task = self.inner.store.get_task(id)?.ok_or_else(|| AetherError::TaskNotFound(id.to_string()))?;
        if task.status.is_terminal() {
            return Ok(());
        }
        task.status = TaskStatus::Paused;
        task.speed_bps = 0;
        self.inner.store.update_task(&task)?;
        if let Some(control) = self.inner.controls.lock().get(id) {
            // Stop the running worker so its concurrency slot is released.
            // run_task keeps the status Paused when the database says so.
            control.cancel();
        }
        self.emit(EngineEvent::TaskUpdated { task });
        self.schedule();
        Ok(())
    }

    pub fn resume_task(&self, id: &str) -> Result<()> {
        let mut task = self.inner.store.get_task(id)?.ok_or_else(|| AetherError::TaskNotFound(id.to_string()))?;
        if task.status == TaskStatus::Completed {
            return Ok(());
        }
        task.status = TaskStatus::Queued;
        task.error = None;
        self.inner.store.update_task(&task)?;
        self.emit(EngineEvent::TaskUpdated { task });
        self.schedule();
        Ok(())
    }

    pub fn cancel_task(&self, id: &str) -> Result<()> {
        let mut task = self.inner.store.get_task(id)?.ok_or_else(|| AetherError::TaskNotFound(id.to_string()))?;
        if task.status.is_terminal() {
            return Ok(());
        }
        task.status = TaskStatus::Cancelled;
        task.speed_bps = 0;
        self.inner.store.update_task(&task)?;
        if let Some(control) = self.inner.controls.lock().get(id) {
            control.cancel();
        }
        let _ = std::fs::remove_dir_all(self.parts_dir(id));
        self.emit(EngineEvent::TaskUpdated { task });
        Ok(())
    }

    pub fn retry_task(&self, id: &str) -> Result<()> {
        let mut task = self.inner.store.get_task(id)?.ok_or_else(|| AetherError::TaskNotFound(id.to_string()))?;
        if task.status == TaskStatus::Running {
            return Ok(());
        }
        task.status = TaskStatus::Queued;
        task.error = None;
        task.speed_bps = 0;
        task.retries = task.retries.saturating_add(1);
        self.inner.store.update_task(&task)?;
        self.emit(EngineEvent::TaskUpdated { task });
        self.schedule();
        Ok(())
    }

    pub fn remove_task(&self, id: &str, delete_file: bool) -> Result<()> {
        self.cancel_task(id)?;
        if delete_file {
            if let Some(task) = self.inner.store.get_task(id)? {
                let _ = std::fs::remove_file(&task.save_path);
            }
        }
        self.inner.store.delete_task(id)?;
        self.inner.window_bytes.lock().remove(id);
        self.inner.progress.lock().remove(id);
        let _ = std::fs::remove_dir_all(self.parts_dir(id));
        self.emit(EngineEvent::TaskRemoved { id: id.to_string() });
        Ok(())
    }

    pub fn pause_all(&self) -> Result<()> {
        for task in self.list_tasks()? {
            if matches!(task.status, TaskStatus::Running | TaskStatus::Queued) {
                self.pause_task(&task.id)?;
            }
        }
        Ok(())
    }

    pub fn resume_all(&self) -> Result<()> {
        for task in self.list_tasks()? {
            if task.status == TaskStatus::Paused {
                self.resume_task(&task.id)?;
            }
        }
        Ok(())
    }

    pub fn clear_completed(&self) -> Result<()> {
        for id in self.inner.store.clear_completed()? {
            self.emit(EngineEvent::TaskRemoved { id });
        }
        Ok(())
    }

    /// Restore interrupted tasks after restart and start the sampling loop.
    pub fn start(&self) {
        if let Ok(tasks) = self.list_tasks() {
            for mut task in tasks {
                if matches!(task.status, TaskStatus::Running | TaskStatus::Queued) {
                    task.status = TaskStatus::Queued;
                    task.speed_bps = 0;
                    let _ = self.inner.store.update_task(&task);
                }
            }
        }
        let engine = self.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(SAMPLE_INTERVAL);
            loop {
                ticker.tick().await;
                let elapsed = SAMPLE_INTERVAL.as_secs_f64();
                let net = tokio::task::spawn_blocking({
                    let engine = engine.clone();
                    move || engine.inner.netmon.lock().sample()
                })
                .await
                .unwrap_or(NetRate::default());
                let window = {
                    let mut w = engine.inner.window_bytes.lock();
                    std::mem::take(&mut *w)
                };
                let progress = engine.inner.progress.lock().clone();
                let mut tasks = match engine.list_tasks() {
                    Ok(t) => t,
                    Err(_) => continue,
                };
                let mut total_speed = 0u64;
                for task in &mut tasks {
                    if task.status != TaskStatus::Running {
                        continue;
                    }
                    let delta = window.get(&task.id).copied().unwrap_or(0);
                    let speed = (delta as f64 / elapsed) as u64;
                    total_speed = total_speed.saturating_add(speed);
                    task.speed_bps = speed;
                    if let Some(done) = progress.get(&task.id).copied() {
                        task.downloaded_bytes = done;
                    }
                    if let Err(e) = engine.inner.store.update_task(task) {
                        error!("failed to persist progress for {}: {e}", task.id);
                    }
                    engine.emit(EngineEvent::TaskUpdated { task: task.clone() });
                }
                engine.emit(EngineEvent::SpeedSample {
                    total_speed_bps: total_speed,
                    net_rx_bps: net.rx_bps,
                    net_tx_bps: net.tx_bps,
                });
            }
        });
        self.schedule();
    }

    fn parts_dir(&self, id: &str) -> PathBuf {
        self.inner.data_dir.join("parts").join(id)
    }

    fn schedule(&self) {
        let max = self.settings().max_concurrent_tasks;
        loop {
            let running = self.inner.active.lock().len();
            if running >= max {
                break;
            }
            let candidate = match self.list_tasks() {
                Ok(tasks) => {
                    let active = self.inner.active.lock();
                    tasks
                        .into_iter()
                        .rev()
                        .find(|t| t.status == TaskStatus::Queued && !active.contains(&t.id))
                }
                Err(e) => {
                    error!("failed to list tasks for scheduling: {e}");
                    break;
                }
            };
            let Some(task) = candidate else { break };
            let id = task.id.clone();
            self.inner.active.lock().insert(id.clone());
            let control = TaskControl::default();
            self.inner.controls.lock().insert(id.clone(), control.clone());
            let engine = self.clone();
            tokio::spawn(async move {
                if let Err(e) = engine.run_task(task, control).await {
                    warn!("task worker {id} error: {e}");
                }
                engine.inner.active.lock().remove(&id);
                engine.inner.controls.lock().remove(&id);
                engine.inner.window_bytes.lock().remove(&id);
                engine.inner.progress.lock().remove(&id);
                engine.schedule();
            });
        }
    }

    async fn run_task(&self, mut task: DownloadTask, control: TaskControl) -> Result<()> {
        let id = task.id.clone();
        task.status = TaskStatus::Running;
        task.started_at.get_or_insert_with(Utc::now);
        task.error = None;
        self.inner.store.update_task(&task)?;
        self.emit(EngineEvent::TaskUpdated { task: task.clone() });

        let engine = self.clone();
        let progress_id = id.clone();
        let on_progress: crate::protocol::ProgressCallback = Arc::new(move |delta, total| {
            let id = progress_id.clone();
            {
                let mut window = engine.inner.window_bytes.lock();
                *window.entry(id.clone()).or_insert(0) += delta;
            }
            {
                let mut progress = engine.inner.progress.lock();
                let entry = progress.entry(id.clone()).or_insert_with(|| {
                    engine.inner.store.get_task(&id).ok().flatten().map(|t| t.downloaded_bytes).unwrap_or(0)
                });
                *entry += delta;
            }
            if let Some(total) = total {
                if let Ok(Some(mut t)) = engine.get_task(&id) {
                    if t.total_bytes != Some(total) {
                        t.total_bytes = Some(total);
                        let _ = engine.inner.store.update_task(&t);
                    }
                }
            }
        });

        let ctx = DownloadContext {
            task: task.clone(),
            parts_dir: self.parts_dir(&id),
            control: control.clone(),
            limiter: self.inner.limiter.clone(),
            on_progress,
        };

        let result = crate::protocol::download(ctx).await;
        let mut latest = self.inner.store.get_task(&id)?.unwrap_or(task);
        let final_bytes = self.inner.progress.lock().get(&id).copied();

        match result {
            Ok(()) => {
                latest.status = TaskStatus::Completed;
                latest.speed_bps = 0;
                latest.error = None;
                latest.completed_at = Some(Utc::now());
                if let Some(total) = latest.total_bytes {
                    latest.downloaded_bytes = total;
                } else {
                    latest.downloaded_bytes = std::fs::metadata(&latest.save_path)
                        .map(|m| m.len())
                        .unwrap_or(final_bytes.unwrap_or(latest.downloaded_bytes));
                }
            }
            Err(AetherError::Cancelled) => {
                // Cancellation is also used to stop workers on pause/resume.
                // Re-read the status so a fast pause -> resume cannot be overwritten
                // with a stale Paused value; a plain cancel stays Cancelled.
                let current = self
                    .inner
                    .store
                    .get_task(&id)?
                    .map(|t| t.status)
                    .unwrap_or(latest.status);
                latest.status = match current {
                    TaskStatus::Paused | TaskStatus::Queued => current,
                    _ => TaskStatus::Cancelled,
                };
                latest.speed_bps = 0;
                if let Some(bytes) = final_bytes {
                    latest.downloaded_bytes = bytes;
                }
            }
            Err(e) => {
                debug!("task {id} failed: {e}");
                latest.status = TaskStatus::Failed;
                latest.speed_bps = 0;
                latest.error = Some(e.to_string());
                if let Some(bytes) = final_bytes {
                    latest.downloaded_bytes = bytes;
                }
            }
        }

        self.inner.store.update_task(&latest)?;
        self.emit(EngineEvent::TaskUpdated { task: latest });
        Ok(())
    }
}
