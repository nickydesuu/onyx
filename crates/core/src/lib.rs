//! Platform-independent pieces: configuration, crash-safety journal, search
//! ranking and the state machine that recognises a lone Windows-key tap.

pub mod board;
pub mod config;
pub mod files;
pub mod journal;
pub mod lang;
pub mod presets;
pub mod search;
pub mod versions;
pub mod winkey;

pub const APP_NAME: &str = "Onyx";
