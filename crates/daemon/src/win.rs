//! Window creation helpers and small Win32 utilities.

use shell_core::lang;
pub use shell_core::lang::tr;
use windows::{
    core::{w, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HWND, POINT, RECT},
        Globalization::{GetDateFormatEx, GetUserDefaultUILanguage, ENUM_DATE_FORMATS_FLAGS},
        Graphics::Gdi::{CreateRectRgn, GetStockObject, SetWindowRgn, BLACK_BRUSH, HBRUSH},
        System::{
            LibraryLoader::GetModuleHandleW, Power::SetSuspendState, SystemInformation::GetLocalTime,
        },
        UI::{
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
            WindowsAndMessaging::*,
        },
    },
};

const CLASS: PCWSTR = w!("onyx.window");

pub fn register(proc: WNDPROC) -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: proc,
            hInstance: GetModuleHandleW(None)?.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
    }
    Ok(())
}

pub fn create(title: PCWSTR, ex: WINDOW_EX_STYLE, r: RECT) -> Result<HWND> {
    unsafe {
        CreateWindowExW(
            ex, CLASS, title, WS_POPUP, r.left, r.top, r.right - r.left, r.bottom - r.top,
            None, None, Some(GetModuleHandleW(None)?.into()), None,
        )
    }
}

/// Composition-only window that never takes focus.
pub fn create_bar(r: RECT) -> Result<HWND> {
    let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    create(w!("Onyx bar"), ex, r)
}

/// Almost invisible strip that notices the mouse at the screen edge.
pub fn create_sensor(r: RECT) -> Result<HWND> {
    let ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    let h = create(w!("Onyx edge"), ex, r)?;
    unsafe { SetLayeredWindowAttributes(h, COLORREF(0), 1, LWA_ALPHA)? };
    Ok(h)
}

pub fn show(hwnd: HWND, visible: bool) {
    let _ = unsafe { ShowWindow(hwnd, if visible { SW_SHOWNA } else { SW_HIDE }) };
}

pub fn set_rect(hwnd: HWND, r: RECT) {
    let flags = SWP_NOACTIVATE | SWP_NOZORDER;
    let _ = unsafe { SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, flags) };
}

pub fn set_topmost(hwnd: HWND, on: bool) {
    let z = if on { HWND_TOPMOST } else { HWND_BOTTOM };
    let _ = unsafe { SetWindowPos(hwnd, Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
}

pub fn cursor() -> POINT {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

pub fn inside(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

/// ("HH:MM", short date in the user's language, ms until the next minute)
pub fn clock() -> (String, String, u32) {
    unsafe {
        let t = GetLocalTime();
        let mut buf = [0u16; 64];
        let locale = lang::locale().map(HSTRING::from);
        let locale = locale.as_ref().map_or(PCWSTR::null(), |l| PCWSTR(l.as_ptr()));
        let n = GetDateFormatEx(
            locale, ENUM_DATE_FORMATS_FLAGS(0), Some(&t), w!("ddd d MMM"), Some(&mut buf), PCWSTR::null(),
        );
        let date = String::from_utf16_lossy(&buf[..(n - 1).max(0) as usize]);
        let left = 60_000 - (t.wSecond as u32 * 1000 + t.wMilliseconds as u32).min(59_999);
        (format!("{:02}:{:02}", t.wHour, t.wMinute), date, left + 20)
    }
}

/// Whether Windows itself is in Spanish.
pub fn system_spanish() -> bool {
    unsafe { GetUserDefaultUILanguage() & 0x3FF == 0x0A }
}

/// Sends every mouse message to `hwnd` until released.
pub fn capture_mouse(hwnd: HWND) {
    unsafe { SetCapture(hwnd) };
}

pub fn release_mouse() {
    let _ = unsafe { ReleaseCapture() };
}

/// Limits where a window is drawn and clicked; `None` is all of it.
pub fn set_region(hwnd: HWND, r: Option<RECT>) {
    unsafe {
        // Windows owns the region afterwards.
        let region = r.map(|r| CreateRectRgn(r.left, r.top, r.right, r.bottom));
        SetWindowRgn(hwnd, region, true);
    }
}

/// Same as the buttons of Start. Runs apart, since it takes a moment.
pub fn shutdown(args: &[&str]) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let program = format!("{system}\\System32\\shutdown.exe");
    if let Err(e) = std::process::Command::new(program).args(args).creation_flags(CREATE_NO_WINDOW).spawn() {
        crate::log::write(&format!("could not run shutdown: {e}"));
    }
}

pub fn sleep() {
    // Returns when the PC wakes up.
    std::thread::spawn(|| unsafe { SetSuspendState(false, false, false) });
}