//! Reserves screen space for a bar docked to the bottom of a display.

use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::Shell::{
        SHAppBarMessage, ABE_BOTTOM, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
    },
};

pub struct AppBar {
    hwnd: HWND,
}

impl AppBar {
    /// `callback` is the message Explorer sends for ABN_* notifications.
    pub fn new(hwnd: HWND, callback: u32) -> Self {
        let mut d = data(hwnd);
        d.uCallbackMessage = callback;
        unsafe { SHAppBarMessage(ABM_NEW, &mut d) };
        Self { hwnd }
    }

    /// Reserves `height` pixels and returns the rectangle Windows granted.
    pub fn reserve_bottom(&self, monitor: RECT, height: i32) -> RECT {
        let mut d = data(self.hwnd);
        d.uEdge = ABE_BOTTOM;
        d.rc = RECT { top: monitor.bottom - height, ..monitor };
        unsafe {
            SHAppBarMessage(ABM_QUERYPOS, &mut d);
            d.rc.top = d.rc.bottom - height;
            SHAppBarMessage(ABM_SETPOS, &mut d);
        }
        d.rc
    }
}

impl Drop for AppBar {
    fn drop(&mut self) {
        let mut d = data(self.hwnd);
        unsafe { SHAppBarMessage(ABM_REMOVE, &mut d) };
    }
}

fn data(hwnd: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() }
}
