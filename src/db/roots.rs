use super::tags::AUTO_ASPECT_DIM;
use super::types::{RootEntry, TagRule};
use super::{Database, now_ts};
use anyhow::{Result, anyhow};
use rusqlite::{OptionalExtension, params};
use std::path::Path;

impl Database {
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
        // Ensure root folder node exists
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
}
