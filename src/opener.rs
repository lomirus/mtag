use anyhow::{Result, anyhow};
use std::path::Path;
#[cfg(not(windows))]
use std::process::Command;

/// Open a file with the OS default application (e.g. PotPlayer / MPV / VLC / IINA)
pub fn open_with_system(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err(anyhow!("File not found: {}", path.display()));
    }

    #[cfg(windows)]
    {
        win_shell::open_path(path)?;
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
        win_shell::reveal_path(path)?;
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
mod win_shell {
    use super::win_focus;
    use anyhow::{Result, anyhow};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::sync::mpsc;
    use std::thread;
    use windows_sys::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows_sys::Win32::UI::Shell::{
        ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init_sta() -> Result<Self> {
            let hr = unsafe {
                CoInitializeEx(
                    ptr::null(),
                    (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                )
            };
            if hr == S_OK || hr == S_FALSE {
                Ok(Self {
                    should_uninit: true,
                })
            } else if hr == RPC_E_CHANGED_MODE {
                // Already initialized on this thread with another apartment model
                Ok(Self {
                    should_uninit: false,
                })
            } else {
                Err(anyhow!("CoInitializeEx failed: HRESULT 0x{:08X}", hr as u32))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    struct PidlGuard(*mut ITEMIDLIST);

    impl Drop for PidlGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    ILFree(self.0 as *const ITEMIDLIST);
                }
            }
        }
    }

    /// Encode an OS string as NUL-terminated UTF-16.
    fn to_wide_z(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// Normalize a Windows path for Shell APIs (strip `\\?\` / `\\?\UNC\`, normalize `/` -> `\`, NUL-terminated UTF-16).
    pub(super) fn to_shell_wide_path(path: &Path) -> Vec<u16> {
        let resolved: PathBuf = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut wide: Vec<u16> = resolved.as_os_str().encode_wide().collect();

        // Replace any forward slashes with backslashes
        for ch in &mut wide {
            if *ch == b'/' as u16 {
                *ch = b'\\' as u16;
            }
        }

        // Strip verbatim prefix `\\?\UNC\` -> `\\` or `\\?\` -> ``
        const VERBATIM_UNC: [u16; 8] = [
            b'\\' as u16,
            b'\\' as u16,
            b'?' as u16,
            b'\\' as u16,
            b'U' as u16,
            b'N' as u16,
            b'C' as u16,
            b'\\' as u16,
        ];
        const VERBATIM: [u16; 4] = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];

        let normalized = if wide.len() > VERBATIM_UNC.len()
            && wide[..VERBATIM_UNC.len()]
                .iter()
                .zip(VERBATIM_UNC.iter())
                .all(|(a, b)| a.to_ascii_uppercase_u16() == *b)
        {
            let mut out = Vec::with_capacity(wide.len() - VERBATIM_UNC.len() + 3);
            out.push(b'\\' as u16);
            out.push(b'\\' as u16);
            out.extend_from_slice(&wide[VERBATIM_UNC.len()..]);
            out
        } else if wide.starts_with(&VERBATIM) {
            wide[VERBATIM.len()..].to_vec()
        } else {
            wide
        };

        let mut out = normalized;
        out.push(0);
        out
    }

    trait AsciiUpperU16 {
        fn to_ascii_uppercase_u16(self) -> u16;
    }

    impl AsciiUpperU16 for u16 {
        fn to_ascii_uppercase_u16(self) -> u16 {
            if (b'a' as u16..=b'z' as u16).contains(&self) {
                self - 32
            } else {
                self
            }
        }
    }

    fn shell_execute_open(wide_path: &[u16]) -> Result<()> {
        let verb = to_wide_z(OsStr::new("open"));
        let ret = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                verb.as_ptr(),
                wide_path.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        let code = ret as isize;
        if code <= 32 {
            return Err(anyhow!("ShellExecuteW failed with code {}", code));
        }
        Ok(())
    }

    fn select_file_in_explorer(wide_path: &[u16]) -> Result<()> {
        let pidl = unsafe { ILCreateFromPathW(wide_path.as_ptr()) };
        if pidl.is_null() {
            return Err(anyhow!("ILCreateFromPathW failed for target path"));
        }
        let _pidl_guard = PidlGuard(pidl);

        // Passing cidl = 0 with a full file ITEMIDLIST opens its parent folder and selects the item.
        let hr = unsafe { SHOpenFolderAndSelectItems(pidl, 0, ptr::null(), 0) };
        if hr < 0 {
            return Err(anyhow!(
                "SHOpenFolderAndSelectItems failed: HRESULT 0x{:08X}",
                hr as u32
            ));
        }
        Ok(())
    }

    /// Open a file or directory using ShellExecuteW on a dedicated STA thread.
    pub fn open_path(path: &Path) -> Result<()> {
        win_focus::allow_foreground();
        let wide_path = to_shell_wide_path(path);

        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let res = ComGuard::init_sta().and_then(|_com| shell_execute_open(&wide_path));
            let _ = tx.send(res);
        });

        rx.recv()
            .map_err(|_| anyhow!("Shell open worker thread terminated unexpectedly"))?
    }

    /// Reveal and select a file via SHOpenFolderAndSelectItems (or open a directory via ShellExecuteW)
    /// on a dedicated STA thread, then bring the Explorer window to the foreground.
    pub fn reveal_path(path: &Path) -> Result<()> {
        win_focus::allow_foreground();
        let before = win_focus::list_explorer_windows();
        let is_dir = path.is_dir();
        let target_folder_name = if is_dir {
            path.file_name()
        } else {
            path.parent().and_then(|p| p.file_name())
        }
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

        let wide_path = to_shell_wide_path(path);
        let (tx, rx) = mpsc::sync_channel(1);

        thread::spawn(move || {
            let res = ComGuard::init_sta().and_then(|_com| {
                if is_dir {
                    shell_execute_open(&wide_path)
                } else {
                    select_file_in_explorer(&wide_path)
                }
            });
            let succeeded = res.is_ok();
            let _ = tx.send(res);

            if succeeded {
                win_focus::bring_explorer_to_front(before, &target_folder_name);
            }
        });

        rx.recv()
            .map_err(|_| anyhow!("Explorer reveal worker thread terminated unexpectedly"))?
    }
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

