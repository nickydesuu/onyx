//! Opening with Windows, through the same list that Task Manager shows.

use std::path::Path;
use windows::{
    core::{w, PCWSTR},
    Win32::{Foundation::ERROR_SUCCESS, System::Registry::*},
};

const LIST: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("Onyx");
/// Before version 0.2.0.
const OLD_NAME: PCWSTR = w!("appcustom");

pub fn is_on() -> bool {
    read(NAME).is_some()
}

pub fn turn_on(bar: &Path) -> bool {
    let command: Vec<u16> = command(bar).encode_utf16().chain([0]).collect();
    let bytes = unsafe { std::slice::from_raw_parts(command.as_ptr() as *const u8, command.len() * 2) };
    edit(|key| unsafe { RegSetValueExW(key, NAME, None, REG_SZ, Some(bytes)) == ERROR_SUCCESS })
}

pub fn turn_off() -> bool {
    edit(|key| unsafe { RegDeleteValueW(key, NAME) == ERROR_SUCCESS })
}

/// For either program, before it reads the settings: that creates the file,
/// and a missing file is what tells a new installation. On from the start
/// there, and with its entry in the Start menu; afterwards whatever the user chose stays.
pub fn on_start(bar: &Path, settings: &Path) {
    if settings.exists() {
        keep_up(bar);
    } else {
        turn_on(bar);
        crate::start_menu::add(bar);
    }
}

/// Keeps it working after the program was renamed or moved to another folder.
/// Does nothing for whoever has it off.
fn keep_up(bar: &Path) {
    let old = read(OLD_NAME).is_some();
    let moved = read(NAME).is_some_and(|c| c != command(bar));
    if moved && crate::start_menu::is_there() {
        crate::start_menu::add(bar);
    }
    if (old || moved) && turn_on(bar) && old {
        edit(|key| unsafe { RegDeleteValueW(key, OLD_NAME) == ERROR_SUCCESS });
    }
}

fn command(bar: &Path) -> String {
    format!("\"{}\"", bar.display())
}

fn read(name: PCWSTR) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    let out = Some(text.as_mut_ptr() as *mut _);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, LIST, name, RRF_RT_REG_SZ, None, out, Some(&mut size)) };
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..end]))
}

fn edit(change: impl Fn(HKEY) -> bool) -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, LIST, None, KEY_SET_VALUE, &mut key) != ERROR_SUCCESS {
            return false;
        }
        let done = change(key);
        let _ = RegCloseKey(key);
        done
    }
}