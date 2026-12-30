//! Window creation helpers and small Win32 utilities.

use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HWND, POINT, RECT},
        Globalization::{GetDateFormatEx, GetUserDefaultUILanguage, ENUM_DATE_FORMATS_FLAGS},
        Graphics::Gdi::{GetStockObject, BLACK_BRUSH, HBRUSH},
        System::{LibraryLoader::GetModuleHandleW, SystemInformation::GetLocalTime},
        UI::WindowsAndMessaging::*,
    },
};

const CLASS: PCWSTR = w!("appcustom.window");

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
    create(w!("appcustom bar"), ex, r)
}

/// Almost invisible strip that notices the mouse at the screen edge.
pub fn create_sensor(r: RECT) -> Result<HWND> {
    let ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    let h = create(w!("appcustom edge"), ex, r)?;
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
        let n = GetDateFormatEx(
            PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), Some(&t), w!("ddd d MMM"), Some(&mut buf), PCWSTR::null(),
        );
        let date = String::from_utf16_lossy(&buf[..(n - 1).max(0) as usize]);
        let left = 60_000 - (t.wSecond as u32 * 1000 + t.wMilliseconds as u32).min(59_999);
        (format!("{:02}:{:02}", t.wHour, t.wMinute), date, left + 20)
    }
}

pub fn spanish() -> bool {
    unsafe { GetUserDefaultUILanguage() & 0x3FF == 0x0A }
}

/// Picks the text for the display language.
pub fn tr(es: &'static str, en: &'static str) -> &'static str {
    if spanish() { es } else { en }
}
