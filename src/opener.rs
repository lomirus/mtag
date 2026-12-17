use anyhow::{Result, anyhow};
use std::path::Path;
use std::process::Command;

/// Open a file with the OS default application (e.g. PotPlayer / MPV / VLC / IINA)
pub fn open_with_system(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err(anyhow!("File not found: {}", path.display()));
    }

    #[cfg(windows)]
    {
        win_focus::allow_foreground();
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

/// Reveal and select a file (or open a directory) in the OS file manager, brought to the foreground
pub fn reveal_in_explorer(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err(anyhow!("Path not found: {}", path.display()));
    }

    #[cfg(windows)]
    {
        win_focus::allow_foreground();
        let before = win_focus::list_explorer_windows();
        let target_folder_name = if path.is_dir() {
            path.file_name()
        } else {
            path.parent().and_then(|p| p.file_name())
        }
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

        if path.is_dir() {
            Command::new("explorer").arg(path).spawn()?;
        } else {
            Command::new("explorer")
                .arg(format!("/select,{}", path.display()))
                .spawn()?;
        }

        // Bring the newly opened or activated Explorer window to the foreground in a short background thread
        std::thread::spawn(move || {
            win_focus::bring_explorer_to_front(before, &target_folder_name);
        });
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

#[cfg(windows)]
mod win_focus {
    use std::collections::HashSet;
    use std::thread;
    use std::time::Duration;
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GetClassNameW,
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
        SW_RESTORE, SetForegroundWindow, ShowWindow,
    };

    pub fn allow_foreground() {
        unsafe {
            AllowSetForegroundWindow(ASFW_ANY);
        }
    }

    pub fn list_explorer_windows() -> Vec<(isize, String)> {
        let mut out: Vec<(isize, String)> = Vec::new();
        unsafe {
            let ptr = &mut out as *mut Vec<(isize, String)> as LPARAM;
            EnumWindows(Some(enum_explorer_cb), ptr);
        }
        out
    }

    unsafe extern "system" fn enum_explorer_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut cls_buf = [0u16; 64];
            let cls_len = GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
            if cls_len <= 0 {
                return 1;
            }
            let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
            if cls != "CabinetWClass" {
                return 1;
            }
            let mut title_buf = [0u16; 512];
            let title_len = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
            let title = if title_len > 0 {
                String::from_utf16_lossy(&title_buf[..title_len as usize])
            } else {
                String::new()
            };
            let list = &mut *(lparam as *mut Vec<(isize, String)>);
            list.push((hwnd as isize, title));
            1
        }
    }

    pub fn bring_explorer_to_front(before: Vec<(isize, String)>, target_folder_name: &str) {
        let before_ids: HashSet<isize> = before.into_iter().map(|(id, _)| id).collect();
        let target_lower = target_folder_name.to_lowercase();

        // Poll briefly for the newly spawned Explorer window (or an existing one matching folder name)
        let mut matched: Option<isize> = None;
        for attempt in 0..20 {
            thread::sleep(Duration::from_millis(80));
            let now = list_explorer_windows();

            // 1. Prefer a brand-new Explorer window
            if let Some((hwnd, _)) = now.iter().find(|(id, _)| !before_ids.contains(id)) {
                matched = Some(*hwnd);
                break;
            }

            // 2. If Explorer reused an existing window (e.g. tabbed Explorer or already-open folder),
            // match by folder name after giving it a moment to update title
            if attempt >= 3 && !target_lower.is_empty() {
                if let Some((hwnd, _)) = now
                    .iter()
                    .find(|(_, title)| title.to_lowercase().contains(&target_lower))
                {
                    matched = Some(*hwnd);
                    break;
                }
            }
        }

        if let Some(hwnd_id) = matched {
            force_foreground(hwnd_id as HWND);
        }
    }

    fn force_foreground(hwnd: HWND) {
        unsafe {
            let fg = GetForegroundWindow();
            if fg == hwnd {
                ShowWindow(hwnd, SW_RESTORE);
                return;
            }

            let cur_tid = GetCurrentThreadId();
            let fg_tid = if !fg.is_null() {
                GetWindowThreadProcessId(fg, std::ptr::null_mut())
            } else {
                0
            };
            let target_tid = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());

            let attached_fg = fg_tid != 0 && fg_tid != cur_tid
                && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
            let attached_target = target_tid != 0
                && target_tid != cur_tid
                && target_tid != fg_tid
                && AttachThreadInput(cur_tid, target_tid, 1) != 0;

            ShowWindow(hwnd, SW_RESTORE);
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);

            if attached_target {
                AttachThreadInput(cur_tid, target_tid, 0);
            }
            if attached_fg {
                AttachThreadInput(cur_tid, fg_tid, 0);
            }
        }
    }
}
