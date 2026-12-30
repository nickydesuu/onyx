use std::{fs, io, path::{Path, PathBuf}};

fn user_folder() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// Everything lives in `%USERPROFILE%\.onyx`.
pub fn home() -> PathBuf {
    user_folder().join(".onyx")
}

/// The program used to be called appcustom. Call before reading anything.
pub fn adopt_old_home() {
    let _ = adopt(&user_folder().join(".appcustom"), &home());
}

fn adopt(old: &Path, new: &Path) -> io::Result<()> {
    if old.is_dir() && !new.exists() {
        fs::rename(old, new)?;
    }
    Ok(())
}
/// Write to a sibling file and rename, so readers never see half a file.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    {
        use io::Write;
        let mut f = fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_are_kept_but_never_overwrite_new_ones() {
        let base = std::env::temp_dir().join(format!("onyx-home-{}", std::process::id()));
        let (old, new) = (base.join("old"), base.join("new"));
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("config.toml"), "mine").unwrap();
        adopt(&old, &new).unwrap();
        assert_eq!(fs::read_to_string(new.join("config.toml")).unwrap(), "mine");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("config.toml"), "other").unwrap();
        adopt(&old, &new).unwrap();
        assert_eq!(fs::read_to_string(new.join("config.toml")).unwrap(), "mine");
        fs::remove_dir_all(&base).unwrap();
    }
}