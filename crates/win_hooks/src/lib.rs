//! Everything that touches the Windows shell from the outside. No code is ever
//! injected into another process.

pub mod appbar;
pub mod apps;
pub mod audio;
pub mod autostart;
pub mod bluetooth;
pub mod brightness;
pub mod clock;
pub mod desktop;
pub mod games;
pub mod http;
pub mod keyboard;
pub mod logon_task;
pub mod media;
pub mod monitors;
pub mod mouse;
pub mod network;
pub mod release;
pub mod signal;
pub mod start_menu;
pub mod system;
pub mod taskbar;
pub mod thumbs;
pub mod tray;
pub mod weather;

use windows::Win32::{
    Foundation::{COLORREF, HWND},
    UI::WindowsAndMessaging::{
        GetClassNameW, GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW, GWL_EXSTYLE, LWA_ALPHA,
        WS_EX_LAYERED,
    },
};

/// Makes a window of Windows itself see-through, or normal again. It keeps
/// working; it is just not there to be seen.
pub(crate) fn set_see_through(hwnd: HWND, on: bool) {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let layered = WS_EX_LAYERED.0 as isize;
        if on {
            if style & layered == 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | layered);
            }
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
        } else if style & layered != 0 {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style & !layered);
        }
    }
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}
