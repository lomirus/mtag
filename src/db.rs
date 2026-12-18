use crate::media::{
    extract_episode_num_in_folder, is_pure_episode_or_range_filename, natural_cmp,
};
use anyhow::{Context, Result, anyhow};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Parse "dimension:name" (supports full-width colon), defaulting to "tag" dimension
pub fn parse_tag_spec(raw: &str) -> Result<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("Tag cannot be empty"));
    }
    let normalized = trimmed.replace('：', ":");
    if let Some((dim, name)) = normalized.split_once(':') {
        let dim = dim.trim();
        let name = name.trim();
        if dim.is_empty() || name.is_empty() {
            return Err(anyhow!(
                "Invalid tag format '{}', expected dimension:name",
                raw
            ));
        }
        Ok((dim.to_string(), name.to_string()))
    } else {
        Ok(("tag".to_string(), trimmed.to_string()))
    }
}

pub fn format_tag_full(dimension: &str, name: &str) -> String {
    format!("{}:{}", dimension, name)
}

pub const AUTO_ASPECT_DIM: &str = "@aspect";
const ASPECT_ID_LANDSCAPE: i64 = -1;
const ASPECT_ID_PORTRAIT: i64 = -2;
const ASPECT_ID_SQUARE: i64 = -3;

pub fn derive_aspect(width: Option<i64>, height: Option<i64>) -> Option<(i64, &'static str)> {
    match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => {
            if w > h {
                Some((ASPECT_ID_LANDSCAPE, "landscape"))
            } else if h > w {
                Some((ASPECT_ID_PORTRAIT, "portrait"))
            } else {
                Some((ASPECT_ID_SQUARE, "square"))
            }
        }
        _ => None,
    }
}

fn aspect_info_by_id(id: i64) -> Option<&'static str> {
    match id {
        ASPECT_ID_LANDSCAPE => Some("landscape"),
        ASPECT_ID_PORTRAIT => Some("portrait"),
        ASPECT_ID_SQUARE => Some("square"),
        _ => None,
    }
}

