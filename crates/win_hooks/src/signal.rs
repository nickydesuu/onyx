//! Named objects through which the daemon, its guard and the studio talk. They
//! only exist inside the current user's session.
//!
//! They keep the program's first name, appcustom, on purpose: version 0.1.0
//! looks for them to know whether the update it installed is running.

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Threading::*,
    },
};

const DAEMON: PCWSTR = w!("Local\\appcustom.daemon");
/// The process that waits for a game to close.
const PAUSED: PCWSTR = w!("Local\\onyx.paused");
const STUDIO: PCWSTR = w!("Local\\appcustom.studio");

/// Asks the daemon to restore Windows and exit. Stays set until reset.
pub fn quit_event() -> HANDLE {
    unsafe { CreateEventW(None, true, false, w!("Local\\appcustom.quit")) }.unwrap_or_default()
}

/// Asks the daemon to read `config.toml` again.
pub fn reload_event() -> HANDLE {
    unsafe { CreateEventW(None, false, false, w!("Local\\appcustom.reload")) }.unwrap_or_default()
}

pub fn request_reload() {
    unsafe {
        let e = reload_event();
        let _ = SetEvent(e);
        let _ = CloseHandle(e);
    }
}

/// Held for as long as a program runs; Windows releases it even on a crash.
pub struct Presence(HANDLE);

impl Presence {
    /// `None` if another copy is already running.
    pub fn daemon() -> Option<Self> {
        Self::claim(DAEMON)
    }

    pub fn paused() -> Option<Self> {
        Self::claim(PAUSED)
    }

    pub fn studio() -> Option<Self> {
        Self::claim(STUDIO)
    }

    fn claim(name: PCWSTR) -> Option<Self> {
        if exists(name) {
            return None;
        }
        unsafe { CreateMutexW(None, false, name) }.ok().map(Self)
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub fn daemon_running() -> bool {
    exists(DAEMON)
}

/// Off for now, and back when the game closes.
pub fn paused() -> bool {
    exists(PAUSED)
}

pub fn studio_running() -> bool {
    exists(STUDIO)
}

fn exists(name: PCWSTR) -> bool {
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, name) } {
        Ok(h) => {
            let _ = unsafe { CloseHandle(h) };
            true
        }
        Err(_) => false,
    }
}
