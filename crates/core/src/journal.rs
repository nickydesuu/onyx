//! Remembers how the native taskbar was before we touched it.
//!
//! The file exists exactly while Windows is modified, so finding one at startup
//! means the previous run did not clean up after itself.

use serde::{Deserialize, Serialize};
use std::{fs, io, path::PathBuf};

use crate::files::{home, write_atomic};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Journal {
    /// `ABM_GETSTATE` value before we changed it.
    pub taskbar_state: u32,
}

fn path() -> PathBuf {
    home().join("restore.toml")
}

impl Journal {
    pub fn read() -> Option<Self> {
        toml::from_str(&fs::read_to_string(path()).ok()?).ok()
    }

    /// Never overwrites: an existing journal holds the real original state.
    pub fn begin(taskbar_state: u32) -> io::Result<Self> {
        if let Some(j) = Self::read() {
            return Ok(j);
        }
        let j = Self { taskbar_state };
        let text = toml::to_string(&j).map_err(io::Error::other)?;
        write_atomic(&path(), &text)?;
        Ok(j)
    }

    pub fn finish() {
        let _ = fs::remove_file(path());
    }
}
