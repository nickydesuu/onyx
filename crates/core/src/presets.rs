//! Ready-made looks, for the studio and the control panel.

use crate::config::{Theme, AUTO};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    pub name: &'static str,
    pub glass: bool,
    pub tint: f32,
    pub radius: f32,
    pub accent: &'static str,
    pub background: &'static str,
}

const fn p(name: &'static str, glass: bool, tint: f32, radius: f32, accent: &'static str, background: &'static str) -> Preset {
    Preset { name, glass, tint, radius, accent, background }
}

pub const PRESETS: [Preset; 17] = [
    p("Midnight Glass", true, 0.62, 18.0, "#a78bfa", "#000000"),
    p("OLED Pure Black", false, 1.0, 18.0, "#f5f5f5", "#000000"),
    p("Cupertino Frost", true, 0.34, 20.0, "#0a84ff", "#000000"),
    p("Silk", true, 0.42, 26.0, "#2dd4bf", "#e5e7eb"),
    p("Crystal", true, 0.16, 26.0, "#0a84ff", "#1c1c22"),
    p("Minimal Pill", true, 0.78, 40.0, "#34d399", "#000000"),
    p("Compact Pro", false, 1.0, 8.0, "#fb923c", "#000000"),
    p("Rosé", true, 0.5, 24.0, "#fb7185", "#000000"),
    p("Deep Ocean", true, 0.72, 20.0, "#38bdf8", "#0b1f3a"),
    p("Forest", true, 0.74, 18.0, "#a3e635", "#14301b"),
    p("Nebula", true, 0.7, 26.0, "#e879f9", "#2a0f3d"),
    p("Ember", true, 0.76, 16.0, "#f97316", "#3a1408"),
    p("Dracula", false, 1.0, 14.0, "#f472b6", "#282a36"),
    p("Nordic", false, 1.0, 14.0, "#38bdf8", "#3b4252"),
    p("Daylight", true, 0.8, 20.0, "#0a84ff", "#f5f5f7"),
    p("Sakura", true, 0.82, 28.0, "#ec4899", "#fde8ef"),
    p("Paper", false, 1.0, 12.0, "#b45309", "#fdf6e3"),
];

pub fn named(name: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.name == name)
}

impl Preset {
    /// Leaves the font and the border as they are.
    pub fn apply(&self, t: &mut Theme) {
        t.glass = self.glass;
        t.tint = self.tint;
        t.radius = self.radius;
        t.accent = self.accent.into();
        t.background = self.background.into();
        t.text = AUTO.into();
    }

    pub fn is_on(&self, t: &Theme) -> bool {
        let mut with = t.clone();
        self.apply(&mut with);
        (with.tint - t.tint).abs() < 0.01 && Theme { tint: t.tint, ..with } == *t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applying_one_turns_only_that_one_on() {
        for a in &PRESETS {
            let mut t = Theme { font: "Arial".into(), ..Theme::default() };
            a.apply(&mut t);
            let on: Vec<_> = PRESETS.iter().filter(|p| p.is_on(&t)).map(|p| p.name).collect();
            assert_eq!((on, t.font.as_str()), (vec![a.name], "Arial"));
        }
    }
}
