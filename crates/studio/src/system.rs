//! The few things the studio asks Windows for.

use std::{path::PathBuf, process::Command};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        Globalization::GetUserDefaultUILanguage,
        System::{
            Diagnostics::ToolHelp::*,
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2},
            Registry::*,
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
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
