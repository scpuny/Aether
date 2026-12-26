use crate::error::Result;
use crate::model::{ChecksumSpec, DownloadTask, EngineSettings, Protocol, TaskStatus};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY,
                url TEXT NOT NULL,
                protocol TEXT NOT NULL,
                filename TEXT NOT NULL,
                save_path TEXT NOT NULL,
                total_bytes INTEGER,
                downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                connections INTEGER NOT NULL DEFAULT 8,
                speed_bps INTEGER NOT NULL DEFAULT 0,
                checksum TEXT,
                source TEXT,
                error TEXT,
                retries INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                started_at TEXT,
                completed_at TEXT,
                referrer TEXT,
                headers TEXT
             );
             CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
             );",
        )?;
        ensure_column(&conn, "tasks", "referrer", "ALTER TABLE tasks ADD COLUMN referrer TEXT")?;
        ensure_column(&conn, "tasks", "headers", "ALTER TABLE tasks ADD COLUMN headers TEXT")?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn insert_task(&self, task: &DownloadTask) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO tasks (
                id, url, protocol, filename, save_path, total_bytes, downloaded_bytes,
                status, connections, speed_bps, checksum, source, error, retries,
                created_at, started_at, completed_at, referrer, headers
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            params![
                task.id,
                task.url,
                task.protocol.label(),
                task.filename,
                task.save_path,
                task.total_bytes,
                task.downloaded_bytes as i64,
                status_str(task.status),
                task.connections,
                task.speed_bps as i64,
                task.checksum.as_ref().map(|c| serde_json::to_string(c)).transpose()?,
                task.source,
                task.error,
                task.retries,
                task.created_at.to_rfc3339(),
                task.started_at.map(|d| d.to_rfc3339()),
                task.completed_at.map(|d| d.to_rfc3339()),
                task.referrer,
                task.headers.as_ref().map(serde_json::to_string).transpose()?,
            ],
        )?;
        Ok(())
    }

    pub fn update_task(&self, task: &DownloadTask) -> Result<()> {
        self.insert_task(task)
    }

    pub fn get_task(&self, id: &str) -> Result<Option<DownloadTask>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT * FROM tasks WHERE id = ?1")?;
        stmt.query_row(params![id], row_to_task)
            .optional()
            .map_err(Into::into)
    }

    pub fn list_tasks(&self) -> Result<Vec<DownloadTask>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT * FROM tasks ORDER BY created_at DESC")?;
        let rows = stmt.query_map([], row_to_task)?;
        let mut tasks = Vec::new();
        for row in rows {
            tasks.push(row?);
        }
        Ok(tasks)
    }

    pub fn delete_task(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM tasks WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn clear_completed(&self) -> Result<Vec<String>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT id FROM tasks WHERE status IN ('completed','failed','cancelled')")?;
        let ids: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        drop(stmt);
        conn.execute(
            "DELETE FROM tasks WHERE status IN ('completed','failed','cancelled')",
            [],
        )?;
        Ok(ids)
    }

    pub fn load_settings(&self) -> Result<EngineSettings> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT value FROM settings WHERE key = 'engine'")?;
        let raw: Option<String> = stmt
            .query_row([], |r| r.get(0))
            .optional()
            .map_err(rusqlite::Error::from)?;
        match raw {
            Some(json) => Ok(serde_json::from_str(&json)?),
            None => Ok(EngineSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &EngineSettings) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('engine', ?1)",
            params![serde_json::to_string(settings)?],
        )?;
        Ok(())
    }
}

fn ensure_column(conn: &Connection, table: &str, column: &str, ddl: &str) -> Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(stmt);
    if !names.iter().any(|name| name == column) {
        conn.execute(ddl, [])?;
    }
    Ok(())
}

fn status_str(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Queued => "queued",
        TaskStatus::Running => "running",
        TaskStatus::Paused => "paused",
        TaskStatus::Completed => "completed",
        TaskStatus::Failed => "failed",
        TaskStatus::Cancelled => "cancelled",
    }
}

