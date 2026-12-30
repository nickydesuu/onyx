//! Low-level keyboard hook that turns a lone Windows-key tap into a message.
//!
//! The Windows key is never blocked or delayed, so every Win+X shortcut keeps
//! working. As soon as it goes down we inject an unassigned "mask" key, which
//! makes Windows believe a shortcut is in progress and leave Start closed.

use shell_core::winkey::{Action, WinKey, VK_LWIN, VK_RWIN};
use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::{
        SystemInformation::GetTickCount64,
        Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL},
    },
    UI::{
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};

/// Unassigned virtual key: no application reacts to it.
const VK_MASK: u16 = 0xE8;
/// Marks our own injected input ("APCU").
const TAG: usize = 0x4150_4355;
/// Tells the hook thread to match `ENABLED`, with a freshly installed hook.
const APPLY: u32 = WM_APP + 1;
/// Asks the injector thread to press the mask key.
const INJECT: u32 = WM_APP + 2;

static TARGET: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
static INJECTOR: AtomicU32 = AtomicU32::new(0);
static ENABLED: AtomicBool = AtomicBool::new(true);
static MAY_INJECT: AtomicBool = AtomicBool::new(true);

thread_local! {
    static STATE: RefCell<WinKey> = const { RefCell::new(WinKey::new()) };
}

/// Starts the hook thread. `message` is posted to `target` on every lone tap.
pub fn start(target: HWND, message: u32) {
    TARGET.store(target.0 as isize, Relaxed);
    MESSAGE.store(message, Relaxed);
    std::thread::spawn(|| unsafe {
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        INJECTOR.store(GetCurrentThreadId(), Relaxed);
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == INJECT {
                claim_input();
            }
        }
    });
    std::thread::spawn(|| unsafe {
        THREAD.store(GetCurrentThreadId(), Relaxed);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let install = || {
            let on = ENABLED.load(Relaxed);
            on.then(|| SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), None, 0).ok()).flatten()
        };
        let mut msg = MSG::default();
        // Creates the message queue, so nothing posted from now on is lost.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let mut hook = install();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            // Never swap hooks in the middle of a shortcut.
            let busy = ENABLED.load(Relaxed) && STATE.with_borrow(|s| s.busy(GetTickCount64()));
            if msg.message == APPLY && !busy {
                if let Some(h) = hook.take() {
                    let _ = UnhookWindowsHookEx(h);
                }
                STATE.set(WinKey::new());
                hook = install();
            }
        }
    });
}

/// Removes the hook entirely while disabled. Used during full-screen games, so
/// nothing of ours sits between the keyboard and the game. Returns true if
/// this changed anything.
pub fn set_enabled(on: bool) -> bool {
    let changed = ENABLED.swap(on, Relaxed) != on;
    if changed {
        apply();
    }
    changed
}

pub fn enabled() -> bool {
    ENABLED.load(Relaxed)
}

fn apply() {
    let _ = unsafe { PostThreadMessageW(THREAD.load(Relaxed), APPLY, WPARAM(0), LPARAM(0)) };
}

fn pressed(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}

fn mouse_used() -> bool {
    // The low bit is set if the button was pressed since the previous call, so
    // every button must be read: `any` would stop at the first.
    #[allow(clippy::unnecessary_fold)]
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .iter()
        .fold(false, |used, b| unsafe { GetAsyncKeyState(b.0 as i32) } != 0 || used)
}

unsafe extern "system" fn proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let key = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if key.dwExtraInfo != TAG {
            let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let is_win = key.vkCode == VK_LWIN || key.vkCode == VK_RWIN;
            let now = unsafe { GetTickCount64() };
            let used = is_win && mouse_used();
            let (ctrl, shift, alt) = (pressed(VK_CONTROL), pressed(VK_SHIFT), pressed(VK_MENU));
            let action = STATE.with_borrow_mut(|s| {
                if used {
                    s.cancel();
                }
                s.key(key.vkCode, down, now, ctrl || shift || alt, ctrl && !shift && !alt)
            });
            if is_win && down {
                // Injecting from inside the callback can exceed the time limit,
                // and Windows then drops the hook for good.
                let _ = unsafe { PostThreadMessageW(INJECTOR.load(Relaxed), INJECT, WPARAM(0), LPARAM(0)) };
            }
            match action {
                Action::Pass => {}
                Action::LoneTap => notify(),
                Action::Open => {
                    notify();
                    return LRESULT(1);
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn notify() {
    let hwnd = HWND(TARGET.load(Relaxed) as *mut _);
    let _ = unsafe { PostMessageW(Some(hwnd), MESSAGE.load(Relaxed), WPARAM(0), LPARAM(0)) };
}

fn send(keys: &[(VIRTUAL_KEY, bool)]) -> bool {
    let inputs: Vec<INPUT> = keys
        .iter()
        .map(|(vk, up)| {
            let mut flags = KEYBD_EVENT_FLAGS(0);
            if *up {
                flags |= KEYEVENTF_KEYUP;
            }
            if vk.0 as u32 == VK_LWIN || vk.0 as u32 == VK_RWIN {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT { wVk: *vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: TAG },
                },
            }
        })
        .collect();
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

/// Whether a game must not notice us.
pub fn may_inject() -> bool {
    MAY_INJECT.load(Relaxed)
}

/// With `false`, nothing here ever simulates a key.
pub fn allow_injection(on: bool) {
    MAY_INJECT.store(on, Relaxed);
}

/// Injects a harmless key so Windows lets this process take the foreground.
pub fn claim_input() {
    if !MAY_INJECT.load(Relaxed) {
        return;
    }
    send(&[(VIRTUAL_KEY(VK_MASK), false), (VIRTUAL_KEY(VK_MASK), true)]);
}

/// Windows removes slow hooks without telling anyone, so call this now and then
/// to install a fresh one. Raw input could detect the loss, but registering for
/// it makes Windows ignore our mask key while our own window has the focus.
pub fn renew() {
    if enabled() {
        apply();
    }
}