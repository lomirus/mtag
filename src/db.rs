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
                created_at INTEGER NOT NULL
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
            CREATE INDEX IF NOT EXISTS idx_files_missing ON files(missing);",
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
        self.get_settings()
    }

    pub fn add_or_get_root(&self, abs_path: &str, name: Option<&str>) -> Result<RootEntry> {
        if let Some(existing) = self
            .conn
            .query_row(
                "SELECT id, path, name, created_at, auto_aspect FROM roots WHERE path = ?1",
                params![abs_path],
                |r| {
                    Ok(RootEntry {
                        id: r.get(0)?,
                        path: r.get(1)?,
                        name: r.get(2)?,
                        created_at: r.get(3)?,
                        file_count: 0,
                        auto_aspect: r.get::<_, i64>(4)? != 0,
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
        self.get_root(root_id)?
            .ok_or_else(|| anyhow!("Root ID {} not found", root_id))
    }

    pub fn rename_root(&self, root_id: i64, new_name: &str) -> Result<RootEntry> {
        self.update_root(root_id, Some(new_name), None)
    }

    pub fn list_roots(&self) -> Result<Vec<RootEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT r.id, r.path, r.name, r.created_at,
                    (SELECT COUNT(*) FROM files f WHERE f.root_id = r.id AND f.missing = 0),
                    r.auto_aspect
             FROM roots r ORDER BY r.id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(RootEntry {
                id: r.get(0)?,
                path: r.get(1)?,
                name: r.get(2)?,
                created_at: r.get(3)?,
                file_count: r.get(4)?,
                auto_aspect: r.get::<_, i64>(5)? != 0,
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
                        r.auto_aspect
                 FROM roots r WHERE r.id = ?1",
                params![root_id],
                |r| {
                    Ok(RootEntry {
                        id: r.get(0)?,
                        path: r.get(1)?,
                        name: r.get(2)?,
                        created_at: r.get(3)?,
                        file_count: r.get(4)?,
                        auto_aspect: r.get::<_, i64>(5)? != 0,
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

    /// 检查已有文件是否未变动（size + mtime 一致），若一致直接恢复 missing=0 返回文件 ID
    pub fn touch_unchanged_file(
        &self,
        root_id: i64,
        folder_id: i64,
        rel_path: &str,
        size: i64,
        mtime: i64,
    ) -> Result<Option<(i64, Option<String>)>> {
        let existing: Option<(i64, i64, i64, Option<String>)> = self
            .conn
            .query_row(
                "SELECT id, size, mtime, md5 FROM files WHERE root_id = ?1 AND rel_path = ?2",
                params![root_id, rel_path],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((id, old_size, old_mtime, old_md5)) = existing {
            if old_size == size && old_mtime == mtime {
                self.conn.execute(
                    "UPDATE files SET missing = 0, folder_id = ?1 WHERE id = ?2",
                    params![folder_id, id],
                )?;
                return Ok(Some((id, old_md5)));
            }
        }
        Ok(None)
    }

    /// If an existing record in the same root with the same MD5 + size no longer exists at its old path, relocate it to preserve all tags
    pub fn try_relocate_by_md5(
        &self,
        md5: &str,
        size: i64,
        new_root_id: i64,
        new_folder_id: i64,
        new_rel_path: &str,
        new_filename: &str,
        new_mtime: i64,
        new_episode: Option<f64>,
    ) -> Result<Option<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.id, r.path, f.rel_path, f.missing
             FROM files f
             JOIN roots r ON r.id = f.root_id
             WHERE f.md5 = ?1 AND f.size = ?2 AND f.root_id = ?3
             ORDER BY f.missing DESC",
        )?;
        let candidates: Vec<(i64, String, String, i64)> = stmt
            .query_map(params![md5, size, new_root_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut chosen_id = None;
        for (id, root_path, rel_path, missing) in candidates {
            if missing != 0 || !join_root_rel(&root_path, &rel_path).exists() {
                chosen_id = Some(id);
                break;
            }
        }

        if let Some(old_id) = chosen_id {
            let ts = now_ts();
            self.conn.execute(
                "UPDATE files
                 SET root_id = ?1, folder_id = ?2, rel_path = ?3, filename = ?4,
                     mtime = ?5, episode_num = ?6, missing = 0, updated_at = ?7
                 WHERE id = ?8",
                params![
                    new_root_id,
                    new_folder_id,
                    new_rel_path,
                    new_filename,
                    new_mtime,
                    new_episode,
                    ts,
                    old_id
                ],
            )?;
            return Ok(Some(old_id));
        }
        Ok(None)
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
                     width = ?8, height = ?9,
                     duration_sec = ?10, video_codec = ?11, audio_codec = ?12,
                     episode_num = ?13, missing = 0, updated_at = ?14
                 WHERE id = ?15",
                params![
                    input.folder_id,
                    input.filename,
                    input.ext,
                    input.media_type,
                    input.size,
                    input.mtime,
                    input.md5,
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
                    size, mtime, md5, width, height,
                    duration_sec, video_codec, audio_codec, episode_num,
                    missing, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 0, ?16, ?16)",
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

    /// Load in-memory query indices: roots, folders, ancestor chains, and tag mappings
    fn load_context(&self) -> Result<QueryContext> {
        let mut root_paths: HashMap<i64, String> = HashMap::new();
        let mut root_names: HashMap<i64, String> = HashMap::new();
        let mut root_auto_aspect: HashMap<i64, bool> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT id, path, name, auto_aspect FROM roots")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)? != 0,
                ))
            })?;
            for row in rows {
                let (id, p, name, auto_aspect) = row?;
                root_paths.insert(id, p);
                root_names.insert(id, name);
                root_auto_aspect.insert(id, auto_aspect);
            }
        }

        let mut folders_map: HashMap<i64, FolderRaw> = HashMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, root_id, parent_id, rel_path, name, is_series FROM folders",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(FolderRaw {
                    id: r.get(0)?,
                    root_id: r.get(1)?,
                    parent_id: r.get(2)?,
                    rel_path: r.get(3)?,
                    name: r.get(4)?,
                    is_series: r.get::<_, i64>(5)? != 0,
                })
            })?;
            for row in rows {
                let f = row?;
                folders_map.insert(f.id, f);
            }
        }

        let mut tags_map: HashMap<i64, (String, String)> = HashMap::new();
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
                tags_map.insert(id, (d, n));
            }
        }

        let mut folder_own_tags: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT folder_id, tag_id, source FROM folder_tags")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (fid, tid, src) = row?;
                folder_own_tags.entry(fid).or_default().push((tid, src));
            }
        }

        let mut file_own_tags: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT file_id, tag_id, source FROM file_tags")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (fid, tid, src) = row?;
                file_own_tags.entry(fid).or_default().push((tid, src));
            }
        }

        // 计算每个文件夹的祖先链（包含自身）
        let mut ancestors: HashMap<i64, Vec<i64>> = HashMap::new();
        for &fid in folders_map.keys() {
            let mut chain = Vec::new();
            let mut cur = Some(fid);
            let mut guard = 0;
            while let Some(c) = cur {
                chain.push(c);
                cur = folders_map.get(&c).and_then(|f| f.parent_id);
                guard += 1;
                if guard > 128 {
                    break;
                }
            }
            ancestors.insert(fid, chain);
        }

        Ok(QueryContext {
            root_paths,
            root_names,
            root_auto_aspect,
            folders_map,
            tags_map,
            folder_own_tags,
            file_own_tags,
            ancestors,
        })
    }

    pub fn list_folder_tree(&self, root_id: Option<i64>) -> Result<Vec<FolderEntry>> {
        let ctx = self.load_context()?;
        let agg = self.compute_folder_aggregates(&ctx)?;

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

    fn compute_folder_aggregates(&self, ctx: &QueryContext) -> Result<HashMap<i64, FolderAgg>> {
        let mut agg: HashMap<i64, FolderAgg> = HashMap::new();
        let mut stmt = self.conn.prepare(
            "SELECT id, folder_id, media_type, size, duration_sec, filename
             FROM files WHERE missing = 0",
        )?;
        let mut all_files: Vec<(i64, i64, String, i64, Option<f64>, String)> = stmt
            .query_map([], |r| {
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
        let ctx = self.load_context()?;
        let mut counts: HashMap<i64, usize> = HashMap::new();
        let mut used_in_root: HashSet<i64> = HashSet::new();

        {
            let mut stmt = self.conn.prepare(
                "SELECT id, root_id, folder_id, width, height FROM files WHERE missing = 0",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                ))
            })?;
            for row in rows {
                let (file_id, f_root_id, folder_id, width, height) = row?;
                if let Some(rid) = root_id {
                    if f_root_id != rid {
                        continue;
                    }
                }
                let eff = ctx.effective_tag_ids(file_id, folder_id);
                for tid in eff {
                    *counts.entry(tid).or_default() += 1;
                    used_in_root.insert(tid);
                }
                if ctx.root_auto_aspect.get(&f_root_id).copied().unwrap_or(false) {
                    if let Some((aid, _)) = derive_aspect(width, height) {
                        *counts.entry(aid).or_default() += 1;
                        used_in_root.insert(aid);
                    }
                }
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
            .map(|(&id, (dim, name))| TagSummary {
                id,
                dimension: dim.clone(),
                name: name.clone(),
                full: format_tag_full(dim, name),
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
            a.dimension
                .cmp(&b.dimension)
                .then_with(|| b.file_count.cmp(&a.file_count))
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(out)
    }

    pub fn browse(&self, filter: &FileFilter, thumbs_dir: &Path) -> Result<BrowseResult> {
        let ctx = self.load_context()?;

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

        // Parse tag filters into normalized "dimension:name" (supports @aspect aliases)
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
        let query_lower = filter
            .query
            .as_deref()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());

        let mut stmt = self.conn.prepare(
            "SELECT id, root_id, folder_id, rel_path, filename, ext, media_type,
                    size, mtime, md5, width, height, duration_sec,
                    video_codec, audio_codec, episode_num
             FROM files
             WHERE missing = 0",
        )?;

        let mut matched_files: Vec<FileEntry> = Vec::new();
        let mut facet_counts: HashMap<i64, usize> = HashMap::new();
        let rows = stmt.query_map([], |r| {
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
        })?;

        for row in rows {
            let f = row?;
            if let Some(rid) = filter.root_id {
                if f.root_id != rid {
                    continue;
                }
            }
            if let Some(ref set) = subtree_folders {
                if !set.contains(&f.folder_id) {
                    continue;
                }
            }

            let badges = ctx.build_file_badges(f.id, f.folder_id);
            // Built-in auto-aspect never counts as a manual/AI tag for `untagged_only`
            if filter.untagged_only && !badges.is_empty() {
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
            let virtual_aspect_full =
                virtual_aspect.map(|(_, aname)| format_tag_full(AUTO_ASPECT_DIM, aname));

            let mut badge_full_set: HashSet<&str> =
                badges.iter().map(|b| b.full.as_str()).collect();
            if let Some(ref vfull) = virtual_aspect_full {
                badge_full_set.insert(vfull.as_str());
            }
            if !required_tags
                .iter()
                .all(|req| badge_full_set.contains(req.as_str()))
            {
                continue;
            }
            if !excluded_tags.is_empty()
                && excluded_tags
                    .iter()
                    .any(|ex| badge_full_set.contains(ex.as_str()))
            {
                continue;
            }

            if let Some(ref q) = query_lower {
                let in_name = f.filename.to_lowercase().contains(q);
                let in_path = f.rel_path.to_lowercase().contains(q);
                let in_tag = badges.iter().any(|b| b.full.to_lowercase().contains(q))
                    || virtual_aspect_full
                        .as_deref()
                        .map(|v| v.to_lowercase().contains(q))
                        .unwrap_or(false);
                if !in_name && !in_path && !in_tag {
                    continue;
                }
            }

            // Aggregate dynamic facet counts across all matching files in the active folder subtree
            for b in &badges {
                *facet_counts.entry(b.id).or_default() += 1;
            }
            if let Some((aid, _)) = virtual_aspect {
                *facet_counts.entry(aid).or_default() += 1;
            }

            // When browsing a folder without recursion, only return direct child files in the main list
            if let Some(target_fid) = filter.folder_id {
                if !filter.recursive && f.folder_id != target_fid {
                    continue;
                }
            }

            let root_path = ctx
                .root_paths
                .get(&f.root_id)
                .map(|s| s.as_str())
                .unwrap_or("");
            let abs_path = join_root_rel(root_path, &f.rel_path)
                .to_string_lossy()
                .to_string();
            let has_thumb = thumbs_dir.join(format!("{}.jpg", f.id)).exists();
            let folder_name = ctx
                .folders_map
                .get(&f.folder_id)
                .map(|d| d.name.clone())
                .unwrap_or_default();

            matched_files.push(FileEntry {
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
                tags: badges,
            });
        }

        // Natural & column sorting with asc/desc support
        let sort_key = filter.sort_by.as_deref().unwrap_or("episode");
        let desc = match filter.sort_dir.as_deref() {
            Some("desc") => true,
            Some("asc") => false,
            _ => matches!(sort_key, "mtime" | "size" | "duration" | "resolution"),
        };

        matched_files.sort_by(|a, b| {
            let ord = match sort_key {
                "mtime" => a.mtime.cmp(&b.mtime),
                "size" => a.size.cmp(&b.size),
                "duration" => a
                    .duration_sec
                    .unwrap_or(0.0)
                    .partial_cmp(&b.duration_sec.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal),
                "resolution" => {
                    let pa = a.width.unwrap_or(0) * a.height.unwrap_or(0);
                    let pb = b.width.unwrap_or(0) * b.height.unwrap_or(0);
                    pa.cmp(&pb)
                        .then_with(|| natural_cmp(&a.filename, &b.filename))
                }
                "name" => natural_cmp(&a.filename, &b.filename),
                _ => {
                    let ea = extract_episode_num_in_folder(&a.filename, Some(&a.folder_name))
                        .or(a.episode_num);
                    let eb = extract_episode_num_in_folder(&b.filename, Some(&b.folder_name))
                        .or(b.episode_num);
                    match (ea, eb) {
                        (Some(va), Some(vb)) => va
                            .partial_cmp(&vb)
                            .unwrap_or(std::cmp::Ordering::Equal)
                            .then_with(|| natural_cmp(&a.filename, &b.filename)),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => natural_cmp(&a.filename, &b.filename),
                    }
                }
            };
            if desc { ord.reverse() } else { ord }
        });

        // 剧集折叠：当处于非单剧集内部浏览且开启 collapse_series 时，把 is_series 文件夹里的文件折叠为剧集卡片
        let current_is_series = filter
            .folder_id
            .and_then(|fid| ctx.folders_map.get(&fid))
            .map(|f| f.is_series)
            .unwrap_or(false);

        let mut series_cards: Vec<SeriesCard> = Vec::new();
        let final_files: Vec<FileEntry>;
        if filter.collapse_series && !current_is_series {
            let mut series_groups: HashMap<i64, Vec<FileEntry>> = HashMap::new();
            let mut standalone: Vec<FileEntry> = Vec::new();
            for f in matched_files {
                // 查找文件所属最近的 is_series 祖先文件夹
                let series_fid = ctx.ancestors.get(&f.folder_id).and_then(|chain| {
                    chain
                        .iter()
                        .copied()
                        .find(|&fid| ctx.folders_map.get(&fid).map(|d| d.is_series).unwrap_or(false))
                });
                if let Some(sfid) = series_fid {
                    series_groups.entry(sfid).or_default().push(f);
                } else {
                    standalone.push(f);
                }
            }
            for (sfid, eps) in series_groups {
                if let Some(folder) = ctx.folders_map.get(&sfid) {
                    let cover_file_id = eps.iter().find(|e| e.has_thumb).or_else(|| eps.first()).map(|e| e.id);
                    let total_size = eps.iter().map(|e| e.size).sum();
                    let total_duration_sec = eps.iter().filter_map(|e| e.duration_sec).sum();
                    // Union folder's own tags with tags present on its episodes (for mixed-tag series)
                    let mut tag_seen: HashSet<i64> = HashSet::new();
                    let mut combined_tags: Vec<TagBadge> = Vec::new();
                    for b in ctx.build_folder_badges(folder.id) {
                        if tag_seen.insert(b.id) {
                            combined_tags.push(b);
                        }
                    }
                    for ep in &eps {
                        for b in &ep.tags {
                            if tag_seen.insert(b.id) {
                                combined_tags.push(b.clone());
                            }
                        }
                    }
                    combined_tags.sort_by(|a, b| a.full.cmp(&b.full));
                    series_cards.push(SeriesCard {
                        folder_id: folder.id,
                        root_id: folder.root_id,
                        name: folder.name.clone(),
                        rel_path: folder.rel_path.clone(),
                        episode_count: eps.len(),
                        total_size,
                        total_duration_sec,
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
            final_files = standalone;
        } else {
            final_files = matched_files;
        }

        let total_files = final_files.len();
        let files = if let Some(limit) = filter.limit {
            final_files.into_iter().take(limit).collect()
        } else {
            final_files
        };

        let folder_agg = self.compute_folder_aggregates(&ctx)?;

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
            || filter.untagged_only;

        let mut subfolders = Vec::new();
        if !has_active_filter {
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
            .filter_map(|(&id, (dim, name))| {
                let count = *facet_counts.get(&id).unwrap_or(&0);
                let full = format_tag_full(dim, name);
                if count > 0
                    || active_filter_tags.contains(full.as_str())
                    || empty_folder_tag_ids.contains(&id)
                {
                    Some(TagSummary {
                        id,
                        dimension: dim.clone(),
                        name: name.clone(),
                        full,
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
            a.dimension
                .cmp(&b.dimension)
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
        let ctx = self.load_context()?;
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
        Ok(raw.map(|f| {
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

        let ctx = self.load_context()?;
        let mut untagged_count = 0usize;
        {
            let mut stmt = self
                .conn
                .prepare("SELECT id, root_id, folder_id FROM files WHERE missing = 0")?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
            })?;
            for row in rows {
                let (fid, r_id, did) = row?;
                if let Some(rid) = root_id {
                    if r_id != rid {
                        continue;
                    }
                }
                if ctx.effective_tag_ids(fid, did).is_empty() {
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
        let ctx = self.load_context()?;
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
                                if let Some((dim, name)) = ctx.tags_map.get(&tid) {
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
    folders_map: HashMap<i64, FolderRaw>,
    tags_map: HashMap<i64, (String, String)>,
    folder_own_tags: HashMap<i64, Vec<(i64, String)>>,
    file_own_tags: HashMap<i64, Vec<(i64, String)>>,
    ancestors: HashMap<i64, Vec<i64>>,
}

impl QueryContext {
    fn effective_tag_ids(&self, file_id: i64, folder_id: i64) -> HashSet<i64> {
        let mut set = HashSet::new();
        if let Some(own) = self.file_own_tags.get(&file_id) {
            for &(tid, _) in own {
                set.insert(tid);
            }
        }
        if let Some(chain) = self.ancestors.get(&folder_id) {
            for &anc in chain {
                if let Some(ftags) = self.folder_own_tags.get(&anc) {
                    for &(tid, _) in ftags {
                        set.insert(tid);
                    }
                }
            }
        }
        set
    }

    fn build_folder_badges(&self, folder_id: i64) -> Vec<TagBadge> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        if let Some(own) = self.folder_own_tags.get(&folder_id) {
            for (tid, src) in own {
                if seen.insert(*tid) {
                    if let Some((dim, name)) = self.tags_map.get(tid) {
                        out.push(TagBadge {
                            id: *tid,
                            dimension: dim.clone(),
                            name: name.clone(),
                            full: format_tag_full(dim, name),
                            source: src.clone(),
                            inherited: false,
                        });
                    }
                }
            }
        }
        // 继承自上级文件夹的标签
        if let Some(chain) = self.ancestors.get(&folder_id) {
            for &anc in chain.iter().skip(1) {
                if let Some(ftags) = self.folder_own_tags.get(&anc) {
                    for (tid, src) in ftags {
                        if seen.insert(*tid) {
                            if let Some((dim, name)) = self.tags_map.get(tid) {
                                out.push(TagBadge {
                                    id: *tid,
                                    dimension: dim.clone(),
                                    name: name.clone(),
                                    full: format_tag_full(dim, name),
                                    source: src.clone(),
                                    inherited: true,
                                });
                            }
                        }
                    }
                }
            }
        }
        out.sort_by(|a, b| a.full.cmp(&b.full));
        out
    }

    fn build_file_badges(&self, file_id: i64, folder_id: i64) -> Vec<TagBadge> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        if let Some(own) = self.file_own_tags.get(&file_id) {
            for (tid, src) in own {
                if seen.insert(*tid) {
                    if let Some((dim, name)) = self.tags_map.get(tid) {
                        out.push(TagBadge {
                            id: *tid,
                            dimension: dim.clone(),
                            name: name.clone(),
                            full: format_tag_full(dim, name),
                            source: src.clone(),
                            inherited: false,
                        });
                    }
                }
            }
        }
        if let Some(chain) = self.ancestors.get(&folder_id) {
            for &anc in chain {
                if let Some(ftags) = self.folder_own_tags.get(&anc) {
                    for (tid, src) in ftags {
                        if seen.insert(*tid) {
                            if let Some((dim, name)) = self.tags_map.get(tid) {
                                out.push(TagBadge {
                                    id: *tid,
                                    dimension: dim.clone(),
                                    name: name.clone(),
                                    full: format_tag_full(dim, name),
                                    source: src.clone(),
                                    inherited: true,
                                });
                            }
                        }
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            a.inherited
                .cmp(&b.inherited)
                .then_with(|| a.full.cmp(&b.full))
        });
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
