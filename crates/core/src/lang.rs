//! Spanish or English, chosen in the settings or taken from Windows.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// Same as Windows.
    #[default]
    Auto,
    Es,
    En,
}

static SYSTEM_SPANISH: AtomicBool = AtomicBool::new(false);
static CHOICE: AtomicU8 = AtomicU8::new(0);

pub fn set_system(spanish: bool) {
    SYSTEM_SPANISH.store(spanish, Relaxed);
}

/// Returns true if the language on screen changes.
pub fn choose(l: Language) -> bool {
    let before = spanish();
    CHOICE.store(l as u8, Relaxed);
    spanish() != before
}

pub fn spanish() -> bool {
    match CHOICE.load(Relaxed) {
        c if c == Language::Es as u8 => true,
        c if c == Language::En as u8 => false,
        _ => SYSTEM_SPANISH.load(Relaxed),
    }
}

/// Name Windows uses for the chosen language; `None` keeps the user's formats.
pub fn locale() -> Option<&'static str> {
    match CHOICE.load(Relaxed) {
        c if c == Language::Es as u8 => Some("es-ES"),
        c if c == Language::En as u8 => Some("en-US"),
        _ => None,
    }
}

pub fn tr(es: &'static str, en: &'static str) -> &'static str {
    if spanish() { es } else { en }
}
