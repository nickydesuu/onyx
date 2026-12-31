//! Swapping the programs for the ones of a newer release.

use crate::system;
use std::{
    fs,
    path::{Path, PathBuf},
    thread::sleep,
    time::Duration,
};
pub use win_hooks::release::{Problem, Release};
use win_hooks::{
    release::{self, PROGRAMS},
    signal::daemon_running,
};

/// The same two programs in version 0.1.0. Releases also carry them under
/// these names, because that version asks for them when it updates itself.
const OLD_PROGRAMS: [&str; 2] = ["appcustom-daemon.exe", "appcustom-studio.exe"];
/// Passed to the new studio after an update.
pub const UPDATED: &str = "--updated";

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// `None` if this is already the newest version.
pub fn check() -> Result<Option<Release>, Problem> {
    release::newer_than(current())
}

/// Downloads, checks and swaps the programs, then starts the bar again if it
/// was running. `progress` goes from 0 to 1.
pub fn install(release: &Release, progress: impl Fn(f32)) -> Result<(), Problem> {
    let dir = folder().ok_or(Problem::CannotWrite)?;
    let share = 1.0 / release.files.len() as f32;
    for (i, f) in release.files.iter().enumerate() {
        let bytes = f.download(|p| progress((i as f32 + p) * share))?;
        fs::write(staged(&dir, &f.name), bytes).map_err(|_| Problem::CannotWrite)?;
    }

    let running = daemon_running();
    if running {
        system::run_daemon_and_wait(&["--quit"]);
    }
    let restart = || {
        if running {
            system::run_daemon(&[]);
        }
    };
    if swap(&dir).is_err() {
        restart();
        return Err(Problem::CannotWrite);
    }
    if running && !starts() {
        system::run_daemon_and_wait(&["--quit"]);
        undo(&dir);
        restart();
        return Err(Problem::RolledBack);
    }
    Ok(())
}

/// Starts the new bar and watches it for a moment.
fn starts() -> bool {
    if !system::run_daemon(&[]) {
        return false;
    }
    (0..30).any(|_| {
        sleep(Duration::from_millis(100));
        daemon_running()
    }) && {
        sleep(Duration::from_secs(3));
        daemon_running()
    }
}

fn folder() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

fn staged(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.new"))
}

fn previous(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.old"))
}

/// All programs change or none does. Windows allows renaming a running
/// program, though not overwriting it.
fn swap(dir: &Path) -> std::io::Result<()> {
    clean_up_in(dir);
    for name in PROGRAMS {
        let step = || {
            if dir.join(name).exists() {
                retry(|| fs::rename(dir.join(name), previous(dir, name)))?;
            }
            fs::rename(staged(dir, name), dir.join(name))
        };
        if let Err(e) = step() {
            undo(dir);
            return Err(e);
        }
    }
    Ok(())
}

/// The guard may still be closing, and antivirus likes to look at new files.
fn retry(f: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    for _ in 0..20 {
        if f().is_ok() {
            return Ok(());
        }
        sleep(Duration::from_millis(100));
    }
    f()
}

fn undo(dir: &Path) {
    for name in PROGRAMS {
        if previous(dir, name).exists() {
            // Puts the new one aside first: it may be running.
            let _ = fs::rename(dir.join(name), staged(dir, name));
            let _ = retry(|| fs::rename(previous(dir, name), dir.join(name)));
        }
    }
}

/// Where the new program is, given the path of the running one: Windows may
/// report the name it was moved to.
pub fn installed(running: &Path) -> PathBuf {
    running.with_file_name(PROGRAMS[1])
}

/// Removes what an earlier update left behind. The previous studio may need a
/// moment to close, so this keeps trying on another thread.
pub fn clean_up() {
    let Some(dir) = folder() else { return };
    std::thread::spawn(move || {
        let files: Vec<PathBuf> = PROGRAMS
            .iter()
            .chain(&OLD_PROGRAMS)
            .flat_map(|n| [staged(&dir, n), previous(&dir, n)])
            .chain(OLD_PROGRAMS.map(|n| dir.join(n)))
            .collect();
        for _ in 0..20 {
            if files.iter().filter(|f| f.exists()).all(|f| fs::remove_file(f).is_ok()) {
                break;
            }
            sleep(Duration::from_millis(500));
        }
    });
}

/// Version 0.1.0 has just installed this program under its old name. Takes the
/// new names and returns true if the studio was opened again with its own.
pub fn take_new_names() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let old_name = exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case(OLD_PROGRAMS[1]));
    let Some(dir) = exe.parent().filter(|_| old_name) else { return false };
    let old_bar = dir.join(OLD_PROGRAMS[0]);
    let copied = fs::copy(&old_bar, dir.join(PROGRAMS[0])).and_then(|_| fs::copy(&exe, dir.join(PROGRAMS[1])));
    if copied.is_err() {
        return false;
    }
    if daemon_running() {
        let _ = std::process::Command::new(&old_bar).arg("--quit").status();
        system::run_daemon(&[]);
    }
    std::process::Command::new(dir.join(PROGRAMS[1])).arg(UPDATED).spawn().is_ok()
}

fn clean_up_in(dir: &Path) {
    for name in PROGRAMS {
        let _ = fs::remove_file(previous(dir, name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_is_all_or_nothing() {
        let dir = std::env::temp_dir().join(format!("onyx-update-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let read = |n: &str| fs::read_to_string(dir.join(n)).unwrap();
        for n in PROGRAMS {
            fs::write(dir.join(n), "one").unwrap();
        }
        // Only one of the two was downloaded.
        fs::write(staged(&dir, PROGRAMS[0]), "two").unwrap();
        assert!(swap(&dir).is_err());
        assert_eq!((read(PROGRAMS[0]), read(PROGRAMS[1])), ("one".into(), "one".into()));

        for n in PROGRAMS {
            fs::write(staged(&dir, n), "two").unwrap();
        }
        swap(&dir).unwrap();
        assert_eq!((read(PROGRAMS[0]), read(PROGRAMS[1])), ("two".into(), "two".into()));
        undo(&dir);
        assert_eq!((read(PROGRAMS[0]), read(PROGRAMS[1])), ("one".into(), "one".into()));
        fs::remove_dir_all(&dir).unwrap();
    }
}
