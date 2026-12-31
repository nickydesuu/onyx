//! Hides and restores the native taskbar.

use shell_core::journal::Journal;
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM},
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            Shell::{SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA},
            WindowsAndMessaging::*,
        },
    },
};

const PRIMARY: PCWSTR = w!("Shell_TrayWnd");
const SECONDARY: PCWSTR = w!("Shell_SecondaryTrayWnd");

fn windows() -> Vec<HWND> {
    let mut found = Vec::new();
    for class in [PRIMARY, SECONDARY] {
        let mut prev = None;
        while let Ok(h) = unsafe { FindWindowExW(None, prev, class, PCWSTR::null()) } {
            if !crate::tray::is_ours(h) {
                found.push(h);
            }
            prev = Some(h);
        }
    }
    found
}

/// Explorer's taskbar, skipping our own window of the same class.
pub(crate) fn primary() -> Option<HWND> {
    let mut prev = None;
    while let Ok(h) = unsafe { FindWindowExW(None, prev, PRIMARY, PCWSTR::null()) } {
        if !crate::tray::is_ours(h) {
            return Some(h);
        }
        prev = Some(h);
    }
    None
}

/// Process that owns the native taskbar. It changes when Explorer restarts.
pub fn explorer_pid() -> u32 {
    let mut pid = 0;
    if let Some(h) = primary() {
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    }
    pid
}

fn data(hwnd: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() }
}

fn state() -> Option<u32> {
    let mut d = data(primary()?);
    Some(unsafe { SHAppBarMessage(ABM_GETSTATE, &mut d) } as u32)
}

fn set_state(value: u32) {
    if let Some(h) = primary() {
        let mut d = data(h);
        d.lParam = LPARAM(value as isize);
        unsafe { SHAppBarMessage(ABM_SETSTATE, &mut d) };
    }
}

fn set_visible(hwnd: HWND, visible: bool) {
    let show = if visible { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
    // Asynchronous, so a hung Explorer cannot hang us.
    let flags = show | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    let _ = unsafe { SetWindowPos(hwnd, None, 0, 0, 0, 0, flags) };
}

/// Records the original state on disk first; refuses to hide if it cannot.
pub fn hide() -> Result<(), String> {
    let original = state().ok_or("Explorer's taskbar was not found")?;
    Journal::begin(original).map_err(|e| format!("cannot write the restore file: {e}"))?;
    if original != ABS_AUTOHIDE {
        // Auto-hide makes the native bar give its screen space back.
        set_state(ABS_AUTOHIDE);
    }
    for h in windows() {
        // Explorer shows it again by itself now and then, for one frame.
        crate::set_see_through(h, true);
        set_visible(h, false);
    }
    Ok(())
}

/// Puts the native taskbar back exactly as it was. Safe to call repeatedly.
/// Returns false if Explorer has no taskbar yet; the journal is then kept.
pub fn restore() -> bool {
    let journal = Journal::read();
    if primary().is_none() {
        return false;
    }
    for h in windows() {
        crate::set_see_through(h, false);
        set_visible(h, true);
    }
    if let Some(j) = journal {
        // After a crash nobody gave the space of the bar back. Explorer puts its own
        // on top of this when its taskbar stops hiding.
        if let Some(m) = crate::monitors::all().into_iter().find(|m| m.primary) {
            crate::monitors::set_work_area(m.rect);
        }
        set_state(j.taskbar_state);
        Journal::finish();
    }
    true
}

pub fn any_visible() -> bool {
    windows().iter().any(|h| unsafe { IsWindowVisible(*h) }.as_bool())
}

/// Hides the native taskbar again whenever Explorer shows it by itself.
/// Must be created on a thread with a message loop.
pub struct Watcher(HWINEVENTHOOK);

impl Watcher {
    pub fn new() -> Option<Self> {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(primary()?, Some(&mut pid)) };
        let hook = unsafe {
            SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), pid, 0, WINEVENT_OUTOFCONTEXT)
        };
        (!hook.is_invalid()).then_some(Self(hook))
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 && !hwnd.is_invalid() {
        let class = crate::class_name(hwnd);
        if class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd" {
            crate::set_see_through(hwnd, true);
            set_visible(hwnd, false);
        }
    }
}
