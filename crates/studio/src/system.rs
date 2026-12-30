//! The few things the studio asks Windows for.

use std::{path::PathBuf, process::Command};
use windows::{
    core::{w, Interface, HSTRING, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        Globalization::GetUserDefaultUILanguage,
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
            },
            Diagnostics::ToolHelp::*,
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2},
            Registry::*,
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FileOpenDialog, IFileOpenDialog, IShellLinkW, ShellLink, SIGDN_FILESYSPATH,
        },
    },
};

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: PCWSTR = w!("Onyx");
const OLD_RUN_NAME: PCWSTR = w!("appcustom");
const DAEMON: &str = "onyx.exe";

pub fn spanish() -> bool {
    unsafe { GetUserDefaultUILanguage() & 0x3FF == 0x0A }
}

pub fn daemon_path() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.with_file_name(DAEMON);
    p.exists().then_some(p)
}

pub fn run_daemon(args: &[&str]) -> bool {
    daemon_path().is_some_and(|p| Command::new(p).args(args).spawn().is_ok())
}

/// For the short-lived commands such as `--quit`.
pub fn run_daemon_and_wait(args: &[&str]) {
    if let Some(p) = daemon_path() {
        let _ = Command::new(p).args(args).status();
    }
}

pub fn open_folder(path: &std::path::Path) {
    let _ = Command::new("explorer.exe").arg(path).spawn();
}

pub fn autostart() -> bool {
    starts_with_windows(RUN_NAME)
}

fn starts_with_windows(name: PCWSTR) -> bool {
    let mut size = 0;
    let found = unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, name, RRF_RT_REG_SZ, None, None, Some(&mut size)) };
    found == ERROR_SUCCESS
}

/// Keeps "start with Windows" on for whoever had it before the new name.
pub fn adopt_old_autostart() {
    if starts_with_windows(OLD_RUN_NAME) && set_autostart(true) {
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key) == ERROR_SUCCESS {
                let _ = RegDeleteValueW(key, OLD_RUN_NAME);
                let _ = RegCloseKey(key);
            }
        }
    }
}

pub fn set_autostart(on: bool) -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key) != ERROR_SUCCESS {
            return false;
        }
        let result = if on {
            match daemon_path() {
                Some(p) => {
                    let command: Vec<u16> = format!("\"{}\"", p.display()).encode_utf16().chain([0]).collect();
                    let bytes = std::slice::from_raw_parts(command.as_ptr() as *const u8, command.len() * 2);
                    RegSetValueExW(key, RUN_NAME, None, REG_SZ, Some(bytes))
                }
                None => ERROR_FILE_NOT_FOUND,
            }
        } else {
            RegDeleteValueW(key, RUN_NAME)
        };
        let _ = RegCloseKey(key);
        result == ERROR_SUCCESS
    }
}

/// Shortcut to the studio in the user's own Start menu.
fn shortcut() -> Option<PathBuf> {
    let programs = PathBuf::from(std::env::var_os("APPDATA")?).join("Microsoft\\Windows\\Start Menu\\Programs");
    programs.is_dir().then(|| programs.join("Onyx.lnk"))
}

pub fn in_start_menu() -> bool {
    shortcut().is_some_and(|p| p.exists())
}

pub fn set_in_start_menu(on: bool) -> bool {
    let Some(path) = shortcut() else { return false };
    if !on {
        return std::fs::remove_file(path).is_ok();
    }
    std::env::current_exe().is_ok_and(|exe| write_shortcut(&exe, &path).is_ok())
}

fn write_shortcut(target: &std::path::Path, at: &std::path::Path) -> windows::core::Result<()> {
    unsafe {
        // Already initialised on the window's thread; harmless if repeated.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target))?;
        if let Some(dir) = target.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir))?;
        }
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(at), true)
    }
}

/// Asks for an .exe with the usual Windows dialog.
pub fn choose_program(title: &str) -> Option<String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.SetTitle(&HSTRING::from(title)).ok()?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Programs"), pszSpec: w!("*.exe") }]).ok()?;
        // Fails if the dialog is cancelled.
        dialog.Show(None).ok()?;
        let path = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const _));
        text
    }
}

/// Private memory of the daemon and its guard, in megabytes.
pub fn daemon_memory() -> Option<f64> {
    let mut total = 0usize;
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case(DAEMON) {
                if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                    let mut m = PROCESS_MEMORY_COUNTERS_EX2::default();
                    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
                    if GetProcessMemoryInfo(p, &mut m as *mut _ as *mut PROCESS_MEMORY_COUNTERS, size).is_ok() {
                        total += m.PrivateWorkingSetSize;
                    }
                    let _ = CloseHandle(p);
                }
            }
            more = Process32NextW(snapshot, &mut e).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    (total > 0).then_some(total as f64 / 1_048_576.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_file_is_written() {
        let at = std::env::temp_dir().join(format!("onyx-{}.lnk", std::process::id()));
        write_shortcut(&std::env::current_exe().unwrap(), &at).unwrap();
        assert!(std::fs::metadata(&at).unwrap().len() > 100);
        std::fs::remove_file(&at).unwrap();
    }
}