#[cfg(all(test, windows))]
mod tests {
    use super::win_shell::to_shell_wide_path;
    use std::path::Path;
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree};

    fn from_wide_z(wide: &[u16]) -> String {
        assert_eq!(wide.last(), Some(&0), "wide path must be NUL-terminated");
        String::from_utf16_lossy(&wide[..wide.len() - 1])
    }

    #[test]
    fn normalizes_verbatim_and_slashes() {
        let p = Path::new(r"\\?\C:\Example\Sub Folder/sample clip, 01 テスト.mp4");
        assert_eq!(
            from_wide_z(&to_shell_wide_path(p)),
            r"C:\Example\Sub Folder\sample clip, 01 テスト.mp4"
        );

        let unc = Path::new(r"\\?\UNC\example-server\share\folder with spaces/a,b.mp4");
        assert_eq!(
            from_wide_z(&to_shell_wide_path(unc)),
            r"\\example-server\share\folder with spaces\a,b.mp4"
        );
    }

    #[test]
    fn pidl_resolves_file_with_spaces_commas_and_unicode() {
        let dir = std::env::temp_dir().join("mtag_opener_test_dir 示例目录");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("sample 01, テスト.mp4");
        std::fs::write(&file, b"test").expect("create temp test file");

        let wide = to_shell_wide_path(&file);
        let pidl = unsafe { ILCreateFromPathW(wide.as_ptr()) };
        assert!(!pidl.is_null(), "ILCreateFromPathW should succeed for valid path with spaces/commas/unicode");
        unsafe {
            ILFree(pidl);
        }

        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&dir);
    }
}
