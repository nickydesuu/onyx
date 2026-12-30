//! Turns a right-click on the empty desktop into a message.
//!
//! The click is held back while another thread finds out what is under the
//! pointer. On an icon it is handed back untouched, so Windows shows the menu
//! of that file; on the background it is ours.

use std::sync::{
    atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed},
    Mutex,
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::{
        Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
        Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL},
        Variant::VARIANT,
    },
    UI::{
        Accessibility::{AccessibleObjectFromPoint, IAccessible},
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};

/// Marks our own injected clicks ("APCU").
const TAG: usize = 0x4150_4355;
const APPLY: u32 = WM_APP + 1;
const PRESSED: u32 = WM_APP + 2;
const RELEASED: u32 = WM_APP + 3;
/// MSAA role of one icon inside the desktop's list.
const ROLE_LIST_ITEM: i32 = 0x22;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Held {
    No,
    /// Pressed on the desktop; what is underneath is not known yet.
    Deciding,
    /// Released before that was known.
    ReleasedEarly,
    /// On the background: the release opens our menu.
    Ours,
}

static HELD: Mutex<Held> = Mutex::new(Held::No);
static ENABLED: AtomicBool = AtomicBool::new(false);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
static WORKER: AtomicU32 = AtomicU32::new(0);

/// Posts `message` to `target` with the click position packed in lParam.
pub fn start(target: HWND, message: u32) {
    TARGET.store(target.0 as isize, Relaxed);
    MESSAGE.store(message, Relaxed);
    std::thread::spawn(worker);
    std::thread::spawn(|| unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let install = || {
            let on = ENABLED.load(Relaxed);
            on.then(|| SetWindowsHookExW(WH_MOUSE_LL, Some(proc), None, 0).ok()).flatten()
        };
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        HOOK_THREAD.store(GetCurrentThreadId(), Relaxed);
        let mut hook = install();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            // Never swap hooks between a press and its release.
            let busy = ENABLED.load(Relaxed) && HELD.lock().is_ok_and(|h| *h != Held::No);
            if msg.message == APPLY && !busy {
                if let Some(h) = hook.take() {
                    let _ = UnhookWindowsHookEx(h);
                }
                if let Ok(mut h) = HELD.lock() {
                    *h = Held::No;
                }
                hook = install();
            }
        }
    });
}

/// While disabled there is no hook at all, so games get the mouse directly.
pub fn set_enabled(on: bool) {
    if ENABLED.swap(on, Relaxed) != on {
        apply();
    }
}

/// See `keyboard::renew`.
pub fn renew() {
    if ENABLED.load(Relaxed) {
        apply();
    }
}

fn apply() {
    let _ = unsafe { PostThreadMessageW(HOOK_THREAD.load(Relaxed), APPLY, WPARAM(0), LPARAM(0)) };
}

fn pack(p: POINT) -> LPARAM {
    LPARAM((((p.y as u16 as u32) << 16) | p.x as u16 as u32) as i32 as isize)
}

pub fn unpack(l: LPARAM) -> POINT {
    POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 }
}

unsafe extern "system" fn proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let event = wparam.0 as u32;
    // Runs for every mouse movement, so anything else leaves right here.
    if code == HC_ACTION as i32 && (event == WM_RBUTTONDOWN || event == WM_RBUTTONUP) {
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if info.dwExtraInfo != TAG && swallow(event == WM_RBUTTONDOWN, info.pt) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn swallow(down: bool, at: POINT) -> bool {
    let Ok(mut held) = HELD.lock() else { return false };
    let tell = |msg| unsafe { PostThreadMessageW(WORKER.load(Relaxed), msg, WPARAM(0), pack(at)) }.is_ok();
    if down {
        *held = Held::No;
        // Shift + right-click always reaches Windows.
        let shift = unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) } < 0;
        if !shift && crate::desktop::is_desktop_at(at) && tell(PRESSED) {
            *held = Held::Deciding;
        }
        return *held != Held::No;
    }
    match *held {
        Held::No => false,
        Held::Ours => {
            *held = Held::No;
            tell(RELEASED);
            true
        }
        Held::Deciding | Held::ReleasedEarly => {
            *held = Held::ReleasedEarly;
            true
        }
    }
}

fn worker() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        WORKER.store(GetCurrentThreadId(), Relaxed);
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            match msg.message {
                PRESSED => {
                    let icon = is_icon(unpack(msg.lParam));
                    let Ok(mut held) = HELD.lock() else { continue };
                    let released = *held == Held::ReleasedEarly;
                    *held = if icon || released { Held::No } else { Held::Ours };
                    drop(held);
                    if icon {
                        // From here the real release passes on its own.
                        click(true);
                        if released {
                            click(false);
                        }
                    } else if released {
                        open(msg.lParam);
                    }
                }
                RELEASED => open(msg.lParam),
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

fn open(at: LPARAM) {
    let hwnd = HWND(TARGET.load(Relaxed) as *mut _);
    let _ = unsafe { PostMessageW(Some(hwnd), MESSAGE.load(Relaxed), WPARAM(0), at) };
}

fn is_icon(at: POINT) -> bool {
    unsafe {
        // With the icons hidden the list is not there to be hit.
        if crate::class_name(WindowFromPoint(at)) != "SysListView32" {
            return false;
        }
        let mut object: Option<IAccessible> = None;
        let mut child = VARIANT::default();
        if AccessibleObjectFromPoint(at, &mut object, &mut child).is_err() {
            return false;
        }
        object
            .and_then(|o| o.get_accRole(&child).ok())
            .and_then(|role| i32::try_from(&role).ok())
            .is_some_and(|role| role == ROLE_LIST_ITEM)
    }
}

fn click(down: bool) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: if down { MOUSEEVENTF_RIGHTDOWN } else { MOUSEEVENTF_RIGHTUP },
                dwExtraInfo: TAG,
                ..Default::default()
            },
        },
    };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_survive_packing() {
        // The second display sits above and to the right of the first.
        for p in [(0, 0), (2560, -713), (3999, 1846), (-1920, 30), (-5, -5)] {
            let p = POINT { x: p.0, y: p.1 };
            assert_eq!(unpack(pack(p)), p);
        }
    }
}