fn parse_status(s: &str) -> TaskStatus {
    match s {
        "running" => TaskStatus::Running,
        "paused" => TaskStatus::Paused,
        "completed" => TaskStatus::Completed,
        "failed" => TaskStatus::Failed,
        "cancelled" => TaskStatus::Cancelled,
        _ => TaskStatus::Queued,
    }
}

fn parse_dt(s: Option<String>) -> Option<DateTime<Utc>> {
    s.and_then(|v| DateTime::parse_from_rfc3339(&v).ok()).map(|d| d.with_timezone(&Utc))
}

fn row_to_task(row: &rusqlite::Row<'_>) -> rusqlite::Result<DownloadTask> {
    let protocol: String = row.get(2)?;
    let checksum_raw: Option<String> = row.get(10)?;
    let created_at: String = row.get(14)?;
    let headers_raw: Option<String> = row.get(18)?;
    Ok(DownloadTask {
        id: row.get(0)?,
        url: row.get(1)?,
        protocol: match protocol.as_str() {
            "HTTPS" => Protocol::Https,
            "FTP" => Protocol::Ftp,
            "FTPS" => Protocol::Ftps,
            "SFTP" => Protocol::Sftp,
            "WS" => Protocol::Ws,
            "WSS" => Protocol::Wss,
            "MAGNET" => Protocol::Magnet,
            _ => Protocol::Http,
        },
        filename: row.get(3)?,
        save_path: row.get(4)?,
        total_bytes: row.get(5)?,
        downloaded_bytes: row.get::<_, i64>(6)? as u64,
        status: parse_status(&row.get::<_, String>(7)?),
        connections: row.get::<_, i64>(8)? as u32,
        speed_bps: row.get::<_, i64>(9)? as u64,
        checksum: checksum_raw.and_then(|raw| serde_json::from_str::<ChecksumSpec>(&raw).ok()),
        source: row.get(11)?,
        referrer: row.get(17)?,
        headers: headers_raw.and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok()),
        error: row.get(12)?,
        retries: row.get::<_, i64>(13)? as u32,
        created_at: DateTime::parse_from_rfc3339(&created_at)
            .unwrap_or_else(|_| Utc::now().fixed_offset())
            .with_timezone(&Utc),
        started_at: parse_dt(row.get(15)?),
        completed_at: parse_dt(row.get(16)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_legacy_tasks_table() {
        let dir = std::env::temp_dir().join(format!("aether-db-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("aether.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE tasks (
                    id TEXT PRIMARY KEY, url TEXT NOT NULL, protocol TEXT NOT NULL,
                    filename TEXT NOT NULL, save_path TEXT NOT NULL, total_bytes INTEGER,
                    downloaded_bytes INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL,
                    connections INTEGER NOT NULL DEFAULT 8, speed_bps INTEGER NOT NULL DEFAULT 0,
                    checksum TEXT, source TEXT, error TEXT, retries INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL, started_at TEXT, completed_at TEXT
                 );",
            )
            .unwrap();
        }

        let store = Store::open(&path).unwrap();
        let task = DownloadTask {
            id: "migrated-1".into(),
            url: "https://example.com/a.bin".into(),
            protocol: Protocol::Https,
            filename: "a.bin".into(),
            save_path: "/tmp/a.bin".into(),
            total_bytes: Some(10),
            downloaded_bytes: 0,
            status: TaskStatus::Queued,
            connections: 4,
            speed_bps: 0,
            checksum: None,
            source: None,
            referrer: Some("https://example.com/page".into()),
            headers: Some(serde_json::json!({ "Cookie": "a=b" })),
            error: None,
            retries: 0,
            created_at: chrono::Utc::now(),
            started_at: None,
            completed_at: None,
        };
        store.insert_task(&task).unwrap();
        let loaded = store.get_task(&task.id).unwrap().unwrap();
        assert_eq!(loaded.referrer.as_deref(), Some("https://example.com/page"));
        assert_eq!(loaded.headers, task.headers);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
