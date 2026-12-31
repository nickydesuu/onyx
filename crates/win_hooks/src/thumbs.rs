//! Live miniatures of other windows, drawn by Windows itself.

use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Dwm::*,
    UI::WindowsAndMessaging::IsIconic,
};

/// Dropping it takes the miniature away.
pub struct Thumb(isize);

impl Thumb {
    /// Of `source` inside `host`, a window of ours. `None` for minimised
    /// windows, since Windows keeps no picture of them.
    pub fn new(host: HWND, source: HWND) -> Option<Self> {
        if unsafe { IsIconic(source) }.as_bool() {
            return None;
        }
        unsafe { DwmRegisterThumbnail(host, source) }.ok().map(Self)
    }

    /// Size of the real window, in pixels.
    pub fn size(&self) -> Option<(f32, f32)> {
        let s = unsafe { DwmQueryThumbnailSourceSize(self.0) }.ok()?;
        (s.cx > 0 && s.cy > 0).then_some((s.cx as f32, s.cy as f32))
    }

    /// Fills `r`, in pixels inside the host.
    pub fn show(&self, r: RECT) {
        let how = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: r,
            opacity: 255,
            fVisible: true.into(),
            ..Default::default()
        };
        let _ = unsafe { DwmUpdateThumbnailProperties(self.0, &how) };
    }
}

impl Drop for Thumb {
    fn drop(&mut self) {
        let _ = unsafe { DwmUnregisterThumbnail(self.0) };
    }
}

pub fn round_corners(hwnd: HWND) {
    let small = DWMWCP_ROUNDSMALL;
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &small as *const _ as *const _, 4) };
}
