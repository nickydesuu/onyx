//! Entry of Onyx in the user's own Start menu, which is also what makes it show
//! up in searches. It opens the studio.

use std::path::{Path, PathBuf};
use windows::{
    core::{Interface, Result, HSTRING},
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        },
        UI::Shell::{IShellLinkW, ShellLink},
    },
};

const STUDIO: &str = "onyx-studio.exe";

fn shortcut() -> Option<PathBuf> {
    let programs = PathBuf::from(std::env::var_os("APPDATA")?).join("Microsoft\\Windows\\Start Menu\\Programs");
    programs.is_dir().then(|| programs.join("Onyx.lnk"))
}

pub fn is_there() -> bool {
    shortcut().is_some_and(|p| p.exists())
}

/// `program` is either of the two, since they are always together.
pub fn add(program: &Path) -> bool {
    let studio = program.with_file_name(STUDIO);
    let Some(at) = shortcut().filter(|_| studio.exists()) else { return false };
    // Its own thread, to leave alone how the caller uses COM.
    std::thread::spawn(move || write(&studio, &at).is_ok()).join().unwrap_or(false)
}

pub fn remove() -> bool {
    shortcut().is_some_and(|p| std::fs::remove_file(p).is_ok())
}

fn write(target: &Path, at: &Path) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target))?;
        if let Some(dir) = target.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir))?;
        }
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(at), true)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shortcut_file_is_written() {
        let at = std::env::temp_dir().join(format!("onyx-{}.lnk", std::process::id()));
        super::write(&std::env::current_exe().unwrap(), &at).unwrap();
        assert!(std::fs::metadata(&at).unwrap().len() > 100);
        std::fs::remove_file(&at).unwrap();
    }
}