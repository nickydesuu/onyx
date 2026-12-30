//! A second, tiny process that puts Windows back if the daemon dies or hangs.
//! It also owns the panic hotkey, so the hotkey works when the daemon does not.

use shell_core::{config::GameMode, journal::Journal};
use std::{os::windows::process::CommandExt, process::Command, thread::sleep, time::Duration};
use win_hooks::{
    apps, games,
    signal::{daemon_running, paused, quit_event, reload_event, Presence},
    taskbar,
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
        System::Threading::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn spawn() -> Option<u32> {
    Command::new(std::env::current_exe().ok()?)
        .args(["--guard", &std::process::id().to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()
        .map(|c| c.id())
}

#[derive(PartialEq)]
pub enum Request {
    Quit,
    Reload,
}

/// Starts the guard and keeps it alive. `ask` runs when another process wants
/// something from the daemon. Returns false if the guard could not be started.
pub fn supervise(ask: impl Fn(Request) + Send + 'static) -> bool {
    let quit = quit_event();
    let _ = unsafe { ResetEvent(quit) };
    let Some(first) = spawn() else { return false };
    let (quit, reload) = (quit.0 as isize, reload_event().0 as isize);
    std::thread::spawn(move || {
        let (quit, reload) = (HANDLE(quit as *mut _), HANDLE(reload as *mut _));
        let mut pid = first;
        for _ in 0..20 {
            let Ok(guard) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else {
                break;
            };
            let signalled = loop {
                let s = unsafe { WaitForMultipleObjects(&[quit, reload, guard], false, INFINITE) };
                if s.0 != WAIT_OBJECT_0.0 + 1 {
                    break s;
                }
                ask(Request::Reload);
            };
            let _ = unsafe { CloseHandle(guard) };
            if signalled == WAIT_OBJECT_0 {
                return ask(Request::Quit);
            }
            crate::log::write("guard died, starting another");
            sleep(Duration::from_millis(500));
            match spawn() {
                Some(p) => pid = p,
                None => break,
            }
        }
        // Never run unprotected.
        crate::log::write("guard cannot be kept alive, quitting");
        ask(Request::Quit);
    });
    true
}

/// Starts the process that brings Onyx back after a game.
pub fn pause() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    Command::new(exe).arg("--after-game").creation_flags(CREATE_NO_WINDOW).spawn().is_ok()
}

/// No hooks, windows or hotkeys here: it only looks, now and then, whether the
/// game is still open. Asking Onyx to quit ends the wait.
pub fn wait_for_game() {
    let Some(presence) = Presence::paused() else { return };
    // The bar leaves first.
    for _ in 0..50 {
        if !daemon_running() {
            break;
        }
        sleep(Duration::from_millis(100));
    }
    let quit = quit_event();
    let _ = unsafe { ResetEvent(quit) };
    let mut clear = 0;
    // Games close and open windows while they load: wait for a steady "no".
    while clear < 3 {
        if unsafe { WaitForSingleObject(quit, 2000) } == WAIT_OBJECT_0 || daemon_running() {
            return;
        }
        let list = crate::app::load_config().games;
        clear = if list.mode == GameMode::Off && games::running(&list.list).is_some() { 0 } else { clear + 1 };
    }
    crate::log::write("the game is closed, coming back");
    drop(presence);
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).spawn();
    }
}

pub fn run(daemon: u32) {
    const ACCESS: PROCESS_ACCESS_RIGHTS = PROCESS_ACCESS_RIGHTS(PROCESS_SYNCHRONIZE.0 | PROCESS_TERMINATE.0);
    unsafe {
        let Ok(process) = OpenProcess(ACCESS, false, daemon) else {
            return finish();
        };
        let mods = MOD_CONTROL | MOD_SHIFT | MOD_ALT | MOD_NOREPEAT;
        if let Err(e) = RegisterHotKey(None, 1, mods, b'R' as u32) {
            crate::log::write(&format!("panic hotkey unavailable: {e}"));
        }
        loop {
            let r = MsgWaitForMultipleObjects(Some(&[process]), false, INFINITE, QS_ALLINPUT);
            if r == WAIT_OBJECT_0 {
                break;
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_HOTKEY {
                    crate::log::write("panic hotkey");
                    stop(process);
                }
            }
        }
    }
    finish();
}

/// Asks nicely, then insists.
fn stop(process: HANDLE) {
    unsafe {
        let _ = SetEvent(quit_event());
        if WaitForSingleObject(process, 1500) != WAIT_OBJECT_0 {
            crate::log::write("daemon did not answer, terminating it");
            let _ = TerminateProcess(process, 1);
            WaitForSingleObject(process, 1000);
        }
    }
}

/// The daemon removes the journal when it exits cleanly.
fn finish() {
    apps::hide_start(false);
    if Journal::read().is_none() {
        return;
    }
    crate::log::write("daemon is gone, restoring Windows");
    restore_patiently();
}

fn restore_patiently() {
    // Explorer itself may be restarting.
    for _ in 0..60 {
        if taskbar::restore() {
            break;
        }
        sleep(Duration::from_millis(500));
    }
}

pub fn stop_everything() {
    unsafe {
        let _ = SetEvent(quit_event());
        for _ in 0..30 {
            if !daemon_running() && !paused() {
                break;
            }
            sleep(Duration::from_millis(100));
        }
    }
    apps::hide_start(false);
    restore_patiently();
}
