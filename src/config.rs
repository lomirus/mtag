use anyhow::{Context, Result};
use directories::ProjectDirs;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub thumbs_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve(override_dir: Option<&Path>) -> Result<Self> {
        let data_dir = match override_dir {
            Some(p) => p.to_path_buf(),
            None => ProjectDirs::from("local", "mtag", "mtag")
                .map(|d| d.data_local_dir().to_path_buf())
                .context("Unable to resolve default local data directory; specify --data-dir")?,
        };
        let thumbs_dir = data_dir.join("thumbs");
        fs::create_dir_all(&data_dir)
            .with_context(|| format!("Failed to create data directory: {}", data_dir.display()))?;
        fs::create_dir_all(&thumbs_dir)
            .with_context(|| format!("Failed to create thumbnails directory: {}", thumbs_dir.display()))?;

        Ok(Self {
            db_path: data_dir.join("mtag.sqlite"),
            data_dir,
            thumbs_dir,
        })
    }
}

/// 将文件系统路径统一为正斜杠相对路径，便于跨平台存储和查询
pub fn normalize_rel_path(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for comp in path.components() {
        let s = comp.as_os_str().to_string_lossy();
        if !s.is_empty() && s != "." {
            parts.push(s.to_string());
        }
    }
    parts.join("/")
}

/// 标准化绝对路径（去掉 Windows 下的 \\?\ 前缀，保持可读且跨工具一致）
pub fn normalize_abs_path(path: &Path) -> Result<String> {
    let canonical = fs::canonicalize(path)
        .with_context(|| format!("Path does not exist or is inaccessible: {}", path.display()))?;
    let s = canonical.to_string_lossy().to_string();
    #[cfg(windows)]
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string();
    Ok(s)
}
