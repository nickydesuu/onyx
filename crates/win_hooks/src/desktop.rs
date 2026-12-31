//! Things the desktop's own right-click menu can do.

use std::{
    fs, io,
    path::{Path, PathBuf},
};
use windows::{
    core::{w, Result, HSTRING, PCSTR, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, POINT, WPARAM},
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_APARTMENTTHREADED},
            DataExchange::IsClipboardFormatAvailable,
        },
        UI::{
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::*,
        },
    },
};

// Commands of the desktop view, unchanged since Windows XP but not documented.
const CMD_TOGGLE_ICONS: usize = 0x7402;
const CMD_REFRESH: usize = 0x7103;
const CF_HDROP: u32 = 15;

pub fn is_desktop_at(at: POINT) -> bool {
    unsafe {
        let root = GetAncestor(WindowFromPoint(at), GA_ROOT);
        matches!(crate::class_name(root).as_str(), "Progman" | "WorkerW")
    }
}

/// The window that draws the icons. Its parent varies between Windows builds.
fn view() -> Option<HWND> {
    const VIEW: PCWSTR = w!("SHELLDLL_DefView");
    unsafe {
        let find = |parent| FindWindowExW(Some(parent), None, VIEW, PCWSTR::null()).ok();
        if let Some(v) = FindWindowW(w!("Progman"), PCWSTR::null()).ok().and_then(find) {
            return Some(v);
        }
        let mut prev = None;
        while let Ok(h) = FindWindowExW(None, prev, w!("WorkerW"), PCWSTR::null()) {
            if let Some(v) = find(h) {
                return Some(v);
            }
            prev = Some(h);
        }
        None
    }
}

fn command(id: usize) {
    if let Some(v) = view() {
        let _ = unsafe { PostMessageW(Some(v), WM_COMMAND, WPARAM(id), LPARAM(0)) };
    }
}

pub fn refresh() {
    command(CMD_REFRESH);
}

pub fn toggle_icons() {
    command(CMD_TOGGLE_ICONS);
}

/// Hides every window, or brings them back, like the end of the taskbar of
/// Windows. Off the main thread, since Explorer does it.
pub fn show_desktop() {
    std::thread::spawn(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: Result<IShellDispatch4> = CoCreateInstance(&Shell, None, CLSCTX_ALL);
        let _ = shell.and_then(|s| s.ToggleDesktop());
    });
}

pub fn icons_visible() -> bool {
    let list = view().and_then(|v| unsafe { FindWindowExW(Some(v), None, w!("SysListView32"), PCWSTR::null()) }.ok());
    list.is_some_and(|l| unsafe { IsWindowVisible(l) }.as_bool())
}

/// Opens Windows' own menu for the desktop background.
pub fn native_menu(at: POINT) {
    if let Some(v) = view() {
        let point = (((at.y as u16 as u32) << 16) | at.x as u16 as u32) as i32 as isize;
        unsafe {
            let _ = SetForegroundWindow(GetAncestor(v, GA_ROOT));
            let _ = PostMessageW(Some(v), WM_CONTEXTMENU, WPARAM(v.0 as usize), LPARAM(point));
        }
    }
}

pub fn folder() -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// "name.ext", "name (2).ext"… Never touches a file that already exists.
fn create_free(dir: &Path, name: &str, ext: &str, make: impl Fn(&Path) -> io::Result<()>) -> io::Result<PathBuf> {
    for n in 1..1000 {
        let file = if n == 1 { format!("{name}{ext}") } else { format!("{name} ({n}){ext}") };
        let path = dir.join(file);
        match make(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

pub fn new_folder(dir: &Path, name: &str) -> io::Result<PathBuf> {
    create_free(dir, name, "", |p| fs::create_dir(p))
}

pub fn new_text_file(dir: &Path, name: &str) -> io::Result<PathBuf> {
    create_free(dir, name, ".txt", |p| fs::File::create_new(p).map(|_| ()))
}

/// Selects a new item ready to be renamed: on the desktop itself, or in a
/// folder window if its icons are hidden. Needs a COM thread.
pub fn rename(path: &Path) -> Result<()> {
    unsafe {
        let mut item: *mut ITEMIDLIST = std::ptr::null_mut();
        SHParseDisplayName(&HSTRING::from(path), None, &mut item, 0, None)?;
        let flags = if icons_visible() { OFASI_EDIT | OFASI_OPENDESKTOP } else { OFASI_EDIT };
        // With no children, the item itself is the one selected.
        let r = SHOpenFolderAndSelectItems(item, None, flags);
        CoTaskMemFree(Some(item as *const _));
        r
    }
}

pub fn can_paste() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP) }.is_ok()
}

/// Lets the shell paste, with its usual progress and conflict windows.
pub fn paste() -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let owner = view().unwrap_or_default();
        let desktop = SHGetDesktopFolder()?;
        let menu: IContextMenu = desktop.CreateViewObject(owner)?;
        let popup = CreatePopupMenu()?;
        let result = menu.QueryContextMenu(popup, 0, 1, 0x7FFF, CMF_NORMAL).ok().and_then(|_| {
            let info = CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                hwnd: owner,
                lpVerb: PCSTR(c"paste".as_ptr() as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            menu.InvokeCommand(&info)
        });
        let _ = DestroyMenu(popup);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_items_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("onyx-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Nota.txt"), "keep me").unwrap();
        let name = |p: PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name(new_text_file(&dir, "Nota").unwrap()), "Nota (2).txt");
        assert_eq!(name(new_folder(&dir, "Carpeta").unwrap()), "Carpeta");
        assert_eq!(name(new_folder(&dir, "Carpeta").unwrap()), "Carpeta (2)");
        assert_eq!(fs::read_to_string(dir.join("Nota.txt")).unwrap(), "keep me");
        fs::remove_dir_all(&dir).unwrap();
    }
}
