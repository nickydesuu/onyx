//! The studio, which is a separate program next to this one.

use crate::{launcher, log};
use shell_core::lang::tr;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};
use win_hooks::{release, start_menu};
use windows::{core::HSTRING, Win32::UI::WindowsAndMessaging::*};

pub fn path() -> Option<PathBuf> {
    std::env::current_exe().ok().map(|p| p.with_file_name(release::STUDIO)).filter(|p| p.exists())
}

static BUSY: AtomicBool = AtomicBool::new(false);
/// Someone is waiting for it to open.
static WANTED: AtomicBool = AtomicBool::new(false);

pub fn open() {
    if let Some(p) = path() {
        return launcher::open(p.to_string_lossy().into_owned());
    }
    WANTED.store(true, Relaxed);
    install();
}

/// Downloads it if only the bar was, so that one file is enough to have
/// everything. Quiet unless someone is waiting for it.
pub fn install() {
    if path().is_some() || BUSY.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        fetch();
        BUSY.store(false, Relaxed);
    });
}

fn fetch() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    let result = release::fetch(release::STUDIO, env!("CARGO_PKG_VERSION"), dir);
    if result.is_ok() {
        start_menu::add(&exe);
    }
    let wanted = WANTED.swap(false, Relaxed);
    match result {
        Ok(()) if wanted => open(),
        Ok(()) => {}
        Err(e) => {
            log::write(&format!("could not download the studio: {e:?}"));
            let question = tr(
                "No se ha podido descargar el programa de ajustes de Onyx.\n\n¿Abrir la página de descarga? Guarda onyx-studio.exe en la misma carpeta que onyx.exe.",
                "The settings program of Onyx could not be downloaded.\n\nOpen the download page? Save onyx-studio.exe in the same folder as onyx.exe.",
            );
            if wanted && ask(question) {
                launcher::open(release::PAGE.into());
            }
        }
    }
}
fn ask(question: &str) -> bool {
    let style = MB_YESNO | MB_SETFOREGROUND | MB_TOPMOST | MB_ICONWARNING;
    unsafe { MessageBoxW(None, &HSTRING::from(question), &HSTRING::from("Onyx"), style) == IDYES }
}

#[cfg(test)]
mod tests {
    /// Downloads next to the test program: run a copy in an empty folder, with
    /// its own `APPDATA` and `USERPROFILE`.
    #[test]
    #[ignore]
    fn installs_quietly() {
        super::install();
        while super::BUSY.load(super::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// The same, asked for by someone, who hears about it if it fails.
    #[test]
    #[ignore]
    fn installs_and_opens() {
        super::WANTED.store(true, super::Relaxed);
        installs_quietly();
        // Ending while the other program starts would leave it half made.
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
}
