//! Everything that touches the Windows shell from the outside. No code is ever
//! injected into another process.

pub mod appbar;
pub mod apps;
pub mod audio;
pub mod desktop;
pub mod games;
pub mod keyboard;
pub mod monitors;
pub mod mouse;
pub mod network;
pub mod signal;
pub mod taskbar;
pub mod tray;

use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetClassNameW};

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}
