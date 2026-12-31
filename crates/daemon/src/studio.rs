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

/// Offers to download it when only the bar was, which is easy to do.
pub fn open() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if let Some(p) = path() {
        return launcher::open(p.to_string_lossy().into_owned());
    }
    if BUSY.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        fetch();
        BUSY.store(false, Relaxed);
    });
}

fn fetch() {
    let question = tr(
        "Falta una parte de Onyx: el programa de ajustes (onyx-studio.exe).\n\n¿Descargarlo ahora? Son unos 13 MB y se abrirá solo al terminar.",
        "A part of Onyx is missing: the settings program (onyx-studio.exe).\n\nDownload it now? It is about 13 MB and will open by itself when done.",
    );
    if !ask(question, MB_ICONQUESTION) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    match release::fetch(release::STUDIO, env!("CARGO_PKG_VERSION"), dir) {
        Ok(()) => {
            start_menu::add(&exe);
            open();
        }
        Err(e) => {
            log::write(&format!("could not download the studio: {e:?}"));
            let question = tr(
                "No se ha podido descargar.\n\n¿Abrir la página de descarga? Guarda onyx-studio.exe en la misma carpeta que onyx.exe.",
                "It could not be downloaded.\n\nOpen the download page? Save onyx-studio.exe in the same folder as onyx.exe.",
            );
            if ask(question, MB_ICONWARNING) {
                launcher::open(release::PAGE.into());
            }
        }
    }
}

fn ask(question: &str, icon: MESSAGEBOX_STYLE) -> bool {
    let style = MB_YESNO | MB_SETFOREGROUND | MB_TOPMOST | icon;
    unsafe { MessageBoxW(None, &HSTRING::from(question), &HSTRING::from("Onyx"), style) == IDYES }
}

#[cfg(test)]
mod tests {
    /// Asks on screen and downloads next to the test program: run a copy in an
    /// empty folder, with its own `APPDATA` and `USERPROFILE`.
    #[test]
    #[ignore]
    fn asks_and_downloads() {
        super::fetch();
    }
}
