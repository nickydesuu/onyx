//! The few things the studio asks Windows for.

use std::{path::PathBuf, process::Command};
use win_hooks::{
    autostart,
    release::{self, BAR as DAEMON},
    start_menu,
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::CloseHandle,
        Globalization::GetUserDefaultUILanguage,
        Graphics::DirectWrite::{DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED},
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
            },
            Diagnostics::ToolHelp::*,
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2},
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
        },
    },
};

pub fn spanish() -> bool {
    unsafe { GetUserDefaultUILanguage() & 0x3FF == 0x0A }
}

pub fn daemon_path() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.with_file_name(DAEMON);
    p.exists().then_some(p)
}

/// Downloads the bar if only this program was. Without it nothing could be set
/// up on the first run, so that is done now.
pub fn bring_daemon() -> bool {
    if daemon_path().is_some() {
        return true;
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let Some(dir) = exe.parent() else { return false };
    if release::fetch(DAEMON, env!("CARGO_PKG_VERSION"), dir).is_err() {
        return false;
    }
    start_menu::add(&exe);
    set_autostart(true)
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

pub fn set_autostart(on: bool) -> bool {
    if on { daemon_path().is_some_and(|p| autostart::turn_on(&p)) } else { autostart::turn_off() }
}

pub fn prepare_autostart(settings: &std::path::Path) {
    if let Some(p) = daemon_path() {
        autostart::on_start(&p, settings);
    }
}

pub fn set_in_start_menu(on: bool) -> bool {
    if on { std::env::current_exe().is_ok_and(|exe| start_menu::add(&exe)) } else { start_menu::remove() }
}

/// Asks for an .exe with the usual Windows dialog.
pub fn choose_program(title: &str) -> Option<String> {
    choose(title, w!("Programs"), w!("*.exe"))
}

pub fn choose_picture(title: &str) -> Option<String> {
    choose(title, w!("PNG, JPG, ICO"), w!("*.png;*.jpg;*.jpeg;*.ico;*.bmp"))
}

fn choose(title: &str, kind: PCWSTR, pattern: PCWSTR) -> Option<String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.SetTitle(&HSTRING::from(title)).ok()?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: kind, pszSpec: pattern }]).ok()?;
        // Fails if the dialog is cancelled.
        dialog.Show(None).ok()?;
        let path = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const _));
        text
    }
}

/// Installed font families with letters, by name.
pub fn fonts() -> Vec<String> {
    let read = || unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut all = None;
        factory.GetSystemFontCollection(&mut all, false)?;
        let Some(all) = all else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        for i in 0..all.GetFontFamilyCount() {
            let family = all.GetFontFamily(i)?;
            if family.GetFont(0).is_ok_and(|f| f.IsSymbolFont().as_bool()) {
                continue;
            }
            let names = family.GetFamilyNames()?;
            let (mut at, mut found) = (0, false.into());
            names.FindLocaleName(w!("en-us"), &mut at, &mut found)?;
            let mut text = [0u16; 128];
            if names.GetString(if found.as_bool() { at } else { 0 }, &mut text).is_ok() {
                let len = text.iter().position(|c| *c == 0).unwrap_or(text.len());
                out.push(String::from_utf16_lossy(&text[..len]));
            }
        }
        out.sort_by_key(|n| n.to_lowercase());
        windows::core::Result::Ok(out)
    };
    read().unwrap_or_default()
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
    #[test]
    fn fonts_of_this_pc() {
        let all = super::fonts();
        assert!(all.iter().any(|f| f == "Segoe UI") && !all.iter().any(|f| f == "Webdings"), "{all:?}");
    }
}
