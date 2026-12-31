//! What is published on GitHub, and downloading it.
//!
//! A release carries the two programs as separate files. GitHub publishes the
//! SHA-256 of each one; nothing is used unless it matches. What this trusts is
//! the GitHub account that owns the releases, over HTTPS.

use crate::http;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub const BAR: &str = "onyx.exe";
pub const STUDIO: &str = "onyx-studio.exe";
pub const PROGRAMS: [&str; 2] = [BAR, STUDIO];
/// For a person to download them by hand.
pub const PAGE: &str = "https://github.com/nickydesuu/onyx/releases/latest";

const OWNER: &str = "https://github.com/nickydesuu/";
const RELEASES: &str = "https://api.github.com/repos/nickydesuu/onyx/releases";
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
    pub files: Vec<File>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub name: String,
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

/// `None` if `current` is already the newest version.
pub fn newer_than(current: &str) -> Result<Option<Release>, Problem> {
    newer(&ask("latest")?, current)
}

/// Puts one of the programs in `dir`, of the same version as the one running.
pub fn fetch(name: &str, version: &str, dir: &Path) -> Result<(), Problem> {
    let release = complete(parse(&ask(&format!("tags/v{version}"))?)?)?;
    let file = release.files.iter().find(|f| f.name == name).ok_or(Problem::Incomplete)?;
    let bytes = file.download(|_| {})?;
    let partial = dir.join(format!("{name}.new"));
    fs::write(&partial, bytes).and_then(|_| fs::rename(&partial, dir.join(name))).map_err(|_| Problem::CannotWrite)
}

fn ask(which: &str) -> Result<Vec<u8>, Problem> {
    http::get(&format!("{RELEASES}/{which}"), 4 * 1024 * 1024, |_| {}).map_err(|e| match e {
        http::Error::Status(404) => Problem::NothingPublished,
        http::Error::Status(403 | 429) => Problem::TooManyChecks,
        _ => Problem::Offline,
    })
}

fn parse(json: &[u8]) -> Result<ApiRelease, Problem> {
    serde_json::from_slice(json).map_err(|_| Problem::Incomplete)
}

fn newer(json: &[u8], current: &str) -> Result<Option<Release>, Problem> {
    let api = parse(json)?;
    match (numbers(api.tag_name.trim_start_matches('v')), numbers(current)) {
        (Some(new), Some(now)) if new > now => complete(api).map(Some),
        (None, _) => Err(Problem::Incomplete),
        _ => Ok(None),
    }
}

fn complete(api: ApiRelease) -> Result<Release, Problem> {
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
    let version = api.tag_name.trim_start_matches('v').to_string();
    Ok(Release { version, notes: api.body.unwrap_or_default().trim().to_string(), files })
}

fn numbers(v: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = v.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

impl File {
    /// The checked contents. `progress` goes from 0 to 1.
    pub fn download(&self, progress: impl Fn(f32)) -> Result<Vec<u8>, Problem> {
        let bytes = http::get(&self.url, MAX_PROGRAM, progress).map_err(|_| Problem::Offline)?;
        verify(&bytes, &self.sha256)?;
        Ok(bytes)
    }
}

fn verify(bytes: &[u8], sha256: &str) -> Result<(), Problem> {
    let hex: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    if hex == sha256 { Ok(()) } else { Err(Problem::Tampered) }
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

    /// Needs a connection: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn missing_program_is_fetched() {
        let dir = std::env::temp_dir().join(format!("onyx-fetch-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(fetch(STUDIO, "0.4.8", &dir), Ok(()));
        assert!(fs::read(dir.join(STUDIO)).unwrap().starts_with(b"MZ"));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(fetch(STUDIO, "0.0.1", &dir), Err(Problem::NothingPublished));
        fs::remove_dir_all(&dir).unwrap();
    }
}
