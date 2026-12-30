//! Updates from GitHub releases.
//!
//! A release carries the two programs as separate files. GitHub publishes the
//! SHA-256 of each one; nothing is installed unless it matches. What this
//! trusts is the GitHub account that owns the releases, over HTTPS.

use crate::{http, system};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    thread::sleep,
    time::Duration,
};
use win_hooks::signal::daemon_running;

const OWNER: &str = "https://github.com/nickydesuu/";
const LATEST: &str = "https://api.github.com/repos/nickydesuu/onyx/releases/latest";
const PROGRAMS: [&str; 2] = ["onyx.exe", "onyx-studio.exe"];
/// The same two programs in version 0.1.0. Releases also carry them under
/// these names, because that version asks for them when it updates itself.
const OLD_PROGRAMS: [&str; 2] = ["appcustom-daemon.exe", "appcustom-studio.exe"];
/// Passed to the new studio after an update.
pub const UPDATED: &str = "--updated";
const MAX_PROGRAM: usize = 100 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub enum Problem {
    /// No release yet, or the repository is private.
    NothingPublished,
    Offline,
    /// GitHub allows 60 questions per hour from each connection.
    TooManyChecks,
    /// The file is not the one that was published.
    Tampered,
    /// The release lacks a program or its checksum.
    Incomplete,
    CannotWrite,
    /// The new version did not start; the old one is back.
    RolledBack,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    files: Vec<File>,
}

#[derive(Debug, Clone, PartialEq)]
struct File {
    name: String,
    url: String,
    sha256: String,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// `None` if this is already the newest version.
pub fn check() -> Result<Option<Release>, Problem> {
    let body = http::get(LATEST, 4 * 1024 * 1024, |_| {}).map_err(|e| match e {
        http::Error::Status(404) => Problem::NothingPublished,
        http::Error::Status(403 | 429) => Problem::TooManyChecks,
        _ => Problem::Offline,
    })?;
    newer(&body, current())
}

fn newer(json: &[u8], current: &str) -> Result<Option<Release>, Problem> {
    let api: ApiRelease = serde_json::from_slice(json).map_err(|_| Problem::Incomplete)?;
    let version = api.tag_name.trim_start_matches('v').to_string();
    match (numbers(&version), numbers(current)) {
        (Some(new), Some(now)) if new > now => {}
        (None, _) => return Err(Problem::Incomplete),
        _ => return Ok(None),
    }
    let files = PROGRAMS
        .iter()
        .map(|name| {
            let a = api.assets.iter().find(|a| a.name == *name)?;
            let sha256 = a.digest.as_deref()?.strip_prefix("sha256:")?.to_lowercase();
            (a.browser_download_url.starts_with(OWNER) && sha256.len() == 64).then(|| File {
                name: name.to_string(),
                url: a.browser_download_url.clone(),
                sha256,
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(Problem::Incomplete)?;
    Ok(Some(Release { version, notes: api.body.unwrap_or_default().trim().to_string(), files }))
}

fn numbers(v: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = v.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// Downloads, checks and swaps the programs, then starts the bar again if it
/// was running. `progress` goes from 0 to 1.
pub fn install(release: &Release, progress: impl Fn(f32)) -> Result<(), Problem> {
    let dir = folder().ok_or(Problem::CannotWrite)?;
    let share = 1.0 / release.files.len() as f32;
    for (i, f) in release.files.iter().enumerate() {
        let bytes = http::get(&f.url, MAX_PROGRAM, |p| progress((i as f32 + p) * share)).map_err(|_| Problem::Offline)?;
        verify(&bytes, &f.sha256)?;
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

fn verify(bytes: &[u8], sha256: &str) -> Result<(), Problem> {
    let hex: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    if hex == sha256 { Ok(()) } else { Err(Problem::Tampered) }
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

    fn json(tag: &str, owner: &str, digest: &str, names: &[&str]) -> Vec<u8> {
        let assets: Vec<String> = names
            .iter()
            .map(|n| format!(r#"{{"name":"{n}","browser_download_url":"{owner}onyx/releases/download/{tag}/{n}","digest":{digest}}}"#))
            .collect();
        format!(r#"{{"tag_name":"{tag}","body":" Notes ","assets":[{}]}}"#, assets.join(",")).into_bytes()
    }

    fn good() -> String {
        format!("\"sha256:{}\"", "a".repeat(64))
    }

    #[test]
    fn versions_compare_as_numbers() {
        let find = |tag: &str, now| newer(&json(tag, OWNER, &good(), &PROGRAMS), now);
        assert_eq!(find("v0.10.0", "0.9.0").unwrap().unwrap().version, "0.10.0");
        assert_eq!(find("v0.1.0", "0.1.0"), Ok(None));
        assert_eq!(find("v0.1.0", "0.2.0"), Ok(None), "never goes back");
        assert_eq!(find("nightly", "0.1.0"), Err(Problem::Incomplete));
    }

    #[test]
    fn suspicious_releases_are_refused() {
        let find = |owner, digest: &str, names: &[&str]| newer(&json("v9.0.0", owner, digest, names), "0.1.0");
        assert!(find(OWNER, &good(), &PROGRAMS).is_ok());
        assert_eq!(find("https://evil.example/", &good(), &PROGRAMS), Err(Problem::Incomplete));
        assert_eq!(find(OWNER, "null", &PROGRAMS), Err(Problem::Incomplete));
        assert_eq!(find(OWNER, "\"sha256:abc\"", &PROGRAMS), Err(Problem::Incomplete));
        assert_eq!(find(OWNER, &good(), &PROGRAMS[..1]), Err(Problem::Incomplete));
        assert_eq!(newer(b"<html>", "0.1.0"), Err(Problem::Incomplete));
    }

    #[test]
    fn checksum() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(verify(b"abc", abc), Ok(()));
        assert_eq!(verify(b"abd", abc), Err(Problem::Tampered));
    }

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

    /// Needs a connection: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn real_download_from_github() {
        let api = "https://api.github.com/repos/rust-lang/mdBook/releases/latest";
        let release: ApiRelease = serde_json::from_slice(&http::get(api, 4 << 20, |_| {}).unwrap()).unwrap();
        let a = release.assets.iter().find(|a| a.name.contains("windows")).unwrap();
        let sum = a.digest.as_deref().unwrap().strip_prefix("sha256:").unwrap();
        let last = std::cell::Cell::new(0.0);
        let bytes = http::get(&a.browser_download_url, MAX_PROGRAM, |p| last.set(p)).unwrap();
        assert_eq!(verify(&bytes, sum), Ok(()));
        assert_eq!(last.get(), 1.0);
        let missing = "https://api.github.com/repos/rust-lang/this-does-not-exist/releases/latest";
        assert_eq!(http::get(missing, 1 << 20, |_| {}), Err(http::Error::Status(404)));
    }
}
