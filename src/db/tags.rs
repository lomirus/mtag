use super::{Database, now_ts};
use anyhow::{Result, anyhow};
use rusqlite::{OptionalExtension, params};

pub const AUTO_ASPECT_DIM: &str = "@aspect";
pub(super) const ASPECT_ID_LANDSCAPE: i64 = -1;
pub(super) const ASPECT_ID_PORTRAIT: i64 = -2;
pub(super) const ASPECT_ID_SQUARE: i64 = -3;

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

pub(super) fn aspect_info_by_id(id: i64) -> Option<&'static str> {
    match id {
        ASPECT_ID_LANDSCAPE => Some("landscape"),
        ASPECT_ID_PORTRAIT => Some("portrait"),
        ASPECT_ID_SQUARE => Some("square"),
        _ => None,
    }
}

/// Normalize filter tag specs for built-in virtual aspect dimension (supports @aspect / aspect / 画幅 / 畫幅 aliases)
pub(super) fn normalize_filter_tag(raw: &str, auto_aspect_active: bool) -> Option<String> {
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

impl Database {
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
            // Protect manual tags from being overwritten by AI source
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
}
