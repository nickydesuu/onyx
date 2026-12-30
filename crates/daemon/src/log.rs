use std::{fs, io::Write};
use windows::Win32::System::SystemInformation::GetLocalTime;

fn path() -> std::path::PathBuf {
    shell_core::files::home().join("daemon.log")
}

/// Starts a fresh log for this run.
pub fn start() {
    let _ = fs::create_dir_all(shell_core::files::home());
    let _ = fs::write(path(), "");
    write(concat!("start ", env!("CARGO_PKG_VERSION")));
}

pub fn write(text: &str) {
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path()) {
        let t = unsafe { GetLocalTime() };
        let _ = writeln!(
            f,
            "{:02}:{:02}:{:02}.{:03} [{}] {text}",
            t.wHour, t.wMinute, t.wSecond, t.wMilliseconds, std::process::id()
        );
    }
}