/// Normalize filter tag specs for built-in virtual aspect dimension (supports @aspect / aspect / 画幅 / 畫幅 aliases)
fn normalize_filter_tag(raw: &str, auto_aspect_active: bool) -> Option<String> {
    let (dim, name) = parse_tag_spec(raw).ok()?;
    let dim_l = dim.to_ascii_lowercase();
    let is_aspect_dim = dim_l == AUTO_ASPECT_DIM
        || (auto_aspect_active && matches!(dim_l.as_str(), "aspect" | "画幅" | "畫幅"));
    if is_aspect_dim {
        let val = match name.to_ascii_lowercase().as_str() {
            "landscape" | "horizontal" | "横屏" | "橫屏" | "横向" | "橫向" => "landscape",
            "portrait" | "vertical" | "竖屏" | "豎屏" | "竖向" | "直向" => "portrait",
            "square" | "方形" => "square",
            _ => return Some(format_tag_full(&dim, &name)),
        };
        return Some(format_tag_full(AUTO_ASPECT_DIM, val));
    }
    Some(format_tag_full(&dim, &name))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RootEntry {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub created_at: i64,
    pub file_count: i64,
    pub auto_aspect: bool,
    #[serde(default)]
    pub dim_order: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagRule {
    pub root_id: i64,
    pub dimension: String,
    pub required: bool,
    pub single: bool,
    #[serde(default)]
    pub allowed_values: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckIssue {
    pub severity: String, // "error" | "warning"
    pub code: String,
    pub root_id: i64,
    pub root_name: String,
    pub file_id: Option<i64>,
    pub folder_id: Option<i64>,
    pub rel_path: String,
    pub dimension: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckReport {
    pub checked_files: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub issues: Vec<CheckIssue>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct FixOptions {
    #[serde(default = "default_true")]
    pub prune_missing: bool,
    #[serde(default = "default_true")]
    pub remove_redundant: bool,
    #[serde(default)]
    pub verify_disk: bool,
}

fn default_true() -> bool {
    true
}

impl Default for FixOptions {
    fn default() -> Self {
        Self {
            prune_missing: true,
            remove_redundant: true,
            verify_disk: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FixReport {
    pub pruned_missing_files: usize,
    pub removed_redundant_tags: usize,
    pub pruned_folders: usize,
    pub pruned_orphan_tags: usize,
    pub remaining: CheckReport,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderEntry {
    pub id: i64,
    pub root_id: i64,
    pub parent_id: Option<i64>,
    pub rel_path: String,
    pub name: String,
    pub is_series: bool,
    pub file_count: i64,
    pub total_size: i64,
    pub total_duration_sec: f64,
    pub cover_file_id: Option<i64>,
    pub tags: Vec<TagBadge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagBadge {
    pub id: i64,
    pub dimension: String,
    pub name: String,
    pub full: String,
    pub source: String,
    pub inherited: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_from_folder_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_from_folder_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagSummary {
    pub id: i64,
    pub dimension: String,
    pub name: String,
    pub full: String,
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub id: i64,
    pub root_id: i64,
    pub folder_id: i64,
    pub folder_name: String,
    pub rel_path: String,
    pub abs_path: String,
    pub filename: String,
    pub ext: String,
    pub media_type: String,
    pub size: i64,
    pub mtime: i64,
    pub md5: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_sec: Option<f64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub episode_num: Option<f64>,
    pub has_thumb: bool,
    pub tags: Vec<TagBadge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesCard {
    pub folder_id: i64,
    pub root_id: i64,
    pub name: String,
    pub rel_path: String,
    pub episode_count: usize,
    pub total_size: i64,
    pub total_duration_sec: f64,
    pub cover_file_id: Option<i64>,
    pub tags: Vec<TagBadge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowseResult {
    pub current_folder: Option<FolderEntry>,
    pub breadcrumbs: Vec<FolderEntry>,
    pub subfolders: Vec<FolderEntry>,
    pub series_cards: Vec<SeriesCard>,
    pub files: Vec<FileEntry>,
    pub total_files: usize,
    pub facets: Vec<TagSummary>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FileFilter {
    pub root_id: Option<i64>,
    pub folder_id: Option<i64>,
    pub recursive: bool,
    pub query: Option<String>,
    pub tags_all: Vec<String>,
    pub tags_exclude: Vec<String>,
    #[serde(default)]
    pub has_dims: Vec<String>,
    #[serde(default)]
    pub missing_dims: Vec<String>,
    pub untagged_only: bool,
    pub collapse_series: bool,
    pub sort_by: Option<String>,
    pub sort_dir: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatsSummary {
    pub root_count: i64,
    pub folder_count: i64,
    pub file_count: i64,
    pub untagged_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_double_click_action")]
    pub double_click_action: String,
    #[serde(default)]
    pub hide_filtered_tags: bool,
    #[serde(default)]
    pub lan_share: bool,
}

fn default_language() -> String {
    "en".to_string()
}

fn default_double_click_action() -> String {
    "web".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: default_language(),
            double_click_action: default_double_click_action(),
            hide_filtered_tags: false,
            lan_share: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct BatchOp {
    #[serde(default)]
    pub file_tags: Vec<BatchFileTagOp>,
    #[serde(default)]
    pub folder_tags: Vec<BatchFolderTagOp>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BatchFileTagOp {
    pub file_id: i64,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
    #[serde(default = "default_source_manual")]
    pub source: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BatchFolderTagOp {
    pub folder_id: i64,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
    pub is_series: Option<bool>,
    #[serde(default = "default_source_manual")]
    pub source: String,
}

fn default_source_manual() -> String {
    "manual".to_string()
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BatchResult {
    pub files_updated: usize,
    pub folders_updated: usize,
}

#[derive(Debug, Clone)]
pub struct UpsertFileInput {
    pub root_id: i64,
    pub folder_id: i64,
    pub rel_path: String,
    pub filename: String,
    pub ext: String,
    pub media_type: String,
    pub size: i64,
    pub mtime: i64,
    pub md5: Option<String>,
    pub quick_hash: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_sec: Option<f64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub episode_num: Option<f64>,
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

    pub fn get_settings(&self) -> Result<AppSettings> {
        let mut settings = AppSettings::default();
        if let Some(lang) = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'language'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            if matches!(lang.as_str(), "en" | "zh-CN" | "zh-TW") {
                settings.language = lang;
            }
        }
        if let Some(action) = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'double_click_action'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            if matches!(action.as_str(), "web" | "system") {
                settings.double_click_action = action;
            }
        }
        if let Some(hide_filtered) = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'hide_filtered_tags'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            settings.hide_filtered_tags = matches!(hide_filtered.as_str(), "1" | "true");
        }
        if let Some(lan_share) = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'lan_share'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            settings.lan_share = matches!(lan_share.as_str(), "1" | "true");
        }
        Ok(settings)
    }

    pub fn update_settings(&self, settings: &AppSettings) -> Result<AppSettings> {
        if !matches!(settings.language.as_str(), "en" | "zh-CN" | "zh-TW") {
            return Err(anyhow!(
                "Unsupported language '{}'. Allowed: en, zh-CN, zh-TW",
                settings.language
            ));
        }
        if !matches!(settings.double_click_action.as_str(), "web" | "system") {
            return Err(anyhow!(
                "Unsupported double_click_action '{}'. Allowed: web, system",
                settings.double_click_action
            ));
        }
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('language', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![settings.language],
        )?;
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('double_click_action', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![settings.double_click_action],
        )?;
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('hide_filtered_tags', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![if settings.hide_filtered_tags { "1" } else { "0" }],
        )?;
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('lan_share', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![if settings.lan_share { "1" } else { "0" }],
        )?;
        self.get_settings()
    }

    pub fn add_or_get_root(&self, abs_path: &str, name: Option<&str>) -> Result<RootEntry> {
        if let Some(existing) = self
            .conn
            .query_row(
                "SELECT id, path, name, created_at, auto_aspect, dim_order FROM roots WHERE path = ?1",
                params![abs_path],
                |r| {
                    let dim_json: String = r.get(5)?;
                    let dim_order: Vec<String> =
                        serde_json::from_str(&dim_json).unwrap_or_default();
                    Ok(RootEntry {
                        id: r.get(0)?,
                        path: r.get(1)?,
                        name: r.get(2)?,
                        created_at: r.get(3)?,
                        file_count: 0,
                        auto_aspect: r.get::<_, i64>(4)? != 0,
                        dim_order,
                    })
                },
            )
            .optional()?
        {
            return Ok(existing);
        }

        let default_name = Path::new(abs_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| abs_path.to_string());
        let final_name = name.unwrap_or(&default_name);
        let ts = now_ts();
        self.conn.execute(
            "INSERT INTO roots (path, name, created_at) VALUES (?1, ?2, ?3)",
            params![abs_path, final_name, ts],
        )?;
        let root_id = self.conn.last_insert_rowid();
        // 确保根文件夹节点存在
        self.ensure_folder(root_id, None, "", final_name)?;
        Ok(RootEntry {
            id: root_id,
            path: abs_path.to_string(),
            name: final_name.to_string(),
            created_at: ts,
            file_count: 0,
            auto_aspect: false,
            dim_order: Vec::new(),
        })
    }

    pub fn remove_root(&self, root_id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM roots WHERE id = ?1", params![root_id])?;
        Ok(())
    }

    pub fn update_root(
        &self,
        root_id: i64,
        new_name: Option<&str>,
        auto_aspect: Option<bool>,
        dim_order: Option<&[String]>,
    ) -> Result<RootEntry> {
        if self.get_root(root_id)?.is_none() {
            return Err(anyhow!("Root ID {} not found", root_id));
        }
        if let Some(raw_name) = new_name {
            let trimmed = raw_name.trim();
            if trimmed.is_empty() {
                return Err(anyhow!("Directory display name cannot be empty"));
            }
            self.conn.execute(
                "UPDATE roots SET name = ?1 WHERE id = ?2",
                params![trimmed, root_id],
            )?;
            self.conn.execute(
                "UPDATE folders SET name = ?1 WHERE root_id = ?2 AND rel_path = ''",
                params![trimmed, root_id],
            )?;
        }
        if let Some(enabled) = auto_aspect {
            self.conn.execute(
                "UPDATE roots SET auto_aspect = ?1 WHERE id = ?2",
                params![if enabled { 1 } else { 0 }, root_id],
            )?;
        }
        if let Some(raw_order) = dim_order {
            let mut cleaned: Vec<String> = Vec::new();
            for item in raw_order {
                let t = item.trim();
                if !t.is_empty() && t != AUTO_ASPECT_DIM && !cleaned.iter().any(|x| x == t) {
                    cleaned.push(t.to_string());
                }
            }
            let json = serde_json::to_string(&cleaned)?;
            self.conn.execute(
                "UPDATE roots SET dim_order = ?1 WHERE id = ?2",
                params![json, root_id],
            )?;
        }
        self.get_root(root_id)?
            .ok_or_else(|| anyhow!("Root ID {} not found", root_id))
    }

    pub fn rename_root(&self, root_id: i64, new_name: &str) -> Result<RootEntry> {
        self.update_root(root_id, Some(new_name), None, None)
    }

    pub fn list_roots(&self) -> Result<Vec<RootEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT r.id, r.path, r.name, r.created_at,
                    (SELECT COUNT(*) FROM files f WHERE f.root_id = r.id AND f.missing = 0),
                    r.auto_aspect, r.dim_order
             FROM roots r ORDER BY r.id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            let dim_json: String = r.get(6)?;
            let dim_order: Vec<String> = serde_json::from_str(&dim_json).unwrap_or_default();
            Ok(RootEntry {
                id: r.get(0)?,
                path: r.get(1)?,
                name: r.get(2)?,
                created_at: r.get(3)?,
                file_count: r.get(4)?,
                auto_aspect: r.get::<_, i64>(5)? != 0,
                dim_order,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_root(&self, root_id: i64) -> Result<Option<RootEntry>> {
        let row = self
            .conn
            .query_row(
                "SELECT r.id, r.path, r.name, r.created_at,
                        (SELECT COUNT(*) FROM files f WHERE f.root_id = r.id AND f.missing = 0),
                        r.auto_aspect, r.dim_order
                 FROM roots r WHERE r.id = ?1",
                params![root_id],
                |r| {
                    let dim_json: String = r.get(6)?;
                    let dim_order: Vec<String> =
                        serde_json::from_str(&dim_json).unwrap_or_default();
                    Ok(RootEntry {
                        id: r.get(0)?,
                        path: r.get(1)?,
                        name: r.get(2)?,
                        created_at: r.get(3)?,
                        file_count: r.get(4)?,
                        auto_aspect: r.get::<_, i64>(5)? != 0,
                        dim_order,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_root_rules(&self, root_id: Option<i64>) -> Result<Vec<TagRule>> {
        let mut out = Vec::new();
        let sql = if root_id.is_some() {
            "SELECT root_id, dimension, required, single, allowed_values
             FROM root_tag_rules WHERE root_id = ?1 ORDER BY dimension ASC"
        } else {
            "SELECT root_id, dimension, required, single, allowed_values
             FROM root_tag_rules ORDER BY root_id ASC, dimension ASC"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<TagRule> {
            let allowed_json: String = r.get(4)?;
            let allowed_values: Vec<String> =
                serde_json::from_str(&allowed_json).unwrap_or_default();
            Ok(TagRule {
                root_id: r.get(0)?,
                dimension: r.get(1)?,
                required: r.get::<_, i64>(2)? != 0,
                single: r.get::<_, i64>(3)? != 0,
                allowed_values,
            })
        };
        if let Some(rid) = root_id {
            for r in stmt.query_map(params![rid], map_row)? {
                out.push(r?);
            }
        } else {
            for r in stmt.query_map([], map_row)? {
                out.push(r?);
            }
        }
        Ok(out)
    }

    pub fn upsert_root_rule(
        &self,
        root_id: i64,
        dimension: &str,
        required: bool,
        single: bool,
        allowed_values: &[String],
    ) -> Result<TagRule> {
        if self.get_root(root_id)?.is_none() {
            return Err(anyhow!("Root ID {} not found", root_id));
        }
        let dim = dimension.trim();
        if dim.is_empty() {
            return Err(anyhow!("Rule dimension cannot be empty"));
        }
        if dim.starts_with('@') {
            return Err(anyhow!(
                "Cannot define manual validation rule for built-in dimension '{}'",
                dim
            ));
        }
        let mut cleaned: Vec<String> = Vec::new();
        for v in allowed_values {
            let t = v.trim();
            if !t.is_empty() && !cleaned.iter().any(|x| x == t) {
                cleaned.push(t.to_string());
            }
        }
        if !required && !single && cleaned.is_empty() {
            return Err(anyhow!(
                "Rule must enable at least one constraint (required, single, or allowed values)"
            ));
        }
        let allowed_json = serde_json::to_string(&cleaned)?;
        self.conn.execute(
            "INSERT INTO root_tag_rules (root_id, dimension, required, single, allowed_values)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(root_id, dimension) DO UPDATE SET
               required = excluded.required,
               single = excluded.single,
               allowed_values = excluded.allowed_values",
            params![
                root_id,
                dim,
                if required { 1 } else { 0 },
                if single { 1 } else { 0 },
                allowed_json
            ],
        )?;
        Ok(TagRule {
            root_id,
            dimension: dim.to_string(),
            required,
            single,
            allowed_values: cleaned,
        })
    }

    pub fn delete_root_rule(&self, root_id: i64, dimension: &str) -> Result<bool> {
        let n = self.conn.execute(
            "DELETE FROM root_tag_rules WHERE root_id = ?1 AND dimension = ?2",
            params![root_id, dimension.trim()],
        )?;
        Ok(n > 0)
    }

    /// Resolve a CLI `--root` specifier by numeric ID, exact path, or root name
    pub fn resolve_root_spec(&self, spec: &str) -> Result<i64> {
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            return Err(anyhow!("Root specifier cannot be empty"));
        }
        if let Ok(id) = trimmed.parse::<i64>() {
            if self.get_root(id)?.is_some() {
                return Ok(id);
            }
            return Err(anyhow!("Root ID {} not found", id));
        }

        let roots = self.list_roots()?;
        let normalized_input = crate::config::normalize_abs_path(Path::new(trimmed)).ok();
        for r in &roots {
            if r.path.eq_ignore_ascii_case(trimmed) {
                return Ok(r.id);
            }
            if let Some(ref norm) = normalized_input {
                if r.path.eq_ignore_ascii_case(norm) {
                    return Ok(r.id);
                }
            }
        }

        let name_matches: Vec<&RootEntry> = roots
            .iter()
            .filter(|r| r.name.eq_ignore_ascii_case(trimmed))
            .collect();
        match name_matches.len() {
            1 => Ok(name_matches[0].id),
            0 => Err(anyhow!(
                "Root '{}' not found. Run `mtag roots` to list mounted roots.",
                trimmed
            )),
            _ => Err(anyhow!(
                "Multiple roots share the name '{}'. Please specify the numeric root ID from `mtag roots`.",
                trimmed
            )),
        }
    }

    pub fn ensure_folder(
        &self,
        root_id: i64,
        parent_id: Option<i64>,
        rel_path: &str,
        name: &str,
    ) -> Result<i64> {
        if let Some(id) = self
            .conn
            .query_row(
                "SELECT id FROM folders WHERE root_id = ?1 AND rel_path = ?2",
                params![root_id, rel_path],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            return Ok(id);
        }
        self.conn.execute(
            "INSERT INTO folders (root_id, parent_id, rel_path, name) VALUES (?1, ?2, ?3, ?4)",
            params![root_id, parent_id, rel_path, name],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// 查找文件夹（通过绝对路径或 ID）
    pub fn find_folder_by_abs_path(&self, abs_path: &str) -> Result<Option<i64>> {
        let roots = self.list_roots()?;
        let target = Path::new(abs_path);
        for r in roots {
            let root_p = Path::new(&r.path);
            if let Ok(rel) = target.strip_prefix(root_p) {
                let rel_str = crate::config::normalize_rel_path(rel);
                if let Some(id) = self
                    .conn
                    .query_row(
                        "SELECT id FROM folders WHERE root_id = ?1 AND rel_path = ?2",
                        params![r.id, rel_str],
                        |row| row.get::<_, i64>(0),
                    )
                    .optional()?
                {
                    return Ok(Some(id));
                }
            }
        }
        Ok(None)
    }

    pub fn set_folder_series(&self, folder_id: i64, is_series: bool) -> Result<()> {
        let updated = self.conn.execute(
            "UPDATE folders SET is_series = ?1, series_override = 1 WHERE id = ?2",
            params![if is_series { 1 } else { 0 }, folder_id],
        )?;
        if updated == 0 {
            return Err(anyhow!("Folder ID {} not found", folder_id));
        }
        Ok(())
    }

    pub fn set_children_series(&self, parent_folder_id: i64, is_series: bool) -> Result<usize> {
        let updated = self.conn.execute(
            "UPDATE folders SET is_series = ?1, series_override = 1 WHERE parent_id = ?2",
            params![if is_series { 1 } else { 0 }, parent_folder_id],
        )?;
        Ok(updated)
    }

    /// Automatically detect leaf series folders without overriding user-configured folders:
    /// - >=2 files where at least half have episodic numbering (leading, range, folder-prefixed, or trailing)
    /// - OR 1 file whose filename is purely an episode/range token (e.g. "6.mp4", "1~10.mp4", "1-4.mp4")
    pub fn auto_detect_series_folders(&self, root_id: Option<i64>) -> Result<usize> {
        let mut parent_set: HashSet<i64> = HashSet::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT parent_id FROM folders WHERE parent_id IS NOT NULL")?;
            let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
            for r in rows {
                parent_set.insert(r?);
            }
        }

        let mut folder_files: HashMap<i64, Vec<String>> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT folder_id, filename FROM files WHERE missing = 0")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            for r in rows {
                let (fid, fname) = r?;
                folder_files.entry(fid).or_default().push(fname);
            }
        }

        let candidates: Vec<(i64, String)> = match root_id {
            Some(rid) => {
                let mut stmt = self.conn.prepare(
                    "SELECT id, name FROM folders WHERE root_id = ?1 AND series_override = 0 AND rel_path != ''",
                )?;
                let rows = stmt.query_map(params![rid], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            }
            None => {
                let mut stmt = self.conn.prepare(
                    "SELECT id, name FROM folders WHERE series_override = 0 AND rel_path != ''",
                )?;
                let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            }
        };

        let mut marked = 0usize;
        for (fid, folder_name) in candidates {
            let is_leaf = !parent_set.contains(&fid);
            let files = folder_files.get(&fid);
            let should_be_series = if let (true, Some(list)) = (is_leaf, files) {
                if list.len() >= 2 {
                    let episodic = list
                        .iter()
                        .filter(|name| {
                            extract_episode_num_in_folder(name, Some(&folder_name)).is_some()
                        })
                        .count();
                    episodic * 2 >= list.len()
                } else if list.len() == 1 {
                    is_pure_episode_or_range_filename(&list[0])
                } else {
                    false
                }
            } else {
                false
            };

            self.conn.execute(
                "UPDATE folders SET is_series = ?1 WHERE id = ?2",
                params![if should_be_series { 1 } else { 0 }, fid],
            )?;
            if should_be_series {
                marked += 1;
            }
        }
        Ok(marked)
    }

    /// Only called after a full, non-cancelled scan completes: mark unseen files in this root as missing
    pub fn mark_unseen_files_missing(&self, root_id: i64, seen_ids: &HashSet<i64>) -> Result<usize> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM files WHERE root_id = ?1 AND missing = 0")?;
        let existing_ids: Vec<i64> = stmt
            .query_map(params![root_id], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut marked = 0usize;
        for id in existing_ids {
            if !seen_ids.contains(&id) {
                self.conn
                    .execute("UPDATE files SET missing = 1 WHERE id = ?1", params![id])?;
                marked += 1;
            }
        }
        Ok(marked)
    }

    /// 检查已有文件是否未变动（size + mtime 一致），若一致直接恢复 missing=0 返回文件 ID 及已有指纹
    pub fn touch_unchanged_file(
        &self,
        root_id: i64,
        folder_id: i64,
        rel_path: &str,
        size: i64,
        mtime: i64,
    ) -> Result<Option<(i64, Option<String>, Option<String>)>> {
        let existing: Option<(i64, i64, i64, Option<String>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT id, size, mtime, md5, quick_hash FROM files WHERE root_id = ?1 AND rel_path = ?2",
                params![root_id, rel_path],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        if let Some((id, old_size, old_mtime, old_md5, old_qhash)) = existing {
            if old_size == size && old_mtime == mtime {
                self.conn.execute(
                    "UPDATE files SET missing = 0, folder_id = ?1 WHERE id = ?2",
                    params![folder_id, id],
                )?;
                return Ok(Some((id, old_md5, old_qhash)));
            }
        }
        Ok(None)
    }

    /// If an existing record in the same root with the same quick_hash + size no longer exists at its old path,
    /// relocate it in place to preserve file ID, file-level tags, and thumbnails.
    /// Returns `(relocated_file_id, old_folder_id)`.
    pub fn try_relocate_by_quick_hash(
        &self,
        quick_hash: &str,
        size: i64,
        new_root_id: i64,
        new_folder_id: i64,
        new_rel_path: &str,
        new_filename: &str,
        new_ext: &str,
        new_mtime: i64,
        new_episode: Option<f64>,
    ) -> Result<Option<(i64, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.id, f.folder_id, r.path, f.rel_path, f.filename, f.missing
             FROM files f
             JOIN roots r ON r.id = f.root_id
             WHERE f.root_id = ?1 AND f.size = ?2 AND f.quick_hash = ?3
             ORDER BY f.missing DESC, (f.filename = ?4) DESC",
        )?;
        let candidates: Vec<(i64, i64, String, String, String, i64)> = stmt
            .query_map(params![new_root_id, size, quick_hash, new_filename], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut chosen: Option<(i64, i64)> = None;
        for (id, old_folder_id, root_path, rel_path, _old_filename, missing) in candidates {
            if rel_path == new_rel_path {
                continue;
            }
            if missing != 0 || !join_root_rel(&root_path, &rel_path).exists() {
                chosen = Some((id, old_folder_id));
                break;
            }
        }

        if let Some((old_id, old_folder_id)) = chosen {
            let ts = now_ts();
            self.conn.execute(
                "UPDATE files
                 SET root_id = ?1, folder_id = ?2, rel_path = ?3, filename = ?4, ext = ?5,
                     mtime = ?6, episode_num = ?7, missing = 0, updated_at = ?8
                 WHERE id = ?9",
                params![
                    new_root_id,
                    new_folder_id,
                    new_rel_path,
                    new_filename,
                    new_ext,
                    new_mtime,
                    new_episode,
                    ts,
                    old_id
                ],
            )?;
            return Ok(Some((old_id, old_folder_id)));
        }
        Ok(None)
    }

    /// If an existing record in the same root with the same MD5 + size no longer exists at its old path,
    /// relocate it to preserve all tags. Returns `(relocated_file_id, old_folder_id)`.
    pub fn try_relocate_by_md5(
        &self,
        md5: &str,
        quick_hash: Option<&str>,
        size: i64,
        new_root_id: i64,
        new_folder_id: i64,
        new_rel_path: &str,
        new_filename: &str,
        new_ext: &str,
        new_mtime: i64,
        new_episode: Option<f64>,
    ) -> Result<Option<(i64, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.id, f.folder_id, r.path, f.rel_path, f.missing
             FROM files f
             JOIN roots r ON r.id = f.root_id
             WHERE f.md5 = ?1 AND f.size = ?2 AND f.root_id = ?3
             ORDER BY f.missing DESC, (f.filename = ?4) DESC",
        )?;
        let candidates: Vec<(i64, i64, String, String, i64)> = stmt
            .query_map(params![md5, size, new_root_id, new_filename], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut chosen: Option<(i64, i64)> = None;
        for (id, old_folder_id, root_path, rel_path, missing) in candidates {
            if rel_path == new_rel_path {
                continue;
            }
            if missing != 0 || !join_root_rel(&root_path, &rel_path).exists() {
                chosen = Some((id, old_folder_id));
                break;
            }
        }

        if let Some((old_id, old_folder_id)) = chosen {
            let ts = now_ts();
            self.conn.execute(
                "UPDATE files
                 SET root_id = ?1, folder_id = ?2, rel_path = ?3, filename = ?4, ext = ?5,
                     mtime = ?6, quick_hash = COALESCE(?7, quick_hash),
                     episode_num = ?8, missing = 0, updated_at = ?9
                 WHERE id = ?10",
                params![
                    new_root_id,
                    new_folder_id,
                    new_rel_path,
                    new_filename,
                    new_ext,
                    new_mtime,
                    quick_hash,
                    new_episode,
                    ts,
                    old_id
                ],
            )?;
            return Ok(Some((old_id, old_folder_id)));
        }
        Ok(None)
    }

    /// When a folder was renamed/moved on disk (its old path no longer exists and all its relocated
    /// files moved into a single untagged destination folder), carry over its direct folder_tags
    /// and series flags before empty folders are pruned.
    pub fn migrate_relocated_folder_metadata(
        &self,
        root_id: i64,
        moved_folders: &HashMap<i64, HashSet<i64>>,
    ) -> Result<usize> {
        if moved_folders.is_empty() {
            return Ok(0);
        }
        let root_path: Option<String> = self
            .conn
            .query_row(
                "SELECT path FROM roots WHERE id = ?1",
                params![root_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(root_path) = root_path else {
            return Ok(0);
        };

        let mut migrated = 0usize;
        let ts = now_ts();

        for (&old_fid, targets) in moved_folders {
            if targets.len() != 1 {
                continue;
            }
            let new_fid = *targets.iter().next().unwrap();
            if old_fid == new_fid {
                continue;
            }
            let old_info: Option<(String, i64, i64)> = self
                .conn
                .query_row(
                    "SELECT rel_path, is_series, series_override FROM folders WHERE id = ?1 AND root_id = ?2",
                    params![old_fid, root_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((old_rel, old_is_series, old_series_override)) = old_info else {
                continue;
            };
            if old_rel.is_empty() || join_root_rel(&root_path, &old_rel).is_dir() {
                continue;
            }
            let active_in_old: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM files WHERE folder_id = ?1 AND missing = 0",
                params![old_fid],
                |r| r.get(0),
            )?;
            if active_in_old > 0 {
                continue;
            }
            let new_tag_count: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM folder_tags WHERE folder_id = ?1",
                params![new_fid],
                |r| r.get(0),
            )?;
            if new_tag_count > 0 {
                continue;
            }

            let mut stmt = self.conn.prepare(
                "SELECT tag_id, source FROM folder_tags WHERE folder_id = ?1",
            )?;
            let old_tags: Vec<(i64, String)> = stmt
                .query_map(params![old_fid], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);

            let mut did_migrate = false;
            for (tid, src) in old_tags {
                self.conn.execute(
                    "INSERT OR IGNORE INTO folder_tags (folder_id, tag_id, source, created_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![new_fid, tid, src, ts],
                )?;
                did_migrate = true;
            }
            if old_series_override != 0 || old_is_series != 0 {
                self.conn.execute(
                    "UPDATE folders SET is_series = ?1, series_override = ?2 WHERE id = ?3",
                    params![old_is_series, old_series_override, new_fid],
                )?;
                did_migrate = true;
            }
            if did_migrate {
                migrated += 1;
            }
        }
        Ok(migrated)
    }

    pub fn upsert_file(&self, input: &UpsertFileInput) -> Result<i64> {
        let ts = now_ts();
        let existing_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM files WHERE root_id = ?1 AND rel_path = ?2",
                params![input.root_id, input.rel_path],
                |r| r.get(0),
            )
            .optional()?;

        if let Some(id) = existing_id {
            self.conn.execute(
                "UPDATE files
                 SET folder_id = ?1, filename = ?2, ext = ?3, media_type = ?4,
                     size = ?5, mtime = ?6, md5 = COALESCE(?7, md5),
                     quick_hash = COALESCE(?8, quick_hash),
                     width = ?9, height = ?10,
                     duration_sec = ?11, video_codec = ?12, audio_codec = ?13,
                     episode_num = ?14, missing = 0, updated_at = ?15
                 WHERE id = ?16",
                params![
                    input.folder_id,
                    input.filename,
                    input.ext,
                    input.media_type,
                    input.size,
                    input.mtime,
                    input.md5,
                    input.quick_hash,
                    input.width,
                    input.height,
                    input.duration_sec,
                    input.video_codec,
                    input.audio_codec,
                    input.episode_num,
                    ts,
                    id
                ],
            )?;
            Ok(id)
        } else {
            self.conn.execute(
                "INSERT INTO files (
                    root_id, folder_id, rel_path, filename, ext, media_type,
                    size, mtime, md5, quick_hash, width, height,
                    duration_sec, video_codec, audio_codec, episode_num,
                    missing, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 0, ?17, ?17)",
                params![
                    input.root_id,
                    input.folder_id,
                    input.rel_path,
                    input.filename,
                    input.ext,
                    input.media_type,
                    input.size,
                    input.mtime,
                    input.md5,
                    input.quick_hash,
                    input.width,
                    input.height,
                    input.duration_sec,
                    input.video_codec,
                    input.audio_codec,
                    input.episode_num,
                    ts
                ],
            )?;
            Ok(self.conn.last_insert_rowid())
        }
    }

    pub fn update_file_md5(&self, file_id: i64, md5: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE files SET md5 = ?1, updated_at = ?2 WHERE id = ?3",
            params![md5, now_ts(), file_id],
        )?;
        Ok(())
    }

    pub fn update_file_quick_hash(&self, file_id: i64, quick_hash: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE files SET quick_hash = ?1, updated_at = ?2 WHERE id = ?3",
            params![quick_hash, now_ts(), file_id],
        )?;
        Ok(())
    }

    /// Prune folders that no longer exist on disk (and have no active files),
    /// plus empty non-series folders with no tags/children.
    pub fn prune_empty_folders(&self, root_id: i64) -> Result<usize> {
        let root_path: Option<String> = self
            .conn
            .query_row(
                "SELECT path FROM roots WHERE id = ?1",
                params![root_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(root_path) = root_path else {
            return Ok(0);
        };

        let mut total_deleted = 0usize;

        // 1. Delete folders whose physical directory no longer exists on disk and hold no active files
        // Sort deepest-first so children are removed cleanly before parents
        let mut stmt = self.conn.prepare(
            "SELECT id, rel_path FROM folders
             WHERE root_id = ?1
               AND rel_path != ''
               AND id NOT IN (SELECT DISTINCT folder_id FROM files WHERE missing = 0)
             ORDER BY LENGTH(rel_path) DESC",
        )?;
        let candidates: Vec<(i64, String)> = stmt
            .query_map(params![root_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);

        for (fid, rel_path) in candidates {
            let abs = join_root_rel(&root_path, &rel_path);
            if !abs.is_dir() {
                let has_child: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM folders WHERE parent_id = ?1",
                    params![fid],
                    |r| r.get(0),
                )?;
                if has_child == 0 {
                    total_deleted += self
                        .conn
                        .execute("DELETE FROM folders WHERE id = ?1", params![fid])?;
                }
            }
        }

        // 2. Also prune remaining empty non-series, untagged leaf folders
        loop {
            let deleted = self.conn.execute(
                "DELETE FROM folders
                 WHERE root_id = ?1
                   AND rel_path != ''
                   AND is_series = 0
                   AND id NOT IN (SELECT DISTINCT folder_id FROM files WHERE missing = 0)
                   AND id NOT IN (SELECT DISTINCT parent_id FROM folders WHERE parent_id IS NOT NULL)
                   AND id NOT IN (SELECT DISTINCT folder_id FROM folder_tags)",
                params![root_id],
            )?;
            total_deleted += deleted;
            if deleted == 0 {
                break;
            }
        }
        Ok(total_deleted)
    }

    /// Execute hundreds of file/folder tag & series updates inside a single SQLite transaction
    pub fn apply_batch(&mut self, batch: &BatchOp) -> Result<BatchResult> {
        let tx = self.conn.transaction()?;
        let ts = now_ts();
        let mut res = BatchResult::default();

        let ensure_tag_tx = |tx: &rusqlite::Transaction<'_>, dim: &str, name: &str| -> Result<i64> {
            if let Some(id) = tx
                .query_row(
                    "SELECT id FROM tags WHERE dimension = ?1 AND name = ?2",
                    params![dim, name],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
            {
                return Ok(id);
            }
            tx.execute(
                "INSERT INTO tags (dimension, name) VALUES (?1, ?2)",
                params![dim, name],
            )?;
            Ok(tx.last_insert_rowid())
        };

        for op in &batch.folder_tags {
            if let Some(is_s) = op.is_series {
                tx.execute(
                    "UPDATE folders SET is_series = ?1, series_override = 1 WHERE id = ?2",
                    params![if is_s { 1 } else { 0 }, op.folder_id],
                )?;
            }
            for raw in &op.add {
                let (dim, name) = parse_tag_spec(raw)?;
                let tid = ensure_tag_tx(&tx, &dim, &name)?;
                tx.execute(
                    "INSERT INTO folder_tags (folder_id, tag_id, source, created_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(folder_id, tag_id) DO UPDATE SET
                       source = CASE WHEN folder_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                    params![op.folder_id, tid, op.source, ts],
                )?;
            }
            for raw in &op.remove {
                let (dim, name) = parse_tag_spec(raw)?;
                tx.execute(
                    "DELETE FROM folder_tags
                     WHERE folder_id = ?1
                       AND tag_id IN (SELECT id FROM tags WHERE dimension = ?2 AND name = ?3)",
                    params![op.folder_id, dim, name],
                )?;
            }
            res.folders_updated += 1;
        }

        for op in &batch.file_tags {
            for raw in &op.add {
                let (dim, name) = parse_tag_spec(raw)?;
                let tid = ensure_tag_tx(&tx, &dim, &name)?;
                tx.execute(
                    "INSERT INTO file_tags (file_id, tag_id, source, created_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(file_id, tag_id) DO UPDATE SET
                       source = CASE WHEN file_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                    params![op.file_id, tid, op.source, ts],
                )?;
            }
            for raw in &op.remove {
                let (dim, name) = parse_tag_spec(raw)?;
                tx.execute(
                    "DELETE FROM file_tags
                     WHERE file_id = ?1
                       AND tag_id IN (SELECT id FROM tags WHERE dimension = ?2 AND name = ?3)",
                    params![op.file_id, dim, name],
                )?;
            }
            res.files_updated += 1;
        }

        tx.execute(
            "DELETE FROM tags
             WHERE id NOT IN (SELECT DISTINCT tag_id FROM file_tags)
               AND id NOT IN (SELECT DISTINCT tag_id FROM folder_tags)",
            [],
        )?;
        tx.commit()?;
        Ok(res)
    }

    pub fn ensure_tag(&self, dimension: &str, name: &str) -> Result<i64> {
        if let Some(id) = self
            .conn
            .query_row(
                "SELECT id FROM tags WHERE dimension = ?1 AND name = ?2",
                params![dimension, name],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            return Ok(id);
        }
        self.conn.execute(
            "INSERT INTO tags (dimension, name) VALUES (?1, ?2)",
            params![dimension, name],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn add_file_tags(&self, file_id: i64, raw_tags: &[String], source: &str) -> Result<Vec<i64>> {
        let exists: Option<i64> = self
            .conn
            .query_row("SELECT id FROM files WHERE id = ?1", params![file_id], |r| r.get(0))
            .optional()?;
        if exists.is_none() {
            return Err(anyhow!("File ID {} not found", file_id));
        }

        let ts = now_ts();
        let mut ids = Vec::new();
        for raw in raw_tags {
            let (dim, name) = parse_tag_spec(raw)?;
            let tag_id = self.ensure_tag(&dim, &name)?;
            // 保护人工标签不被 ai 覆盖 source
            self.conn.execute(
                "INSERT INTO file_tags (file_id, tag_id, source, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(file_id, tag_id) DO UPDATE SET
                   source = CASE WHEN file_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                params![file_id, tag_id, source, ts],
            )?;
            ids.push(tag_id);
        }
        Ok(ids)
    }

    pub fn remove_file_tag(&self, file_id: i64, raw_tag: &str) -> Result<()> {
        let (dim, name) = parse_tag_spec(raw_tag)?;
        self.conn.execute(
            "DELETE FROM file_tags
             WHERE file_id = ?1
               AND tag_id IN (SELECT id FROM tags WHERE dimension = ?2 AND name = ?3)",
            params![file_id, dim, name],
        )?;
        Ok(())
    }

    pub fn remove_file_tag_by_id(&self, file_id: i64, tag_id: i64) -> Result<()> {
        self.conn.execute(
            "DELETE FROM file_tags WHERE file_id = ?1 AND tag_id = ?2",
            params![file_id, tag_id],
        )?;
        Ok(())
    }

    pub fn add_folder_tags(
        &self,
        folder_id: i64,
        raw_tags: &[String],
        source: &str,
    ) -> Result<Vec<i64>> {
        let exists: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM folders WHERE id = ?1",
                params![folder_id],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(anyhow!("Folder ID {} not found", folder_id));
        }

        let ts = now_ts();
        let mut ids = Vec::new();
        for raw in raw_tags {
            let (dim, name) = parse_tag_spec(raw)?;
            let tag_id = self.ensure_tag(&dim, &name)?;
            self.conn.execute(
                "INSERT INTO folder_tags (folder_id, tag_id, source, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(folder_id, tag_id) DO UPDATE SET
                   source = CASE WHEN folder_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                params![folder_id, tag_id, source, ts],
            )?;
            ids.push(tag_id);
        }
        Ok(ids)
    }

    pub fn remove_folder_tag_by_id(&self, folder_id: i64, tag_id: i64) -> Result<()> {
        self.conn.execute(
            "DELETE FROM folder_tags WHERE folder_id = ?1 AND tag_id = ?2",
            params![folder_id, tag_id],
        )?;
        Ok(())
    }

    pub fn remove_folder_tag(&self, folder_id: i64, raw_tag: &str) -> Result<()> {
        let (dim, name) = parse_tag_spec(raw_tag)?;
        self.conn.execute(
            "DELETE FROM folder_tags
             WHERE folder_id = ?1
               AND tag_id IN (SELECT id FROM tags WHERE dimension = ?2 AND name = ?3)",
            params![folder_id, dim, name],
        )?;
        Ok(())
    }

    pub fn delete_unused_tags(&self) -> Result<usize> {
        let n = self.conn.execute(
            "DELETE FROM tags
             WHERE id NOT IN (SELECT DISTINCT tag_id FROM file_tags)
               AND id NOT IN (SELECT DISTINCT tag_id FROM folder_tags)",
            [],
        )?;
        Ok(n)
    }

    pub fn get_file_abs_path(&self, file_id: i64) -> Result<Option<PathBuf>> {
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT r.path, f.rel_path
                 FROM files f
                 JOIN roots r ON r.id = f.root_id
                 WHERE f.id = ?1",
                params![file_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.map(|(root, rel)| join_root_rel(&root, &rel)))
    }

    pub fn get_file_thumb_info(&self, file_id: i64) -> Result<Option<(PathBuf, String, Option<f64>)>> {
        let row: Option<(String, String, String, Option<f64>)> = self
            .conn
            .query_row(
                "SELECT r.path, f.rel_path, f.media_type, f.duration_sec
                 FROM files f
                 JOIN roots r ON r.id = f.root_id
                 WHERE f.id = ?1",
                params![file_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        Ok(row.map(|(root, rel, mt, dur)| (join_root_rel(&root, &rel), mt, dur)))
    }

    pub fn get_folder_abs_path(&self, folder_id: i64) -> Result<Option<PathBuf>> {
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT r.path, d.rel_path
                 FROM folders d
                 JOIN roots r ON r.id = d.root_id
                 WHERE d.id = ?1",
                params![folder_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.map(|(root, rel)| join_root_rel(&root, &rel)))
    }

    /// Load in-memory query indices scoped optionally to a single root_id
    fn load_context(&self, root_id: Option<i64>) -> Result<QueryContext> {
        let mut root_paths: HashMap<i64, String> = HashMap::new();
        let mut root_names: HashMap<i64, String> = HashMap::new();
        let mut root_auto_aspect: HashMap<i64, bool> = HashMap::new();
        let mut root_dim_order: HashMap<i64, HashMap<String, usize>> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT id, path, name, auto_aspect, dim_order FROM roots")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get::<_, String>(4)?,
                ))
            })?;
            for row in rows {
                let (id, p, name, auto_aspect, dim_json) = row?;
                root_paths.insert(id, p);
                root_names.insert(id, name);
                root_auto_aspect.insert(id, auto_aspect);
                let order_vec: Vec<String> = serde_json::from_str(&dim_json).unwrap_or_default();
                let mut rank_map = HashMap::with_capacity(order_vec.len());
                for (idx, dim) in order_vec.into_iter().enumerate() {
                    rank_map.entry(dim).or_insert(idx);
                }
                root_dim_order.insert(id, rank_map);
            }
        }

        let mut folders_map: HashMap<i64, FolderRaw> = HashMap::new();
        {
            let map_folder = |r: &rusqlite::Row<'_>| -> rusqlite::Result<FolderRaw> {
                Ok(FolderRaw {
                    id: r.get(0)?,
                    root_id: r.get(1)?,
                    parent_id: r.get(2)?,
                    rel_path: r.get(3)?,
                    name: r.get(4)?,
                    is_series: r.get::<_, i64>(5)? != 0,
                })
            };
            if let Some(rid) = root_id {
                let mut stmt = self.conn.prepare(
                    "SELECT id, root_id, parent_id, rel_path, name, is_series FROM folders WHERE root_id = ?1",
                )?;
                for row in stmt.query_map(params![rid], map_folder)? {
                    let f = row?;
                    folders_map.insert(f.id, f);
                }
            } else {
                let mut stmt = self.conn.prepare(
                    "SELECT id, root_id, parent_id, rel_path, name, is_series FROM folders",
                )?;
                for row in stmt.query_map([], map_folder)? {
                    let f = row?;
                    folders_map.insert(f.id, f);
                }
            }
        }

        let mut tags_map: HashMap<i64, (String, String, String)> = HashMap::new();
        let mut full_to_tag_id: HashMap<String, i64> = HashMap::new();
        {
            let mut stmt = self.conn.prepare("SELECT id, dimension, name FROM tags")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (id, d, n) = row?;
                let full = format_tag_full(&d, &n);
                full_to_tag_id.insert(full.clone(), id);
                tags_map.insert(id, (d, n, full));
            }
        }
        full_to_tag_id.insert(
            format_tag_full(AUTO_ASPECT_DIM, "landscape"),
            ASPECT_ID_LANDSCAPE,
        );
        full_to_tag_id.insert(
            format_tag_full(AUTO_ASPECT_DIM, "portrait"),
            ASPECT_ID_PORTRAIT,
        );
        full_to_tag_id.insert(
            format_tag_full(AUTO_ASPECT_DIM, "square"),
            ASPECT_ID_SQUARE,
        );

        let mut folder_own_tags: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
        {
            let map_ft = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(i64, i64, String)> {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            };
            if let Some(rid) = root_id {
                let mut stmt = self.conn.prepare(
                    "SELECT ft.folder_id, ft.tag_id, ft.source
                     FROM folder_tags ft
                     JOIN folders d ON d.id = ft.folder_id
                     WHERE d.root_id = ?1",
                )?;
                for row in stmt.query_map(params![rid], map_ft)? {
                    let (fid, tid, src) = row?;
                    folder_own_tags.entry(fid).or_default().push((tid, src));
                }
            } else {
                let mut stmt = self
                    .conn
                    .prepare("SELECT folder_id, tag_id, source FROM folder_tags")?;
                for row in stmt.query_map([], map_ft)? {
                    let (fid, tid, src) = row?;
                    folder_own_tags.entry(fid).or_default().push((tid, src));
                }
            }
        }

        let mut file_own_tags: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
        {
            let map_ft = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(i64, i64, String)> {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            };
            if let Some(rid) = root_id {
                let mut stmt = self.conn.prepare(
                    "SELECT ft.file_id, ft.tag_id, ft.source
                     FROM file_tags ft
                     JOIN files f ON f.id = ft.file_id
                     WHERE f.root_id = ?1 AND f.missing = 0",
                )?;
                for row in stmt.query_map(params![rid], map_ft)? {
                    let (fid, tid, src) = row?;
                    file_own_tags.entry(fid).or_default().push((tid, src));
                }
            } else {
                let mut stmt = self
                    .conn
                    .prepare("SELECT file_id, tag_id, source FROM file_tags")?;
                for row in stmt.query_map([], map_ft)? {
                    let (fid, tid, src) = row?;
                    file_own_tags.entry(fid).or_default().push((tid, src));
                }
            }
        }

        // Precompute ancestor chains (including self) & nearest series folder per folder
        let mut ancestors: HashMap<i64, Vec<i64>> = HashMap::with_capacity(folders_map.len());
        let mut nearest_series: HashMap<i64, Option<i64>> =
            HashMap::with_capacity(folders_map.len());
        for &fid in folders_map.keys() {
            let mut chain = Vec::new();
            let mut series_hit = None;
            let mut cur = Some(fid);
            let mut guard = 0;
            while let Some(c) = cur {
                chain.push(c);
                if let Some(f) = folders_map.get(&c) {
                    if series_hit.is_none() && f.is_series {
                        series_hit = Some(c);
                    }
                    cur = f.parent_id;
                } else {
                    break;
                }
                guard += 1;
                if guard > 128 {
                    break;
                }
            }
            ancestors.insert(fid, chain);
            nearest_series.insert(fid, series_hit);
        }

        Ok(QueryContext {
            root_paths,
            root_names,
            root_auto_aspect,
            root_dim_order,
            folders_map,
            tags_map,
            full_to_tag_id,
            folder_own_tags,
            file_own_tags,
            ancestors,
            nearest_series,
        })
    }

    pub fn list_folder_tree(&self, root_id: Option<i64>) -> Result<Vec<FolderEntry>> {
        let ctx = self.load_context(root_id)?;
        let agg = self.compute_folder_aggregates(&ctx, root_id)?;

        let mut list: Vec<FolderEntry> = ctx
            .folders_map
            .values()
            .filter(|f| root_id.map_or(true, |rid| f.root_id == rid))
            .map(|f| {
                let a = agg.get(&f.id);
                FolderEntry {
                    id: f.id,
                    root_id: f.root_id,
                    parent_id: f.parent_id,
                    rel_path: f.rel_path.clone(),
                    name: f.name.clone(),
                    is_series: f.is_series,
                    file_count: a.map(|x| x.file_count).unwrap_or(0),
                    total_size: a.map(|x| x.total_size).unwrap_or(0),
                    total_duration_sec: a.map(|x| x.total_duration_sec).unwrap_or(0.0),
                    cover_file_id: a.and_then(|x| x.cover_file_id),
                    tags: ctx.build_folder_badges(f.id),
                }
            })
            .collect();
        list.sort_by(|a, b| {
            a.root_id
                .cmp(&b.root_id)
                .then_with(|| natural_cmp(&a.rel_path, &b.rel_path))
        });
        Ok(list)
    }

    fn compute_folder_aggregates(
        &self,
        ctx: &QueryContext,
        root_id: Option<i64>,
    ) -> Result<HashMap<i64, FolderAgg>> {
        let mut agg: HashMap<i64, FolderAgg> = HashMap::new();
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(i64, i64, String, i64, Option<f64>, String)> {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        };
        let mut all_files: Vec<(i64, i64, String, i64, Option<f64>, String)> =
            if let Some(rid) = root_id {
                let mut stmt = self.conn.prepare(
                    "SELECT id, folder_id, media_type, size, duration_sec, filename
                     FROM files WHERE missing = 0 AND root_id = ?1",
                )?;
                stmt.query_map(params![rid], map_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            } else {
                let mut stmt = self.conn.prepare(
                    "SELECT id, folder_id, media_type, size, duration_sec, filename
                     FROM files WHERE missing = 0",
                )?;
                stmt.query_map([], map_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
        // Natural order so episode 1 is preferred as folder cover thumbnail
        all_files.sort_by(|a, b| natural_cmp(&a.5, &b.5));

        for (file_id, fid, media_type, size, dur, _) in all_files {
            let can_thumb = media_type == "video" || media_type == "image";
            if let Some(chain) = ctx.ancestors.get(&fid) {
                for &anc in chain {
                    let entry = agg.entry(anc).or_default();
                    entry.file_count += 1;
                    entry.total_size += size;
                    entry.total_duration_sec += dur.unwrap_or(0.0);
                    if can_thumb && entry.cover_file_id.is_none() {
                        entry.cover_file_id = Some(file_id);
                    }
                }
            }
        }
        Ok(agg)
    }

    pub fn list_tags_with_counts(&self, root_id: Option<i64>) -> Result<Vec<TagSummary>> {
        let ctx = self.load_context(root_id)?;
        let mut counts: HashMap<i64, usize> = HashMap::new();
        let mut used_in_root: HashSet<i64> = HashSet::new();
        let mut tag_buf: HashSet<i64> = HashSet::with_capacity(16);

        let mut process_row = |file_id: i64,
                               f_root_id: i64,
                               folder_id: i64,
                               width: Option<i64>,
                               height: Option<i64>| {
            ctx.collect_effective_tag_ids(file_id, folder_id, &mut tag_buf);
            for &tid in &tag_buf {
                *counts.entry(tid).or_default() += 1;
                used_in_root.insert(tid);
            }
            if ctx.root_auto_aspect.get(&f_root_id).copied().unwrap_or(false) {
                if let Some((aid, _)) = derive_aspect(width, height) {
                    *counts.entry(aid).or_default() += 1;
                    used_in_root.insert(aid);
                }
            }
        };

        let map_row = |r: &rusqlite::Row<'_>| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<i64>>(4)?,
            ))
        };

        if let Some(rid) = root_id {
            let mut stmt = self.conn.prepare(
                "SELECT id, root_id, folder_id, width, height FROM files WHERE missing = 0 AND root_id = ?1",
            )?;
            for row in stmt.query_map(params![rid], map_row)? {
                let (file_id, f_root_id, folder_id, width, height) = row?;
                process_row(file_id, f_root_id, folder_id, width, height);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT id, root_id, folder_id, width, height FROM files WHERE missing = 0",
            )?;
            for row in stmt.query_map([], map_row)? {
                let (file_id, f_root_id, folder_id, width, height) = row?;
                process_row(file_id, f_root_id, folder_id, width, height);
            }
        }

        // Also include tags attached directly to folders in this root (e.g. an empty folder just tagged)
        if let Some(rid) = root_id {
            for (fid, own_tags) in &ctx.folder_own_tags {
                if ctx.folders_map.get(fid).map(|f| f.root_id) == Some(rid) {
                    for &(tid, _) in own_tags {
                        used_in_root.insert(tid);
                    }
                }
            }
        }

        let mut out: Vec<TagSummary> = ctx
            .tags_map
            .iter()
            .filter(|(id, _)| root_id.is_none() || used_in_root.contains(*id))
            .map(|(&id, (dim, name, full))| TagSummary {
                id,
                dimension: dim.clone(),
                name: name.clone(),
                full: full.clone(),
                file_count: *counts.get(&id).unwrap_or(&0),
            })
            .collect();

        for aid in [ASPECT_ID_LANDSCAPE, ASPECT_ID_PORTRAIT, ASPECT_ID_SQUARE] {
            if let Some(&cnt) = counts.get(&aid) {
                if cnt > 0 {
                    if let Some(name) = aspect_info_by_id(aid) {
                        out.push(TagSummary {
                            id: aid,
                            dimension: AUTO_ASPECT_DIM.to_string(),
                            name: name.to_string(),
                            full: format_tag_full(AUTO_ASPECT_DIM, name),
                            file_count: cnt,
                        });
                    }
                }
            }
        }

        out.sort_by(|a, b| {
            ctx.dim_rank(root_id, &a.dimension)
                .cmp(&ctx.dim_rank(root_id, &b.dimension))
                .then_with(|| a.dimension.cmp(&b.dimension))
                .then_with(|| b.file_count.cmp(&a.file_count))
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(out)
    }

    pub fn browse(&self, filter: &FileFilter, thumbs_dir: &Path) -> Result<BrowseResult> {
        let ctx = self.load_context(filter.root_id)?;

        // Compute folder subtree set (always recursive for dynamic facet aggregation)
        let subtree_folders: Option<HashSet<i64>> = filter.folder_id.map(|target_fid| {
            ctx.ancestors
                .iter()
                .filter(|(_, chain)| chain.contains(&target_fid))
                .map(|(&fid, _)| fid)
                .collect()
        });

        let auto_aspect_active = match filter.root_id {
            Some(rid) => ctx.root_auto_aspect.get(&rid).copied().unwrap_or(false),
            None => ctx.root_auto_aspect.values().any(|&v| v),
        };

        // Parse tag filters into normalized "dimension:name" and resolve directly to integer tag IDs
        let required_tags: Vec<String> = filter
            .tags_all
            .iter()
            .filter_map(|t| normalize_filter_tag(t, auto_aspect_active))
            .collect();
        let excluded_tags: HashSet<String> = filter
            .tags_exclude
            .iter()
            .filter_map(|t| normalize_filter_tag(t, auto_aspect_active))
            .collect();

        let mut required_tag_ids: Vec<i64> = Vec::with_capacity(required_tags.len());
        let mut impossible_required = false;
        for req in &required_tags {
            if let Some(&tid) = ctx.full_to_tag_id.get(req) {
                required_tag_ids.push(tid);
            } else {
                // Requested tag does not exist in DB -> 0 files can match
                impossible_required = true;
                break;
            }
        }
        let excluded_tag_ids: Vec<i64> = excluded_tags
            .iter()
            .filter_map(|ex| ctx.full_to_tag_id.get(ex).copied())
            .collect();

        // Normalize dimension filters (supports @aspect / aspect / 画幅 / 畫幅 aliases)
        let normalize_dim = |raw: &str| -> Option<String> {
            let d = raw.trim();
            if d.is_empty() {
                return None;
            }
            let dl = d.to_ascii_lowercase();
            if dl == AUTO_ASPECT_DIM
                || (auto_aspect_active && matches!(dl.as_str(), "aspect" | "画幅" | "畫幅"))
            {
                Some(AUTO_ASPECT_DIM.to_string())
            } else {
                Some(d.to_string())
            }
        };

        // Dimensions that matched files MUST have at least one tag in (repeatable, AND across dims)
        let has_dim_names: Vec<String> = {
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for raw in &filter.has_dims {
                if let Some(d) = normalize_dim(raw) {
                    if seen.insert(d.clone()) {
                        out.push(d);
                    }
                }
            }
            out
        };
        let mut required_dim_tag_sets: Vec<HashSet<i64>> = Vec::with_capacity(has_dim_names.len());
        if !impossible_required && !has_dim_names.is_empty() {
            for target_dim in &has_dim_names {
                let mut ids = HashSet::new();
                if target_dim == AUTO_ASPECT_DIM {
                    ids.insert(ASPECT_ID_LANDSCAPE);
                    ids.insert(ASPECT_ID_PORTRAIT);
                    ids.insert(ASPECT_ID_SQUARE);
                } else {
                    for (&tid, (dim, _, _)) in &ctx.tags_map {
                        if dim == target_dim {
                            ids.insert(tid);
                        }
                    }
                }
                if ids.is_empty() {
                    impossible_required = true;
                    break;
                }
                required_dim_tag_sets.push(ids);
            }
        }

        // Dimensions that matched files must NOT have any tag in
        let missing_dim_names: HashSet<String> = filter
            .missing_dims
            .iter()
            .filter_map(|d| normalize_dim(d))
            .collect();
        let mut excluded_dim_tag_ids: HashSet<i64> = HashSet::new();
        if !missing_dim_names.is_empty() {
            for (&tid, (dim, _, _)) in &ctx.tags_map {
                if missing_dim_names.contains(dim) {
                    excluded_dim_tag_ids.insert(tid);
                }
            }
            if missing_dim_names.contains(AUTO_ASPECT_DIM) {
                excluded_dim_tag_ids.insert(ASPECT_ID_LANDSCAPE);
                excluded_dim_tag_ids.insert(ASPECT_ID_PORTRAIT);
                excluded_dim_tag_ids.insert(ASPECT_ID_SQUARE);
            }
        }

        let query_lower = filter
            .query
            .as_deref()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());

        let current_in_series = filter
            .folder_id
            .and_then(|fid| ctx.nearest_series.get(&fid).copied().flatten())
            .is_some();
        let do_collapse = filter.collapse_series && !current_in_series;

        // Single directory scan instead of N per-file NTFS stat() syscalls
        let thumb_ids = scan_existing_thumb_ids(thumbs_dir);

        let mut raw_standalone: Vec<FileRaw> = Vec::new();
        let mut series_accums: HashMap<i64, SeriesAccum> = HashMap::new();
        let mut facet_counts: HashMap<i64, usize> = HashMap::new();
        let mut tag_buf: HashSet<i64> = HashSet::with_capacity(16);

        if !impossible_required {
            let map_file = |r: &rusqlite::Row<'_>| -> rusqlite::Result<FileRaw> {
                Ok(FileRaw {
                    id: r.get(0)?,
                    root_id: r.get(1)?,
                    folder_id: r.get(2)?,
                    rel_path: r.get(3)?,
                    filename: r.get(4)?,
                    ext: r.get(5)?,
                    media_type: r.get(6)?,
                    size: r.get(7)?,
                    mtime: r.get(8)?,
                    md5: r.get(9)?,
                    width: r.get(10)?,
                    height: r.get(11)?,
                    duration_sec: r.get(12)?,
                    video_codec: r.get(13)?,
                    audio_codec: r.get(14)?,
                    episode_num: r.get(15)?,
                })
            };

            let all_rows: Vec<FileRaw> = if let Some(rid) = filter.root_id {
                let mut stmt = self.conn.prepare(
                    "SELECT id, root_id, folder_id, rel_path, filename, ext, media_type,
                            size, mtime, md5, width, height, duration_sec,
                            video_codec, audio_codec, episode_num
                     FROM files
                     WHERE missing = 0 AND root_id = ?1",
                )?;
                stmt.query_map(params![rid], map_file)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            } else {
                let mut stmt = self.conn.prepare(
                    "SELECT id, root_id, folder_id, rel_path, filename, ext, media_type,
                            size, mtime, md5, width, height, duration_sec,
                            video_codec, audio_codec, episode_num
                     FROM files
                     WHERE missing = 0",
                )?;
                stmt.query_map([], map_file)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };

            for f in all_rows {
                if let Some(ref set) = subtree_folders {
                    if !set.contains(&f.folder_id) {
                        continue;
                    }
                }

                // Collect integer effective tag IDs into reusable buffer (zero HashSet allocations)
                ctx.collect_effective_tag_ids(f.id, f.folder_id, &mut tag_buf);
                // Built-in auto-aspect never counts as a manual/AI tag for `untagged_only`
                if filter.untagged_only && !tag_buf.is_empty() {
                    continue;
                }

                let virtual_aspect = if ctx
                    .root_auto_aspect
                    .get(&f.root_id)
                    .copied()
                    .unwrap_or(false)
                {
                    derive_aspect(f.width, f.height)
                } else {
                    None
                };
                if let Some((aid, _)) = virtual_aspect {
                    tag_buf.insert(aid);
                }

                if !required_tag_ids.is_empty()
                    && !required_tag_ids.iter().all(|req| tag_buf.contains(req))
                {
                    continue;
                }
                if !required_dim_tag_sets.is_empty()
                    && !required_dim_tag_sets
                        .iter()
                        .all(|set| tag_buf.iter().any(|tid| set.contains(tid)))
                {
                    continue;
                }
                if !excluded_tag_ids.is_empty()
                    && excluded_tag_ids.iter().any(|ex| tag_buf.contains(ex))
                {
                    continue;
                }
                if !excluded_dim_tag_ids.is_empty()
                    && tag_buf.iter().any(|tid| excluded_dim_tag_ids.contains(tid))
                {
                    continue;
                }

                if let Some(ref q) = query_lower {
                    let in_name = f.filename.to_lowercase().contains(q);
                    let in_path = !in_name && f.rel_path.to_lowercase().contains(q);
                    let in_tag = !in_name
                        && !in_path
                        && tag_buf.iter().any(|&tid| {
                            if let Some((_, _, full)) = ctx.tags_map.get(&tid) {
                                full.to_lowercase().contains(q)
                            } else if let Some(aname) = aspect_info_by_id(tid) {
                                format_tag_full(AUTO_ASPECT_DIM, aname)
                                    .to_lowercase()
                                    .contains(q)
                            } else {
                                false
                            }
                        });
                    if !in_name && !in_path && !in_tag {
                        continue;
                    }
                }

                // Aggregate dynamic facet counts across all matching files in the active folder subtree
                for &tid in &tag_buf {
                    *facet_counts.entry(tid).or_default() += 1;
                }

                // When browsing a folder without recursion, only return direct child files in the main list
                if let Some(target_fid) = filter.folder_id {
                    if !filter.recursive && f.folder_id != target_fid {
                        continue;
                    }
                }

                if do_collapse {
                    if let Some(Some(sfid)) = ctx.nearest_series.get(&f.folder_id).copied() {
                        let has_thumb = thumb_ids.contains(&f.id);
                        let acc = series_accums.entry(sfid).or_default();
                        acc.episode_count += 1;
                        acc.total_size += f.size;
                        acc.total_duration_sec += f.duration_sec.unwrap_or(0.0);
                        // Pick first natural-ordered episode (preferring one with cached thumb) as cover
                        let replace_cover = match &acc.cover_choice {
                            None => true,
                            Some((best_has_thumb, best_name, _)) => {
                                (has_thumb && !*best_has_thumb)
                                    || (has_thumb == *best_has_thumb
                                        && natural_cmp(&f.filename, best_name)
                                            == std::cmp::Ordering::Less)
                            }
                        };
                        if replace_cover {
                            acc.cover_choice = Some((has_thumb, f.filename, f.id));
                        }
                        for &tid in &tag_buf {
                            if tid > 0 {
                                acc.tag_ids.insert(tid);
                            }
                        }
                        continue;
                    }
                }

                raw_standalone.push(f);
            }
        }

        // Natural & column sorting with Schwartzian precomputed episode keys (O(N) regex runs instead of O(N log N))
        let sort_key = filter.sort_by.as_deref().unwrap_or("episode");
        let desc = match filter.sort_dir.as_deref() {
            Some("desc") => true,
            Some("asc") => false,
            _ => matches!(sort_key, "mtime" | "size" | "duration" | "resolution"),
        };

        match sort_key {
            "mtime" => raw_standalone.sort_by(|a, b| {
                let ord = a.mtime.cmp(&b.mtime);
                if desc { ord.reverse() } else { ord }
            }),
            "size" => raw_standalone.sort_by(|a, b| {
                let ord = a.size.cmp(&b.size);
                if desc { ord.reverse() } else { ord }
            }),
            "duration" => raw_standalone.sort_by(|a, b| {
                let ord = a
                    .duration_sec
                    .unwrap_or(0.0)
                    .partial_cmp(&b.duration_sec.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal);
                if desc { ord.reverse() } else { ord }
            }),
            "resolution" => raw_standalone.sort_by(|a, b| {
                let pa = a.width.unwrap_or(0) * a.height.unwrap_or(0);
                let pb = b.width.unwrap_or(0) * b.height.unwrap_or(0);
                let ord = pa
                    .cmp(&pb)
                    .then_with(|| natural_cmp(&a.filename, &b.filename));
                if desc { ord.reverse() } else { ord }
            }),
            "name" => raw_standalone.sort_by(|a, b| {
                let ord = natural_cmp(&a.filename, &b.filename);
                if desc { ord.reverse() } else { ord }
            }),
            _ => {
                // Precompute episode_num once per file instead of inside comparator
                let mut keyed: Vec<(Option<f64>, FileRaw)> = raw_standalone
                    .into_iter()
                    .map(|f| {
                        let folder_name = ctx
                            .folders_map
                            .get(&f.folder_id)
                            .map(|d| d.name.as_str());
                        let ep = extract_episode_num_in_folder(&f.filename, folder_name)
                            .or(f.episode_num);
                        (ep, f)
                    })
                    .collect();
                keyed.sort_by(|(ea, a), (eb, b)| {
                    let ord = match (ea, eb) {
                        (Some(va), Some(vb)) => va
                            .partial_cmp(vb)
                            .unwrap_or(std::cmp::Ordering::Equal)
                            .then_with(|| natural_cmp(&a.filename, &b.filename)),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => natural_cmp(&a.filename, &b.filename),
                    };
                    if desc { ord.reverse() } else { ord }
                });
                raw_standalone = keyed.into_iter().map(|(_, f)| f).collect();
            }
        }

        let total_files = raw_standalone.len();
        let take_n = filter.limit.unwrap_or(total_files);
        let files: Vec<FileEntry> = raw_standalone
            .into_iter()
            .take(take_n)
            .map(|f| {
                let root_path = ctx
                    .root_paths
                    .get(&f.root_id)
                    .map(|s| s.as_str())
                    .unwrap_or("");
                let abs_path = join_root_rel(root_path, &f.rel_path)
                    .to_string_lossy()
                    .to_string();
                let has_thumb = thumb_ids.contains(&f.id);
                let folder_name = ctx
                    .folders_map
                    .get(&f.folder_id)
                    .map(|d| d.name.clone())
                    .unwrap_or_default();
                let tags = ctx.build_file_badges(f.id, f.folder_id);
                FileEntry {
                    id: f.id,
                    root_id: f.root_id,
                    folder_id: f.folder_id,
                    folder_name,
                    rel_path: f.rel_path,
                    abs_path,
                    filename: f.filename,
                    ext: f.ext,
                    media_type: f.media_type,
                    size: f.size,
                    mtime: f.mtime,
                    md5: f.md5,
                    width: f.width,
                    height: f.height,
                    duration_sec: f.duration_sec,
                    video_codec: f.video_codec,
                    audio_codec: f.audio_codec,
                    episode_num: f.episode_num,
                    has_thumb,
                    tags,
                }
            })
            .collect();

        // Build collapsed series cards from lightweight accumulators
        let mut series_cards: Vec<SeriesCard> = Vec::with_capacity(series_accums.len());
        if do_collapse {
            for (sfid, acc) in series_accums {
                if let Some(folder) = ctx.folders_map.get(&sfid) {
                    let cover_file_id = acc.cover_choice.map(|(_, _, id)| id);
                    let mut combined_tags = ctx.build_folder_badges(folder.id);
                    let mut seen: HashSet<i64> = combined_tags.iter().map(|b| b.id).collect();
                    for tid in acc.tag_ids {
                        if seen.insert(tid) {
                            if let Some((dim, name, full)) = ctx.tags_map.get(&tid) {
                                combined_tags.push(TagBadge {
                                    id: tid,
                                    dimension: dim.clone(),
                                    name: name.clone(),
                                    full: full.clone(),
                                    source: "manual".to_string(),
                                    inherited: false,
                                    inherited_from_folder_id: None,
                                    inherited_from_folder_name: None,
                                });
                            }
                        }
                    }
                    let f_root_id = Some(folder.root_id);
                    combined_tags.sort_by(|a, b| {
                        ctx.dim_rank(f_root_id, &a.dimension)
                            .cmp(&ctx.dim_rank(f_root_id, &b.dimension))
                            .then_with(|| a.dimension.cmp(&b.dimension))
                            .then_with(|| a.name.cmp(&b.name))
                    });
                    series_cards.push(SeriesCard {
                        folder_id: folder.id,
                        root_id: folder.root_id,
                        name: folder.name.clone(),
                        rel_path: folder.rel_path.clone(),
                        episode_count: acc.episode_count,
                        total_size: acc.total_size,
                        total_duration_sec: acc.total_duration_sec,
                        cover_file_id,
                        tags: combined_tags,
                    });
                }
            }
            series_cards.sort_by(|a, b| {
                let ord = match sort_key {
                    "size" => a.total_size.cmp(&b.total_size),
                    "duration" => a
                        .total_duration_sec
                        .partial_cmp(&b.total_duration_sec)
                        .unwrap_or(std::cmp::Ordering::Equal),
                    _ => natural_cmp(&a.name, &b.name),
                };
                if desc { ord.reverse() } else { ord }
            });
        }

        // Only compute folder aggregates when browsing inside a specific folder
        let folder_agg = if filter.folder_id.is_some() {
            self.compute_folder_aggregates(&ctx, filter.root_id)?
        } else {
            HashMap::new()
        };

        // 当前目录与面包屑 + 直接子文件夹（仅在无过滤条件且指定 folder_id 时返回子文件夹列表，像系统资源管理器一样）
        let current_folder = filter.folder_id.and_then(|fid| {
            ctx.folders_map.get(&fid).map(|f| {
                let a = folder_agg.get(&f.id);
                FolderEntry {
                    id: f.id,
                    root_id: f.root_id,
                    parent_id: f.parent_id,
                    rel_path: f.rel_path.clone(),
                    name: f.name.clone(),
                    is_series: f.is_series,
                    file_count: a.map(|x| x.file_count).unwrap_or(0),
                    total_size: a.map(|x| x.total_size).unwrap_or(0),
                    total_duration_sec: a.map(|x| x.total_duration_sec).unwrap_or(0.0),
                    cover_file_id: a.and_then(|x| x.cover_file_id),
                    tags: ctx.build_folder_badges(f.id),
                }
            })
        });

        let mut breadcrumbs = Vec::new();
        if let Some(fid) = filter.folder_id {
            if let Some(chain) = ctx.ancestors.get(&fid) {
                for &anc in chain.iter().rev() {
                    if let Some(f) = ctx.folders_map.get(&anc) {
                        let a = folder_agg.get(&f.id);
                        breadcrumbs.push(FolderEntry {
                            id: f.id,
                            root_id: f.root_id,
                            parent_id: f.parent_id,
                            rel_path: f.rel_path.clone(),
                            name: f.name.clone(),
                            is_series: f.is_series,
                            file_count: a.map(|x| x.file_count).unwrap_or(0),
                            total_size: a.map(|x| x.total_size).unwrap_or(0),
                            total_duration_sec: a.map(|x| x.total_duration_sec).unwrap_or(0.0),
                            cover_file_id: a.and_then(|x| x.cover_file_id),
                            tags: ctx.build_folder_badges(f.id),
                        });
                    }
                }
            }
        }

        let has_active_filter = query_lower.is_some()
            || !required_tags.is_empty()
            || !excluded_tags.is_empty()
            || !has_dim_names.is_empty()
            || !missing_dim_names.is_empty()
            || filter.untagged_only;

        let mut subfolders = Vec::new();
        if !filter.recursive && !has_active_filter {
            if let Some(fid) = filter.folder_id {
                for f in ctx.folders_map.values() {
                    if f.parent_id == Some(fid) {
                        let a = folder_agg.get(&f.id);
                        subfolders.push(FolderEntry {
                            id: f.id,
                            root_id: f.root_id,
                            parent_id: f.parent_id,
                            rel_path: f.rel_path.clone(),
                            name: f.name.clone(),
                            is_series: f.is_series,
                            file_count: a.map(|x| x.file_count).unwrap_or(0),
                            total_size: a.map(|x| x.total_size).unwrap_or(0),
                            total_duration_sec: a.map(|x| x.total_duration_sec).unwrap_or(0.0),
                            cover_file_id: a.and_then(|x| x.cover_file_id),
                            tags: ctx.build_folder_badges(f.id),
                        });
                    }
                }
                subfolders.sort_by(|a, b| {
                    let ord = match sort_key {
                        "size" => a.total_size.cmp(&b.total_size),
                        "duration" => a
                            .total_duration_sec
                            .partial_cmp(&b.total_duration_sec)
                            .unwrap_or(std::cmp::Ordering::Equal),
                        _ => natural_cmp(&a.name, &b.name),
                    };
                    if desc { ord.reverse() } else { ord }
                });
            }
        }

        // Build dynamic facets: all tags present on matching files, plus any actively selected/excluded tags
        // (and empty-folder own tags when browsing with no active filter)
        let mut active_filter_tags: HashSet<&str> = HashSet::new();
        for req in &required_tags {
            active_filter_tags.insert(req.as_str());
        }
        for ex in &excluded_tags {
            active_filter_tags.insert(ex.as_str());
        }

        let mut empty_folder_tag_ids: HashSet<i64> = HashSet::new();
        if !has_active_filter {
            for (fid, own_tags) in &ctx.folder_own_tags {
                let in_scope = match (&subtree_folders, filter.root_id) {
                    (Some(set), _) => set.contains(fid),
                    (None, Some(rid)) => ctx.folders_map.get(fid).map(|f| f.root_id) == Some(rid),
                    (None, None) => true,
                };
                if in_scope {
                    for &(tid, _) in own_tags {
                        empty_folder_tag_ids.insert(tid);
                    }
                }
            }
        }

        let mut facets: Vec<TagSummary> = ctx
            .tags_map
            .iter()
            .filter_map(|(&id, (dim, name, full))| {
                let count = *facet_counts.get(&id).unwrap_or(&0);
                if count > 0
                    || active_filter_tags.contains(full.as_str())
                    || empty_folder_tag_ids.contains(&id)
                {
                    Some(TagSummary {
                        id,
                        dimension: dim.clone(),
                        name: name.clone(),
                        full: full.clone(),
                        file_count: count,
                    })
                } else {
                    None
                }
            })
            .collect();

        for aid in [ASPECT_ID_LANDSCAPE, ASPECT_ID_PORTRAIT, ASPECT_ID_SQUARE] {
            if let Some(name) = aspect_info_by_id(aid) {
                let count = *facet_counts.get(&aid).unwrap_or(&0);
                let full = format_tag_full(AUTO_ASPECT_DIM, name);
                if count > 0 || active_filter_tags.contains(full.as_str()) {
                    facets.push(TagSummary {
                        id: aid,
                        dimension: AUTO_ASPECT_DIM.to_string(),
                        name: name.to_string(),
                        full,
                        file_count: count,
                    });
                }
            }
        }

        facets.sort_by(|a, b| {
            ctx.dim_rank(filter.root_id, &a.dimension)
                .cmp(&ctx.dim_rank(filter.root_id, &b.dimension))
                .then_with(|| a.dimension.cmp(&b.dimension))
                .then_with(|| b.file_count.cmp(&a.file_count))
                .then_with(|| a.name.cmp(&b.name))
        });

        Ok(BrowseResult {
            current_folder,
            breadcrumbs,
            subfolders,
            series_cards,
            files,
            total_files,
            facets,
        })
    }

    pub fn get_file_by_id(&self, file_id: i64, thumbs_dir: &Path) -> Result<Option<FileEntry>> {
        let raw = self
            .conn
            .query_row(
                "SELECT id, root_id, folder_id, rel_path, filename, ext, media_type,
                        size, mtime, md5, width, height, duration_sec,
                        video_codec, audio_codec, episode_num
                 FROM files WHERE id = ?1",
                params![file_id],
                |r| {
                    Ok(FileRaw {
                        id: r.get(0)?,
                        root_id: r.get(1)?,
                        folder_id: r.get(2)?,
                        rel_path: r.get(3)?,
                        filename: r.get(4)?,
                        ext: r.get(5)?,
                        media_type: r.get(6)?,
                        size: r.get(7)?,
                        mtime: r.get(8)?,
                        md5: r.get(9)?,
                        width: r.get(10)?,
                        height: r.get(11)?,
                        duration_sec: r.get(12)?,
                        video_codec: r.get(13)?,
                        audio_codec: r.get(14)?,
                        episode_num: r.get(15)?,
                    })
                },
            )
            .optional()?;
        let Some(f) = raw else {
            return Ok(None);
        };
        let ctx = self.load_context(Some(f.root_id))?;
        let root_path = ctx
            .root_paths
            .get(&f.root_id)
            .map(|s| s.as_str())
            .unwrap_or("");
        let abs_path = join_root_rel(root_path, &f.rel_path)
            .to_string_lossy()
            .to_string();
        let has_thumb = thumbs_dir.join(format!("{}.jpg", f.id)).exists();
        let tags = ctx.build_file_badges(f.id, f.folder_id);
        let folder_name = ctx
            .folders_map
            .get(&f.folder_id)
            .map(|d| d.name.clone())
            .unwrap_or_default();
        Ok(Some(FileEntry {
            id: f.id,
            root_id: f.root_id,
            folder_id: f.folder_id,
            folder_name,
            rel_path: f.rel_path,
            abs_path,
            filename: f.filename,
            ext: f.ext,
            media_type: f.media_type,
            size: f.size,
            mtime: f.mtime,
            md5: f.md5,
            width: f.width,
            height: f.height,
            duration_sec: f.duration_sec,
            video_codec: f.video_codec,
            audio_codec: f.audio_codec,
            episode_num: f.episode_num,
            has_thumb,
            tags,
        }))
    }

    pub fn stats(&self, root_id: Option<i64>) -> Result<StatsSummary> {
        let (root_count, folder_count, file_count): (i64, i64, i64) = match root_id {
            Some(rid) => {
                let rc: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM roots WHERE id = ?1",
                    params![rid],
                    |r| r.get(0),
                )?;
                let fc: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM folders WHERE root_id = ?1",
                    params![rid],
                    |r| r.get(0),
                )?;
                let flc: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM files WHERE missing = 0 AND root_id = ?1",
                    params![rid],
                    |r| r.get(0),
                )?;
                (rc, fc, flc)
            }
            None => {
                let rc: i64 =
                    self.conn
                        .query_row("SELECT COUNT(*) FROM roots", [], |r| r.get(0))?;
                let fc: i64 =
                    self.conn
                        .query_row("SELECT COUNT(*) FROM folders", [], |r| r.get(0))?;
                let flc: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM files WHERE missing = 0",
                    [],
                    |r| r.get(0),
                )?;
                (rc, fc, flc)
            }
        };

        let ctx = self.load_context(root_id)?;
        let mut untagged_count = 0usize;
        if let Some(rid) = root_id {
            let mut stmt = self
                .conn
                .prepare("SELECT id, folder_id FROM files WHERE missing = 0 AND root_id = ?1")?;
            let rows = stmt.query_map(params![rid], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (fid, did) = row?;
                if !ctx.has_any_tag(fid, did) {
                    untagged_count += 1;
                }
            }
        } else {
            let mut stmt = self
                .conn
                .prepare("SELECT id, folder_id FROM files WHERE missing = 0")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (fid, did) = row?;
                if !ctx.has_any_tag(fid, did) {
                    untagged_count += 1;
                }
            }
        }

        Ok(StatsSummary {
            root_count,
            folder_count,
            file_count,
            untagged_count,
        })
    }

    /// Run lint & integrity checks against configured tag rules and library health
    pub fn check_library(&self, root_id: Option<i64>, verify_disk: bool) -> Result<CheckReport> {
        let ctx = self.load_context(root_id)?;
        let rules = self.list_root_rules(root_id)?;
        let mut rules_by_root: HashMap<i64, Vec<TagRule>> = HashMap::new();
        for rule in rules {
            rules_by_root.entry(rule.root_id).or_default().push(rule);
        }

        let mut issues: Vec<CheckIssue> = Vec::new();
        let mut checked_files = 0usize;

        // 1. Report files already marked missing in DB
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, root_id, folder_id, rel_path FROM files WHERE missing = 1",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (fid, rid, did, rel_path) = row?;
                if let Some(target) = root_id {
                    if rid != target {
                        continue;
                    }
                }
                let root_name = ctx.root_names.get(&rid).cloned().unwrap_or_default();
                issues.push(CheckIssue {
                    severity: "warning".to_string(),
                    code: "missing_file".to_string(),
                    root_id: rid,
                    root_name,
                    file_id: Some(fid),
                    folder_id: Some(did),
                    rel_path,
                    dimension: None,
                    detail: "File was marked missing during the last scan".to_string(),
                });
            }
        }

        // 2. Inspect all active files
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, root_id, folder_id, rel_path, media_type, width, height, duration_sec
                 FROM files WHERE missing = 0",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                    r.get::<_, Option<f64>>(7)?,
                ))
            })?;

            for row in rows {
                let (fid, rid, did, rel_path, media_type, width, height, duration_sec) = row?;
                if let Some(target) = root_id {
                    if rid != target {
                        continue;
                    }
                }
                checked_files += 1;
                let root_name = ctx.root_names.get(&rid).cloned().unwrap_or_default();

                // Disk existence verification (optional)
                if verify_disk {
                    if let Some(root_path) = ctx.root_paths.get(&rid) {
                        if !join_root_rel(root_path, &rel_path).is_file() {
                            issues.push(CheckIssue {
                                severity: "warning".to_string(),
                                code: "missing_file".to_string(),
                                root_id: rid,
                                root_name: root_name.clone(),
                                file_id: Some(fid),
                                folder_id: Some(did),
                                rel_path: rel_path.clone(),
                                dimension: None,
                                detail: "Source file no longer exists on disk".to_string(),
                            });
                        }
                    }
                }

                // Unprobed / possibly corrupted video metadata
                if media_type == "video"
                    && (width.unwrap_or(0) <= 0
                        || height.unwrap_or(0) <= 0
                        || duration_sec.unwrap_or(0.0) <= 0.0)
                {
                    issues.push(CheckIssue {
                        severity: "warning".to_string(),
                        code: "unprobed_media".to_string(),
                        root_id: rid,
                        root_name: root_name.clone(),
                        file_id: Some(fid),
                        folder_id: Some(did),
                        rel_path: rel_path.clone(),
                        dimension: None,
                        detail: "Video is missing probed resolution or duration metadata"
                            .to_string(),
                    });
                }

                let badges = ctx.build_file_badges(fid, did);

                // Tag rules check for this root
                if let Some(root_rules) = rules_by_root.get(&rid) {
                    let mut by_dim: HashMap<&str, Vec<&str>> = HashMap::new();
                    for b in &badges {
                        by_dim
                            .entry(b.dimension.as_str())
                            .or_default()
                            .push(b.name.as_str());
                    }

                    for rule in root_rules {
                        let vals = by_dim.get(rule.dimension.as_str());
                        let count = vals.map(|v| v.len()).unwrap_or(0);

                        if rule.required && count == 0 {
                            issues.push(CheckIssue {
                                severity: "error".to_string(),
                                code: "missing_required_dimension".to_string(),
                                root_id: rid,
                                root_name: root_name.clone(),
                                file_id: Some(fid),
                                folder_id: Some(did),
                                rel_path: rel_path.clone(),
                                dimension: Some(rule.dimension.clone()),
                                detail: format!(
                                    "Missing required dimension '{}'",
                                    rule.dimension
                                ),
                            });
                        }

                        if rule.single && count > 1 {
                            let joined = vals.map(|v| v.join(", ")).unwrap_or_default();
                            issues.push(CheckIssue {
                                severity: "error".to_string(),
                                code: "duplicate_single_dimension".to_string(),
                                root_id: rid,
                                root_name: root_name.clone(),
                                file_id: Some(fid),
                                folder_id: Some(did),
                                rel_path: rel_path.clone(),
                                dimension: Some(rule.dimension.clone()),
                                detail: format!(
                                    "Dimension '{}' allows only 1 value, found: {}",
                                    rule.dimension, joined
                                ),
                            });
                        }

                        if !rule.allowed_values.is_empty() {
                            if let Some(vs) = vals {
                                for &v in vs {
                                    if !rule.allowed_values.iter().any(|a| a == v) {
                                        issues.push(CheckIssue {
                                            severity: "error".to_string(),
                                            code: "invalid_tag_value".to_string(),
                                            root_id: rid,
                                            root_name: root_name.clone(),
                                            file_id: Some(fid),
                                            folder_id: Some(did),
                                            rel_path: rel_path.clone(),
                                            dimension: Some(rule.dimension.clone()),
                                            detail: format!(
                                                "Invalid value '{}' for '{}' (allowed: {})",
                                                v,
                                                rule.dimension,
                                                rule.allowed_values.join(", ")
                                            ),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }

                // Redundant file-level tags already inherited from an ancestor folder
                if let Some(own_tags) = ctx.file_own_tags.get(&fid) {
                    if !own_tags.is_empty() {
                        let mut inherited_ids: HashSet<i64> = HashSet::new();
                        if let Some(chain) = ctx.ancestors.get(&did) {
                            for &anc in chain {
                                if let Some(ftags) = ctx.folder_own_tags.get(&anc) {
                                    for &(tid, _) in ftags {
                                        inherited_ids.insert(tid);
                                    }
                                }
                            }
                        }
                        for &(tid, _) in own_tags {
                            if inherited_ids.contains(&tid) {
                                if let Some((dim, name, _)) = ctx.tags_map.get(&tid) {
                                    issues.push(CheckIssue {
                                        severity: "warning".to_string(),
                                        code: "redundant_file_tag".to_string(),
                                        root_id: rid,
                                        root_name: root_name.clone(),
                                        file_id: Some(fid),
                                        folder_id: Some(did),
                                        rel_path: rel_path.clone(),
                                        dimension: Some(dim.clone()),
                                        detail: format!(
                                            "Tag '{}:{}' is already inherited from a parent folder",
                                            dim, name
                                        ),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }

        issues.sort_by(|a, b| {
            let sev_ord = |s: &str| if s == "error" { 0 } else { 1 };
            sev_ord(&a.severity)
                .cmp(&sev_ord(&b.severity))
                .then_with(|| a.root_id.cmp(&b.root_id))
                .then_with(|| a.rel_path.cmp(&b.rel_path))
                .then_with(|| a.code.cmp(&b.code))
        });

        let error_count = issues.iter().filter(|i| i.severity == "error").count();
        let warning_count = issues.iter().filter(|i| i.severity == "warning").count();

        Ok(CheckReport {
            checked_files,
            error_count,
            warning_count,
            issues,
        })
    }

    /// Automatically fix safe integrity issues:
    /// - Optionally verify active files on disk and mark absent ones missing
    /// - Prune missing file records (and clean up empty folders, orphan tags, and stale thumbnails)
    /// - Remove redundant file-level tags already inherited from an ancestor folder
    pub fn fix_library(
        &mut self,
        root_id: Option<i64>,
        opts: FixOptions,
        thumbs_dir: Option<&Path>,
    ) -> Result<FixReport> {
        let mut pruned_missing_files = 0usize;
        let mut removed_redundant_tags = 0usize;
        let mut pruned_folders = 0usize;
        let mut pruned_orphan_tags = 0usize;
        let mut affected_roots: HashSet<i64> = HashSet::new();
        let mut removed_file_ids: Vec<i64> = Vec::new();

        // 1. Optional disk verification: mark absent active files as missing
        if opts.verify_disk {
            let ctx = self.load_context(root_id)?;
            let mut stmt = self
                .conn
                .prepare("SELECT id, root_id, rel_path FROM files WHERE missing = 0")?;
            let active: Vec<(i64, i64, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);
            for (fid, rid, rel_path) in active {
                if let Some(target) = root_id {
                    if rid != target {
                        continue;
                    }
                }
                if let Some(root_path) = ctx.root_paths.get(&rid) {
                    if !join_root_rel(root_path, &rel_path).is_file() {
                        self.conn
                            .execute("UPDATE files SET missing = 1 WHERE id = ?1", params![fid])?;
                    }
                }
            }
        }

        // 2. Prune missing file records
        if opts.prune_missing {
            let mut stmt = self
                .conn
                .prepare("SELECT id, root_id FROM files WHERE missing = 1")?;
            let missing_rows: Vec<(i64, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);

            let tx = self.conn.transaction()?;
            for (fid, rid) in missing_rows {
                if let Some(target) = root_id {
                    if rid != target {
                        continue;
                    }
                }
                let n = tx.execute("DELETE FROM files WHERE id = ?1", params![fid])?;
                if n > 0 {
                    pruned_missing_files += n;
                    affected_roots.insert(rid);
                    removed_file_ids.push(fid);
                }
            }
            tx.commit()?;
        }

        // 3. Remove redundant file-level tags already inherited from ancestor folders
        if opts.remove_redundant {
            let ctx = self.load_context(root_id)?;
            let mut stmt = self
                .conn
                .prepare("SELECT id, root_id, folder_id FROM files WHERE missing = 0")?;
            let active_files: Vec<(i64, i64, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);

            let mut to_delete: Vec<(i64, i64)> = Vec::new();
            for (fid, rid, did) in active_files {
                if let Some(target) = root_id {
                    if rid != target {
                        continue;
                    }
                }
                let Some(own_tags) = ctx.file_own_tags.get(&fid) else {
                    continue;
                };
                if own_tags.is_empty() {
                    continue;
                }
                let mut inherited_ids: HashSet<i64> = HashSet::new();
                if let Some(chain) = ctx.ancestors.get(&did) {
                    for &anc in chain {
                        if let Some(ftags) = ctx.folder_own_tags.get(&anc) {
                            for &(tid, _) in ftags {
                                inherited_ids.insert(tid);
                            }
                        }
                    }
                }
                for &(tid, _) in own_tags {
                    if inherited_ids.contains(&tid) {
                        to_delete.push((fid, tid));
                    }
                }
            }

            if !to_delete.is_empty() {
                let tx = self.conn.transaction()?;
                for (fid, tid) in to_delete {
                    removed_redundant_tags += tx.execute(
                        "DELETE FROM file_tags WHERE file_id = ?1 AND tag_id = ?2",
                        params![fid, tid],
                    )?;
                }
                tx.commit()?;
            }
        }

        // 4. Prune empty folders & unreferenced orphan tags
        for rid in affected_roots {
            pruned_folders += self.prune_empty_folders(rid)?;
        }
        if pruned_missing_files > 0 || removed_redundant_tags > 0 {
            pruned_orphan_tags = self.conn.execute(
                "DELETE FROM tags
                 WHERE id NOT IN (SELECT DISTINCT tag_id FROM file_tags)
                   AND id NOT IN (SELECT DISTINCT tag_id FROM folder_tags)",
                [],
            )?;
        }

        // Best-effort cleanup of stale thumbnails for pruned files
        if let Some(tdir) = thumbs_dir {
            for fid in removed_file_ids {
                let thumb = tdir.join(format!("{}.jpg", fid));
                let _ = std::fs::remove_file(thumb);
            }
        }

        let remaining = self.check_library(root_id, false)?;
        Ok(FixReport {
            pruned_missing_files,
            removed_redundant_tags,
            pruned_folders,
            pruned_orphan_tags,
            remaining,
        })
    }
}

#[derive(Default)]
struct SeriesAccum {
    episode_count: usize,
    total_size: i64,
    total_duration_sec: f64,
    cover_choice: Option<(bool, String, i64)>,
    tag_ids: HashSet<i64>,
}

fn scan_existing_thumb_ids(thumbs_dir: &Path) -> HashSet<i64> {
    let mut set = HashSet::new();
    let Ok(rd) = std::fs::read_dir(thumbs_dir) else {
        return set;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        if let Some(s) = name.to_str() {
            if let Some(stem) = s.strip_suffix(".jpg") {
                if let Ok(id) = stem.parse::<i64>() {
                    set.insert(id);
                }
            }
        }
    }
    set
}

#[derive(Default)]
struct FolderAgg {
    file_count: i64,
    total_size: i64,
    total_duration_sec: f64,
    cover_file_id: Option<i64>,
}

struct FolderRaw {
    id: i64,
    root_id: i64,
    parent_id: Option<i64>,
    rel_path: String,
    name: String,
    is_series: bool,
}

struct FileRaw {
    id: i64,
    root_id: i64,
    folder_id: i64,
    rel_path: String,
    filename: String,
    ext: String,
    media_type: String,
    size: i64,
    mtime: i64,
    md5: Option<String>,
    width: Option<i64>,
    height: Option<i64>,
    duration_sec: Option<f64>,
    video_codec: Option<String>,
    audio_codec: Option<String>,
    episode_num: Option<f64>,
}

struct QueryContext {
    root_paths: HashMap<i64, String>,
    root_names: HashMap<i64, String>,
    root_auto_aspect: HashMap<i64, bool>,
    root_dim_order: HashMap<i64, HashMap<String, usize>>,
    folders_map: HashMap<i64, FolderRaw>,
    tags_map: HashMap<i64, (String, String, String)>,
    full_to_tag_id: HashMap<String, i64>,
    folder_own_tags: HashMap<i64, Vec<(i64, String)>>,
    file_own_tags: HashMap<i64, Vec<(i64, String)>>,
    ancestors: HashMap<i64, Vec<i64>>,
    nearest_series: HashMap<i64, Option<i64>>,
}

impl QueryContext {
    /// Dimension sort key: built-in `@aspect` always first `(0, 0)`,
    /// followed by configured root order `(1, idx)`, then remaining dimensions `(2, 0)`.
    fn dim_rank(&self, root_id: Option<i64>, dim: &str) -> (u8, usize) {
        if dim == AUTO_ASPECT_DIM {
            return (0, 0);
        }
        if let Some(rid) = root_id {
            if let Some(order_map) = self.root_dim_order.get(&rid) {
                if let Some(&idx) = order_map.get(dim) {
                    return (1, idx);
                }
            }
        }
        (2, 0)
    }

    fn sort_badges(&self, root_id: Option<i64>, badges: &mut [TagBadge]) {
        badges.sort_by(|a, b| {
            self.dim_rank(root_id, &a.dimension)
                .cmp(&self.dim_rank(root_id, &b.dimension))
                .then_with(|| a.dimension.cmp(&b.dimension))
                .then_with(|| a.name.cmp(&b.name))
        });
    }
    fn has_any_tag(&self, file_id: i64, folder_id: i64) -> bool {
        if let Some(own) = self.file_own_tags.get(&file_id) {
            if !own.is_empty() {
                return true;
            }
        }
        if let Some(chain) = self.ancestors.get(&folder_id) {
            for &anc in chain {
                if let Some(ftags) = self.folder_own_tags.get(&anc) {
                    if !ftags.is_empty() {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn collect_effective_tag_ids(&self, file_id: i64, folder_id: i64, out: &mut HashSet<i64>) {
        out.clear();
        if let Some(own) = self.file_own_tags.get(&file_id) {
            for &(tid, _) in own {
                out.insert(tid);
            }
        }
        if let Some(chain) = self.ancestors.get(&folder_id) {
            for &anc in chain {
                if let Some(ftags) = self.folder_own_tags.get(&anc) {
                    for &(tid, _) in ftags {
                        out.insert(tid);
                    }
                }
            }
        }
    }

    fn build_folder_badges(&self, folder_id: i64) -> Vec<TagBadge> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        if let Some(own) = self.folder_own_tags.get(&folder_id) {
            for (tid, src) in own {
                if seen.insert(*tid) {
                    if let Some((dim, name, full)) = self.tags_map.get(tid) {
                        out.push(TagBadge {
                            id: *tid,
                            dimension: dim.clone(),
                            name: name.clone(),
                            full: full.clone(),
                            source: src.clone(),
                            inherited: false,
                            inherited_from_folder_id: None,
                            inherited_from_folder_name: None,
                        });
                    }
                }
            }
        }
        // 继承自上级文件夹的标签
        if let Some(chain) = self.ancestors.get(&folder_id) {
            for &anc in chain.iter().skip(1) {
                if let Some(ftags) = self.folder_own_tags.get(&anc) {
                    let anc_name = self.folders_map.get(&anc).map(|f| f.name.clone());
                    for (tid, src) in ftags {
                        if seen.insert(*tid) {
                            if let Some((dim, name, full)) = self.tags_map.get(tid) {
                                out.push(TagBadge {
                                    id: *tid,
                                    dimension: dim.clone(),
                                    name: name.clone(),
                                    full: full.clone(),
                                    source: src.clone(),
                                    inherited: true,
                                    inherited_from_folder_id: Some(anc),
                                    inherited_from_folder_name: anc_name.clone(),
                                });
                            }
                        }
                    }
                }
            }
        }
        let root_id = self.folders_map.get(&folder_id).map(|f| f.root_id);
        self.sort_badges(root_id, &mut out);
        out
    }

    fn build_file_badges(&self, file_id: i64, folder_id: i64) -> Vec<TagBadge> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        if let Some(own) = self.file_own_tags.get(&file_id) {
            for (tid, src) in own {
                if seen.insert(*tid) {
                    if let Some((dim, name, full)) = self.tags_map.get(tid) {
                        out.push(TagBadge {
                            id: *tid,
                            dimension: dim.clone(),
                            name: name.clone(),
                            full: full.clone(),
                            source: src.clone(),
                            inherited: false,
                            inherited_from_folder_id: None,
                            inherited_from_folder_name: None,
                        });
                    }
                }
            }
        }
        if let Some(chain) = self.ancestors.get(&folder_id) {
            for &anc in chain {
                if let Some(ftags) = self.folder_own_tags.get(&anc) {
                    let anc_name = self.folders_map.get(&anc).map(|f| f.name.clone());
                    for (tid, src) in ftags {
                        if seen.insert(*tid) {
                            if let Some((dim, name, full)) = self.tags_map.get(tid) {
                                out.push(TagBadge {
                                    id: *tid,
                                    dimension: dim.clone(),
                                    name: name.clone(),
                                    full: full.clone(),
                                    source: src.clone(),
                                    inherited: true,
                                    inherited_from_folder_id: Some(anc),
                                    inherited_from_folder_name: anc_name.clone(),
                                });
                            }
                        }
                    }
                }
            }
        }
        let root_id = self.folders_map.get(&folder_id).map(|f| f.root_id);
        self.sort_badges(root_id, &mut out);
        out
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_lan_share_persists_round_trip() {
        let mut path = std::env::temp_dir();
        let unique = format!(
            "mtag_test_settings_{}_{}.sqlite",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        path.push(unique);

        {
            let db = Database::open(&path).unwrap();
            let initial = db.get_settings().unwrap();
            assert!(!initial.lan_share);

            let mut updated = initial.clone();
            updated.lan_share = true;
            let saved = db.update_settings(&updated).unwrap();
            assert!(saved.lan_share);
        }

        {
            let db = Database::open(&path).unwrap();
            let reloaded = db.get_settings().unwrap();
            assert!(reloaded.lan_share);

            let mut disabled = reloaded;
            disabled.lan_share = false;
            let saved = db.update_settings(&disabled).unwrap();
            assert!(!saved.lan_share);
        }

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }

    #[test]
    fn quick_hash_relocates_renamed_folder_and_preserves_tags() {
        use crate::scanner::{ScanOptions, scan_directory};
        use std::sync::Mutex;
        use std::sync::atomic::AtomicBool;

        let uniq = format!(
            "mtag_test_reloc_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let base = std::env::temp_dir().join(&uniq);
        let lib_dir = base.join("library");
        let thumbs_dir = base.join("thumbs");
        let db_path = base.join("mtag.sqlite");
        std::fs::create_dir_all(lib_dir.join("studio_a").join("old_album")).unwrap();
        std::fs::create_dir_all(&thumbs_dir).unwrap();

        let sample_bytes = vec![0x42u8; 256 * 1024];
        std::fs::write(
            lib_dir.join("studio_a").join("old_album").join("clip_01.mp4"),
            &sample_bytes,
        )
        .unwrap();

        let db_mutex = Mutex::new(Database::open(&db_path).unwrap());
        let cancel = AtomicBool::new(false);

        let r1 = scan_directory(&db_mutex, &lib_dir, &thumbs_dir, ScanOptions::default(), &cancel, None).unwrap();
        assert_eq!(r1.added, 1);

        let (orig_file_id, old_folder_id) = {
            let mut db = db_mutex.lock().unwrap();
            let folders = db.list_folder_tree(Some(r1.root_id)).unwrap();
            let album_fid = folders
                .iter()
                .find(|f| f.rel_path == "studio_a/old_album")
                .unwrap()
                .id;
            let browse = db
                .browse(
                    &FileFilter {
                        root_id: Some(r1.root_id),
                        limit: Some(50),
                        ..Default::default()
                    },
                    &thumbs_dir,
                )
                .unwrap();
            let fid = browse.files[0].id;
            db.apply_batch(&BatchOp {
                folder_tags: vec![BatchFolderTagOp {
                    folder_id: album_fid,
                    add: vec!["series:demo".to_string()],
                    remove: vec![],
                    is_series: Some(true),
                    source: "manual".to_string(),
                }],
                file_tags: vec![BatchFileTagOp {
                    file_id: fid,
                    add: vec!["rating:high".to_string()],
                    remove: vec![],
                    source: "manual".to_string(),
                }],
            })
            .unwrap();
            (fid, album_fid)
        };

        // Rename both the folder and the file on disk (no full MD5 enabled)
        std::fs::rename(
            lib_dir.join("studio_a").join("old_album"),
            lib_dir.join("studio_a").join("new_album"),
        )
        .unwrap();
        std::fs::rename(
            lib_dir.join("studio_a").join("new_album").join("clip_01.mp4"),
            lib_dir.join("studio_a").join("new_album").join("clip_renamed.mp4"),
        )
        .unwrap();

        let r2 = scan_directory(&db_mutex, &lib_dir, &thumbs_dir, ScanOptions::default(), &cancel, None).unwrap();
        assert_eq!(r2.added, 0);
        assert_eq!(r2.relocated, 1);

        {
            let db = db_mutex.lock().unwrap();
            let browse = db
                .browse(
                    &FileFilter {
                        root_id: Some(r1.root_id),
                        limit: Some(50),
                        ..Default::default()
                    },
                    &thumbs_dir,
                )
                .unwrap();
            assert_eq!(browse.files.len(), 1);
            let f = &browse.files[0];
            assert_eq!(f.id, orig_file_id);
            assert_eq!(f.rel_path, "studio_a/new_album/clip_renamed.mp4");
            let full_tags: HashSet<String> = f.tags.iter().map(|t| t.full.clone()).collect();
            assert!(full_tags.contains("rating:high"));
            assert!(full_tags.contains("series:demo"));

            let folders = db.list_folder_tree(Some(r1.root_id)).unwrap();
            assert!(!folders.iter().any(|fo| fo.id == old_folder_id));
            let new_fo = folders
                .iter()
                .find(|fo| fo.rel_path == "studio_a/new_album")
                .unwrap();
            assert!(new_fo.is_series);

            let check = db.check_library(Some(r1.root_id), false).unwrap();
            assert_eq!(check.error_count, 0);
            assert!(
                !check
                    .issues
                    .iter()
                    .any(|i| i.code == "missing_file" || i.code == "redundant_file_tag")
            );
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn fix_library_prunes_missing_and_redundant_tags() {
        use crate::scanner::{ScanOptions, scan_directory};
        use std::sync::Mutex;
        use std::sync::atomic::AtomicBool;

        let uniq = format!(
            "mtag_test_fix_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let base = std::env::temp_dir().join(&uniq);
        let lib_dir = base.join("library");
        let thumbs_dir = base.join("thumbs");
        let db_path = base.join("mtag.sqlite");
        std::fs::create_dir_all(lib_dir.join("cat_a")).unwrap();
        std::fs::create_dir_all(&thumbs_dir).unwrap();

        std::fs::write(lib_dir.join("cat_a").join("keep.mp4"), b"video_keep_data").unwrap();
        std::fs::write(lib_dir.join("cat_a").join("gone.mp4"), b"video_gone_data").unwrap();

        let db_mutex = Mutex::new(Database::open(&db_path).unwrap());
        let cancel = AtomicBool::new(false);
        let r1 = scan_directory(&db_mutex, &lib_dir, &thumbs_dir, ScanOptions::default(), &cancel, None).unwrap();
        assert_eq!(r1.added, 2);

        {
            let mut db = db_mutex.lock().unwrap();
            let folders = db.list_folder_tree(Some(r1.root_id)).unwrap();
            let cat_fid = folders.iter().find(|f| f.rel_path == "cat_a").unwrap().id;
            let browse = db
                .browse(
                    &FileFilter {
                        root_id: Some(r1.root_id),
                        limit: Some(50),
                        ..Default::default()
                    },
                    &thumbs_dir,
                )
                .unwrap();
            let keep_id = browse.files.iter().find(|f| f.filename == "keep.mp4").unwrap().id;
            // Deliberately add redundant file-level tag already on folder
            db.apply_batch(&BatchOp {
                folder_tags: vec![BatchFolderTagOp {
                    folder_id: cat_fid,
                    add: vec!["group:alpha".to_string()],
                    remove: vec![],
                    is_series: None,
                    source: "manual".to_string(),
                }],
                file_tags: vec![BatchFileTagOp {
                    file_id: keep_id,
                    add: vec!["group:alpha".to_string()],
                    remove: vec![],
                    source: "manual".to_string(),
                }],
            })
            .unwrap();
        }

        // Delete gone.mp4 and rescan -> creates 1 missing_file + 1 redundant_file_tag
        std::fs::remove_file(lib_dir.join("cat_a").join("gone.mp4")).unwrap();
        scan_directory(&db_mutex, &lib_dir, &thumbs_dir, ScanOptions::default(), &cancel, None).unwrap();

        {
            let mut db = db_mutex.lock().unwrap();
            let before = db.check_library(Some(r1.root_id), false).unwrap();
            assert!(before.issues.iter().any(|i| i.code == "missing_file"));
            assert!(before.issues.iter().any(|i| i.code == "redundant_file_tag"));

            let fixed = db
                .fix_library(Some(r1.root_id), FixOptions::default(), Some(&thumbs_dir))
                .unwrap();
            assert_eq!(fixed.pruned_missing_files, 1);
            assert_eq!(fixed.removed_redundant_tags, 1);
            assert!(!fixed.remaining.issues.iter().any(|i| i.code == "missing_file"));
            assert!(!fixed.remaining.issues.iter().any(|i| i.code == "redundant_file_tag"));
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn inherited_badges_report_source_folder_metadata() {
        use crate::scanner::{ScanOptions, scan_directory};
        use std::sync::Mutex;
        use std::sync::atomic::AtomicBool;

        let uniq = format!(
            "mtag_test_inh_src_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let base = std::env::temp_dir().join(&uniq);
        let lib_dir = base.join("library");
        let thumbs_dir = base.join("thumbs");
        let db_path = base.join("mtag.sqlite");
        std::fs::create_dir_all(lib_dir.join("group_a").join("album_b")).unwrap();
        std::fs::create_dir_all(&thumbs_dir).unwrap();
        std::fs::write(
            lib_dir.join("group_a").join("album_b").join("sample_01.mp4"),
            b"synthetic_video_bytes",
        )
        .unwrap();

        let db_mutex = Mutex::new(Database::open(&db_path).unwrap());
        let cancel = AtomicBool::new(false);
        let scan = scan_directory(&db_mutex, &lib_dir, &thumbs_dir, ScanOptions::default(), &cancel, None).unwrap();

        {
            let mut db = db_mutex.lock().unwrap();
            let folders = db.list_folder_tree(Some(scan.root_id)).unwrap();
            let group_id = folders.iter().find(|f| f.rel_path == "group_a").unwrap().id;
            let album_id = folders.iter().find(|f| f.rel_path == "group_a/album_b").unwrap().id;
            let browse = db
                .browse(
                    &FileFilter {
                        root_id: Some(scan.root_id),
                        limit: Some(50),
                        ..Default::default()
                    },
                    &thumbs_dir,
                )
                .unwrap();
            let file_id = browse.files[0].id;

            db.apply_batch(&BatchOp {
                folder_tags: vec![
                    BatchFolderTagOp {
                        folder_id: group_id,
                        add: vec!["creator:studio_x".to_string()],
                        remove: vec![],
                        is_series: None,
                        source: "manual".to_string(),
                    },
                    BatchFolderTagOp {
                        folder_id: album_id,
                        add: vec!["topic:alpha".to_string()],
                        remove: vec![],
                        is_series: None,
                        source: "manual".to_string(),
                    },
                ],
                file_tags: vec![BatchFileTagOp {
                    file_id,
                    add: vec!["rating:good".to_string()],
                    remove: vec![],
                    source: "manual".to_string(),
                }],
            })
            .unwrap();

            let file = db.get_file_by_id(file_id, &thumbs_dir).unwrap().unwrap();
            let creator = file.tags.iter().find(|t| t.full == "creator:studio_x").unwrap();
            assert!(creator.inherited);
            assert_eq!(creator.inherited_from_folder_id, Some(group_id));
            assert_eq!(creator.inherited_from_folder_name.as_deref(), Some("group_a"));

            let topic = file.tags.iter().find(|t| t.full == "topic:alpha").unwrap();
            assert!(topic.inherited);
            assert_eq!(topic.inherited_from_folder_id, Some(album_id));
            assert_eq!(topic.inherited_from_folder_name.as_deref(), Some("album_b"));

            let rating = file.tags.iter().find(|t| t.full == "rating:good").unwrap();
            assert!(!rating.inherited);
            assert_eq!(rating.inherited_from_folder_id, None);
            assert_eq!(rating.inherited_from_folder_name, None);

            // Folder badges also report ancestor source folder for inherited tags
            let updated_folders = db.list_folder_tree(Some(scan.root_id)).unwrap();
            let album = updated_folders.iter().find(|f| f.id == album_id).unwrap();
            let album_creator = album.tags.iter().find(|t| t.full == "creator:studio_x").unwrap();
            assert!(album_creator.inherited);
            assert_eq!(album_creator.inherited_from_folder_id, Some(group_id));
            assert_eq!(album_creator.inherited_from_folder_name.as_deref(), Some("group_a"));

            let album_topic = album.tags.iter().find(|t| t.full == "topic:alpha").unwrap();
            assert!(!album_topic.inherited);
            assert_eq!(album_topic.inherited_from_folder_id, None);
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn recursive_folder_browse_flattens_files_and_collapses_only_descendant_series() {
        use crate::scanner::{ScanOptions, scan_directory};
        use std::sync::Mutex;
        use std::sync::atomic::AtomicBool;

        let uniq = format!(
            "mtag_test_flat_browse_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let base = std::env::temp_dir().join(&uniq);
        let lib_dir = base.join("library");
        let thumbs_dir = base.join("thumbs");
        let db_path = base.join("mtag.sqlite");
        std::fs::create_dir_all(lib_dir.join("cat_a").join("sub_plain")).unwrap();
        std::fs::create_dir_all(lib_dir.join("cat_a").join("series_x").join("season_1")).unwrap();
        std::fs::create_dir_all(&thumbs_dir).unwrap();
        std::fs::write(lib_dir.join("cat_a").join("direct.mp4"), b"synthetic_1").unwrap();
        std::fs::write(
            lib_dir.join("cat_a").join("sub_plain").join("nested.mp4"),
            b"synthetic_2",
        )
        .unwrap();
        std::fs::write(
            lib_dir
                .join("cat_a")
                .join("series_x")
                .join("season_1")
                .join("ep01.mp4"),
            b"synthetic_3",
        )
        .unwrap();
        std::fs::write(
            lib_dir
                .join("cat_a")
                .join("series_x")
                .join("season_1")
                .join("ep02.mp4"),
            b"synthetic_4",
        )
        .unwrap();

        let db_mutex = Mutex::new(Database::open(&db_path).unwrap());
        let cancel = AtomicBool::new(false);
        let scan = scan_directory(
            &db_mutex,
            &lib_dir,
            &thumbs_dir,
            ScanOptions::default(),
            &cancel,
            None,
        )
        .unwrap();

        {
            let db = db_mutex.lock().unwrap();
            let folders = db.list_folder_tree(Some(scan.root_id)).unwrap();
            let cat_id = folders.iter().find(|f| f.rel_path == "cat_a").unwrap().id;
            let series_id = folders
                .iter()
                .find(|f| f.rel_path == "cat_a/series_x")
                .unwrap()
                .id;
            let season_id = folders
                .iter()
                .find(|f| f.rel_path == "cat_a/series_x/season_1")
                .unwrap()
                .id;
            db.set_folder_series(series_id, true).unwrap();
            db.set_folder_series(season_id, false).unwrap();

            // Parent folder (recursive + collapse): no subfolders, descendant series collapsed, plain files flattened
            let res_cat = db
                .browse(
                    &FileFilter {
                        root_id: Some(scan.root_id),
                        folder_id: Some(cat_id),
                        recursive: true,
                        collapse_series: true,
                        ..Default::default()
                    },
                    &thumbs_dir,
                )
                .unwrap();
            assert!(res_cat.subfolders.is_empty());
            assert_eq!(res_cat.series_cards.len(), 1);
            assert_eq!(res_cat.series_cards[0].folder_id, series_id);
            assert_eq!(res_cat.series_cards[0].episode_count, 2);
            let mut file_names: Vec<&str> = res_cat.files.iter().map(|f| f.filename.as_str()).collect();
            file_names.sort();
            assert_eq!(file_names, vec!["direct.mp4", "nested.mp4"]);

            // Parent folder (recursive + uncollapsed): all 4 files flattened, no series cards or subfolders
            let res_cat_flat = db
                .browse(
                    &FileFilter {
                        root_id: Some(scan.root_id),
                        folder_id: Some(cat_id),
                        recursive: true,
                        collapse_series: false,
                        ..Default::default()
                    },
                    &thumbs_dir,
                )
                .unwrap();
            assert!(res_cat_flat.subfolders.is_empty());
            assert!(res_cat_flat.series_cards.is_empty());
            assert_eq!(res_cat_flat.files.len(), 4);

            // Entering the series folder shows its nested episodes flattened
            let res_series = db
                .browse(
                    &FileFilter {
                        root_id: Some(scan.root_id),
                        folder_id: Some(series_id),
                        recursive: true,
                        collapse_series: true,
                        ..Default::default()
                    },
                    &thumbs_dir,
                )
                .unwrap();
            assert!(res_series.subfolders.is_empty());
            assert!(res_series.series_cards.is_empty());
            assert_eq!(res_series.files.len(), 2);

            // Entering a non-series subfolder inside a series must NOT collapse back into its ancestor series
            let res_season = db
                .browse(
                    &FileFilter {
                        root_id: Some(scan.root_id),
                        folder_id: Some(season_id),
                        recursive: true,
                        collapse_series: true,
                        ..Default::default()
                    },
                    &thumbs_dir,
                )
                .unwrap();
            assert!(res_season.subfolders.is_empty());
            assert!(res_season.series_cards.is_empty());
            assert_eq!(res_season.files.len(), 2);
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}
