use anyhow::{Result, anyhow};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Open native OS folder picker dialog (Windows IFileOpenDialog / macOS NSOpenPanel / Linux XDG Portal)
pub fn pick_folder(initial_dir: Option<&Path>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new();
    if let Some(dir) = initial_dir {
        if dir.is_dir() {
            dialog = dialog.set_directory(dir);
        }
    }
    dialog.pick_folder()
}

/// 使用操作系统默认程序打开媒体文件（如 PotPlayer / MPV / VLC / IINA）
pub fn open_with_system(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err(anyhow!("File not found: {}", path.display()));
    }

    #[cfg(windows)]
    {
        // 使用 explorer 打开可以正确处理含空格和特殊字符的路径，且不闪黑框
        Command::new("explorer").arg(path).spawn()?;
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(path).spawn()?;
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(path).spawn()?;
    }

    Ok(())
}

/// 在系统资源管理器中定位并选中该文件
pub fn reveal_in_explorer(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err(anyhow!("Path not found: {}", path.display()));
    }

    #[cfg(windows)]
    {
        if path.is_dir() {
            Command::new("explorer").arg(path).spawn()?;
        } else {
            Command::new("explorer")
                .arg(format!("/select,{}", path.display()))
                .spawn()?;
        }
    }

    #[cfg(target_os = "macos")]
    {
        if path.is_dir() {
            Command::new("open").arg(path).spawn()?;
        } else {
            Command::new("open").args(["-R"]).arg(path).spawn()?;
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let target = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        Command::new("xdg-open").arg(target).spawn()?;
    }

    Ok(())
}
