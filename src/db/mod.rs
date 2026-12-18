mod browse;
mod check;
mod context;
mod ingest;
mod roots;
mod settings;
mod tags;
mod types;

#[cfg(test)]
mod tests;

pub use types::*;

use anyhow::{Context, Result};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn join_root_rel(root_path: &str, rel_path: &str) -> PathBuf {
    let mut p = PathBuf::from(root_path);
    if !rel_path.is_empty() {
        for seg in rel_path.split('/') {
            if !seg.is_empty() {
                p.push(seg);
            }
        }
    }
    p
}

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(db_path: &Path) -> Result<Self> {
        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open SQLite database: {}", db_path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;",
        )?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS roots (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                path TEXT NOT NULL UNIQUE,
                name TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                auto_aspect INTEGER NOT NULL DEFAULT 0,
                dim_order TEXT NOT NULL DEFAULT '[]'
            );

            CREATE TABLE IF NOT EXISTS folders (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
                parent_id INTEGER REFERENCES folders(id) ON DELETE CASCADE,
                rel_path TEXT NOT NULL,
                name TEXT NOT NULL,
                is_series INTEGER NOT NULL DEFAULT 0,
                series_override INTEGER NOT NULL DEFAULT 0,
                UNIQUE(root_id, rel_path)
            );

            CREATE TABLE IF NOT EXISTS files (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
                folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
                rel_path TEXT NOT NULL,
                filename TEXT NOT NULL,
                ext TEXT NOT NULL,
                media_type TEXT NOT NULL,
                size INTEGER NOT NULL,
                mtime INTEGER NOT NULL,
                md5 TEXT,
                quick_hash TEXT,
                width INTEGER,
                height INTEGER,
                duration_sec REAL,
                video_codec TEXT,
                audio_codec TEXT,
                episode_num REAL,
                missing INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                UNIQUE(root_id, rel_path)
            );

            CREATE TABLE IF NOT EXISTS tags (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                dimension TEXT NOT NULL,
                name TEXT NOT NULL,
                UNIQUE(dimension, name)
            );

            CREATE TABLE IF NOT EXISTS file_tags (
                file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
                tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
                source TEXT NOT NULL DEFAULT 'manual',
                created_at INTEGER NOT NULL,
                PRIMARY KEY(file_id, tag_id)
            );

            CREATE TABLE IF NOT EXISTS folder_tags (
                folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
                tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
                source TEXT NOT NULL DEFAULT 'manual',
                created_at INTEGER NOT NULL,
                PRIMARY KEY(folder_id, tag_id)
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS root_tag_rules (
                root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
                dimension TEXT NOT NULL,
                required INTEGER NOT NULL DEFAULT 0,
                single INTEGER NOT NULL DEFAULT 0,
                allowed_values TEXT NOT NULL DEFAULT '[]',
                PRIMARY KEY(root_id, dimension)
            );

            CREATE INDEX IF NOT EXISTS idx_folders_parent ON folders(parent_id);
            CREATE INDEX IF NOT EXISTS idx_files_folder ON files(folder_id);
            CREATE INDEX IF NOT EXISTS idx_files_md5 ON files(md5);
            CREATE INDEX IF NOT EXISTS idx_files_missing ON files(missing);
            CREATE INDEX IF NOT EXISTS idx_files_root_missing ON files(root_id, missing);",
        )?;
        // Seamless migration for existing databases created before series_override existed
        let has_override: bool = self
            .conn
            .prepare("PRAGMA table_info(folders)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .any(|col| col == "series_override");
        if !has_override {
            self.conn.execute(
                "ALTER TABLE folders ADD COLUMN series_override INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
            let _ = self.auto_detect_series_folders(None);
        }
        // Seamless migration for roots.auto_aspect
        let has_auto_aspect: bool = self
            .conn
            .prepare("PRAGMA table_info(roots)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .any(|col| col == "auto_aspect");
        if !has_auto_aspect {
            self.conn.execute(
                "ALTER TABLE roots ADD COLUMN auto_aspect INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        // Seamless migration for roots.dim_order
        let has_dim_order: bool = self
            .conn
            .prepare("PRAGMA table_info(roots)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .any(|col| col == "dim_order");
        if !has_dim_order {
            self.conn.execute(
                "ALTER TABLE roots ADD COLUMN dim_order TEXT NOT NULL DEFAULT '[]'",
                [],
            )?;
        }
        // Seamless migration for files.quick_hash (fast move/rename detection)
        let has_quick_hash: bool = self
            .conn
            .prepare("PRAGMA table_info(files)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .any(|col| col == "quick_hash");
        if !has_quick_hash {
            self.conn
                .execute("ALTER TABLE files ADD COLUMN quick_hash TEXT", [])?;
        }
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_files_root_size_qhash ON files(root_id, size, quick_hash)",
            [],
        )?;
        Ok(())
    }
}
