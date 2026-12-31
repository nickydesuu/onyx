use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

use crate::{
    board::{self, Card, Widget},
    files::write_atomic,
    lang::Language,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub language: Language,
    /// Applies to the primary display unless a `[[monitor]]` rule matches it.
    pub primary: BarRule,
    /// Applies to every other display unless a `[[monitor]]` rule matches it.
    pub secondary: BarRule,
    pub theme: Theme,
    pub launcher: Launcher,
    pub motion: Motion,
    pub menu: Menu,
    pub games: Games,
    pub clock: Clock,
    pub status: StatusArea,
    pub player: Player,
    pub panel: Panel,
    pub previews: Previews,
    #[serde(skip_serializing_if = "Tray::is_empty")]
    pub tray: Tray,
    /// Apps that stay on the bar when they are closed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pin: Vec<Pin>,
    /// Per-display overrides.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub monitor: Vec<MonitorRule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub name: String,
    /// Matches the windows of the app: its application id or its program.
    pub key: String,
    /// What to open.
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorRule {
    /// Any part of the device path, e.g. "MSI3CE6". Stable across reboots,
    /// unlike `\\.\DISPLAY1`.
    pub id: String,
    #[serde(flatten)]
    pub bar: BarRule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// Floating pill sized to its content.
    Dock,
    /// Floating capsule of brighter glass, with a big centred clock.
    Capsule,
    /// Full width of the display.
    Edge,
}

impl Style {
    pub fn floats(self) -> bool {
        self != Self::Edge
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarRule {
    pub enabled: bool,
    pub style: Style,
    pub auto_hide: bool,
    /// A dock that is always visible becomes a strip under maximised windows.
    pub stretch: bool,
    /// Bar thickness, in 96-dpi units.
    pub height: f32,
    pub icon_size: f32,
    /// Between one app and the next.
    pub spacing: f32,
    /// Show windows from every display instead of just this one.
    pub all_windows: bool,
    pub reveal_delay_ms: u32,
    pub hide_delay_ms: u32,
}

impl Default for BarRule {
    fn default() -> Self {
        Self {
            enabled: true,
            style: Style::Dock,
            auto_hide: false,
            stretch: true,
            height: 56.0,
            icon_size: 32.0,
            spacing: 16.0,
            all_windows: true,
            reveal_delay_ms: 60,
            hide_delay_ms: 450,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    /// `false` paints solid black, which is best on OLED.
    pub glass: bool,
    /// Opacity of the black tint over the glass, 0 to 1.
    pub tint: f32,
    pub radius: f32,
    /// `#rrggbb`
    pub accent: String,
    /// Color of the bars, menus and cards.
    pub background: String,
    /// Color of texts and symbols; "auto" picks white or black, whichever is
    /// easier to read.
    pub text: String,
    /// Strength of the thin line around the bar, 0 to 1.
    pub border: f32,
    /// Font family; empty for the one of Windows 11.
    pub font: String,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            glass: true,
            tint: 0.62,
            radius: 18.0,
            accent: "#a78bfa".into(),
            background: "#000000".into(),
            text: AUTO.into(),
            border: 0.13,
            font: String::new(),
        }
    }
}

pub const AUTO: &str = "auto";
pub type Rgb = (f32, f32, f32);

impl Theme {
    pub fn accent_rgb(&self) -> Rgb {
        rgb(&self.accent).unwrap_or((0.655, 0.545, 0.98))
    }

    pub fn background_rgb(&self) -> Rgb {
        rgb(&self.background).unwrap_or((0.0, 0.0, 0.0))
    }

    pub fn text_rgb(&self) -> Rgb {
        let (r, g, b) = self.background_rgb();
        let light = 0.299 * r + 0.587 * g + 0.114 * b > 0.55;
        rgb(&self.text).unwrap_or(if light { (0.08, 0.08, 0.09) } else { (1.0, 1.0, 1.0) })
    }
}

pub fn rgb(text: &str) -> Option<Rgb> {
    let hex = text.trim_start_matches('#');
    let v = u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6)?;
    Some(((v >> 16 & 255) as f32 / 255.0, (v >> 8 & 255) as f32 / 255.0, (v & 255) as f32 / 255.0))
}

/// Drawing of the button that opens the launcher.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartIcon {
    Dots,
    /// Four flat squares, like Windows 11.
    Windows,
    Grid,
    Ring,
    Home,
    Search,
    /// The logo, in the color of the text.
    #[default]
    Onyx,
    /// The picture in `Launcher::image`.
    Image,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clock {
    pub time: bool,
    pub seconds: bool,
    /// 3:05 PM instead of 15:05.
    pub hour12: bool,
    /// Windows date pattern, such as "dd/MM/yyyy". Empty for no date.
    pub date: String,
    /// Date and time side by side.
    pub one_line: bool,
    /// Size of the time; the date follows it.
    pub size: f32,
    /// The time in the accent color.
    pub accent: bool,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            time: true,
            seconds: false,
            hour12: false,
            date: "ddd d MMM".into(),
            one_line: false,
            size: 13.5,
            accent: false,
        }
    }
}

/// Optional buttons next to the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Extra {
    Screenshot,
    Settings,
    Tasks,
    Power,
    Battery,
    Bluetooth,
    /// Opens the control panel; goes after the clock.
    Control,
    /// Thin mark at the very end that shows the desktop.
    Desktop,
}

impl Extra {
    /// In the order they take on the bar.
    pub const ALL: [Self; 8] = [
        Self::Screenshot,
        Self::Settings,
        Self::Tasks,
        Self::Power,
        Self::Battery,
        Self::Bluetooth,
        Self::Control,
        Self::Desktop,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusArea {
    pub network: bool,
    pub volume: bool,
    pub extra: Vec<Extra>,
}

impl Default for StatusArea {
    fn default() -> Self {
        Self { network: true, volume: true, extra: Vec::new() }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    #[default]
    Spotify,
    /// Whatever is playing: browsers, video players…
    Any,
}

/// The song that is playing, on the bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Player {
    pub enabled: bool,
    pub source: Source,
    /// Takes the place of the clock while there is a song.
    pub hide_clock: bool,
    /// The picture of the song as the background.
    pub cover: bool,
    pub width: f32,
}

impl Default for Player {
    fn default() -> Self {
        Self { enabled: false, source: Source::default(), hide_clock: true, cover: true, width: 250.0 }
    }
}

/// What the control panel holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panel {
    pub connections: bool,
    pub volume: bool,
    pub brightness: bool,
    pub music: bool,
    /// Looks to switch to, by name.
    pub themes: Vec<String>,
}

impl Panel {
    /// As many as fit.
    pub const THEMES: usize = 3;
}

impl Default for Panel {
    fn default() -> Self {
        let themes = ["Silk", "Midnight Glass", "Nebula"].map(String::from).to_vec();
        Self { connections: true, volume: true, brightness: true, music: true, themes }
    }
}

/// What the launcher shows before typing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Home {
    /// The most used apps.
    #[default]
    Used,
    /// The ones pinned to the bar, and then the most used.
    Pinned,
    /// Every app, as big icons.
    All,
    /// Every app, from A to Z.
    List,
    /// Nothing but the search box.
    Search,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    pub latitude: f32,
    pub longitude: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Launcher {
    /// Open the launcher with a lone Windows-key tap.
    pub win_key: bool,
    pub icon: StartIcon,
    /// Picture file for the button.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub image: String,
    /// Against the size of the apps; without it, what suits the icon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    /// What shows up before typing.
    pub home: Home,
    /// Only version 0.6.3 wrote this one.
    #[serde(skip_serializing)]
    widgets: Vec<Widget>,
    /// Temperatures in Fahrenheit.
    pub fahrenheit: bool,
    pub note: String,
    pub countdown_name: String,
    /// As "2027-12-31".
    pub countdown_date: String,
    pub photo: String,
    /// City of the weather.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// The ones at the top, each with its place.
    #[serde(rename = "card", skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<Card>,
}

impl Launcher {
    /// Size of the button against the apps.
    pub fn button_size(&self) -> f32 {
        // The logo is bold: a bit smaller it does not outshine the apps.
        self.size.unwrap_or(if self.icon == StartIcon::Onyx { 0.88 } else { 1.0 })
    }
}

impl Default for Launcher {
    fn default() -> Self {
        Self {
            win_key: true,
            icon: StartIcon::default(),
            image: String::new(),
            size: None,
            home: Home::default(),
            widgets: Vec::new(),
            fahrenheit: false,
            note: String::new(),
            countdown_name: String::new(),
            countdown_date: String::new(),
            photo: String::new(),
            place: None,
            cards: Vec::new(),
        }
    }
}

/// What to do while a game with an anti-cheat is open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameMode {
    /// Stay on screen without listening to the keyboard or the mouse.
    #[default]
    Quiet,
    /// Turn off completely until the game closes.
    Off,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Games {
    pub mode: GameMode,
    /// Programs to add to the ones Onyx already knows, by file name.
    pub list: Vec<String>,
}

/// Icons of background programs, by file name. They win over the choice made
/// in Windows settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tray {
    /// Always on the bar.
    pub show: Vec<String>,
    /// Always behind the arrow.
    pub hide: Vec<String>,
}

impl Tray {
    pub fn is_empty(&self) -> bool {
        self.show.is_empty() && self.hide.is_empty()
    }

    pub fn on_bar(&self, exe: &str, windows_choice: bool) -> bool {
        let has = |l: &[String]| l.iter().any(|e| e.eq_ignore_ascii_case(exe));
        has(&self.show) || (windows_choice && !has(&self.hide))
    }

    pub fn set(&mut self, exe: &str, on_bar: bool) {
        self.show.retain(|e| !e.eq_ignore_ascii_case(exe));
        self.hide.retain(|e| !e.eq_ignore_ascii_case(exe));
        if on_bar { &mut self.show } else { &mut self.hide }.push(exe.to_string());
    }
}

/// Right-click menu of the desktop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Menu {
    pub enabled: bool,
    /// Extra entries.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<MenuCommand>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MenuCommand {
    pub name: String,
    /// Program, file, folder or web address.
    pub run: String,
    #[serde(default)]
    pub args: String,
}

impl Default for Menu {
    fn default() -> Self {
        Self { enabled: true, command: Vec::new() }
    }
}

/// The windows of an app in small, when the mouse rests on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Previews {
    pub enabled: bool,
    /// With the buttons of the music if the app is playing.
    pub music: bool,
}

impl Default for Previews {
    fn default() -> Self {
        Self { enabled: true, music: true }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Motion {
    pub speed: Speed,
    /// How many times faster than normal, instead of `speed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<f32>,
}

impl Motion {
    /// Multiplies every animation's duration; 0 means no animation.
    pub fn duration(&self) -> f32 {
        self.custom.map_or(self.speed.duration(), |times| 1.0 / times)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speed {
    Slow,
    #[default]
    Normal,
    Fast,
    VeryFast,
    Off,
}

impl Speed {
    /// Multiplies every animation's duration; 0 means no animation.
    pub fn duration(self) -> f32 {
        match self {
            Self::Slow => 2.0,
            Self::Normal => 1.0,
            Self::Fast => 0.5,
            Self::VeryFast => 0.25,
            Self::Off => 0.0,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: Language::default(),
            pin: Vec::new(),
            primary: BarRule::default(),
            secondary: BarRule {
                style: Style::Edge,
                auto_hide: false,
                height: 44.0,
                icon_size: 26.0,
                ..BarRule::default()
            },
            theme: Theme::default(),
            launcher: Launcher::default(),
            motion: Motion::default(),
            menu: Menu::default(),
            games: Games::default(),
            clock: Clock::default(),
            status: StatusArea::default(),
            player: Player::default(),
            panel: Panel::default(),
            previews: Previews::default(),
            tray: Tray::default(),
            monitor: Vec::new(),
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut c: Config = toml::from_str(text).map_err(|e| e.to_string())?;
        c.clamp();
        Ok(c)
    }

    /// Creates the file on first run. A broken file is left untouched and
    /// reported, and the defaults are used.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        match fs::read_to_string(path) {
            Ok(text) => match Self::parse(&text) {
                Ok(c) => (c, None),
                Err(e) => (Self::default(), Some(e)),
            },
            Err(_) => {
                let c = Self::default();
                let err = toml::to_string_pretty(&c)
                    .map_err(|e| e.to_string())
                    .and_then(|t| write_atomic(path, &t).map_err(|e| e.to_string()))
                    .err();
                (c, err)
            }
        }
    }

    /// Writes the settings into `text`, touching only what changed so the
    /// user's comments and layout survive.
    pub fn write_into(&self, text: &str) -> Result<String, String> {
        let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
        let new = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        let new: toml_edit::DocumentMut = new.parse().map_err(|e| format!("{e}"))?;
        // An empty `key = []` would clash with a `[[key]]` block added by hand.
        if self.monitor.is_empty() {
            doc.remove("monitor");
        }
        // Only version 0.4.0 wrote this one.
        if let Some(games) = doc.get_mut("games").and_then(|g| g.as_table_like_mut()) {
            games.remove("pause");
        }
        if self.tray.is_empty() {
            doc.remove("tray");
        }
        if let Some(launcher) = doc.get_mut("launcher").and_then(|l| l.as_table_like_mut()) {
            let l = &self.launcher;
            for (key, gone) in [("image", l.image.is_empty()), ("size", l.size.is_none()), ("place", l.place.is_none()), ("card", l.cards.is_empty()), ("widgets", true)] {
                if gone {
                    launcher.remove(key);
                }
            }
        }
        if self.motion.custom.is_none() {
            if let Some(motion) = doc.get_mut("motion").and_then(|m| m.as_table_like_mut()) {
                motion.remove("custom");
            }
        }
        if self.pin.is_empty() {
            doc.remove("pin");
        }
        if self.menu.command.is_empty() {
            if let Some(menu) = doc.get_mut("menu").and_then(|m| m.as_table_like_mut()) {
                menu.remove("command");
            }
        }
        merge(doc.as_table_mut(), new.as_table());
        let out = doc.to_string();
        Self::parse(&out)?;
        Ok(out)
    }

    /// A file with mistakes is kept next to the new one, as `config.broken.toml`.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = fs::read_to_string(path).unwrap_or_default();
        let out = match self.write_into(&text) {
            Ok(out) => out,
            Err(_) => {
                fs::copy(path, path.with_extension("broken.toml")).map_err(|e| e.to_string())?;
                self.write_into("")?
            }
        };
        write_atomic(path, &out).map_err(|e| e.to_string())
    }

    pub fn rule(&self, device_path: &str, primary: bool) -> &BarRule {
        let path = device_path.to_lowercase();
        self.monitor
            .iter()
            .find(|m| !m.id.is_empty() && path.contains(&m.id.to_lowercase()))
            .map(|m| &m.bar)
            .unwrap_or(if primary { &self.primary } else { &self.secondary })
    }

    /// Changes one display only, adding a `[[monitor]]` rule if it needs one.
    pub fn set_rule(&mut self, device_path: &str, primary: bool, id: &str, rule: BarRule) {
        if *self.rule(device_path, primary) == rule {
            return;
        }
        let path = device_path.to_lowercase();
        match self.monitor.iter_mut().find(|m| !m.id.is_empty() && path.contains(&m.id.to_lowercase())) {
            Some(m) => m.bar = rule,
            None => self.monitor.push(MonitorRule { id: id.into(), bar: rule }),
        }
    }

    fn clamp(&mut self) {
        let rules = self.monitor.iter_mut().map(|m| &mut m.bar);
        for r in rules.chain([&mut self.primary, &mut self.secondary]) {
            r.height = r.height.clamp(28.0, 120.0);
            r.icon_size = r.icon_size.clamp(14.0, r.height - 10.0);
            r.spacing = r.spacing.clamp(2.0, 60.0);
            r.hide_delay_ms = r.hide_delay_ms.clamp(50, 10_000);
            r.reveal_delay_ms = r.reveal_delay_ms.min(5_000);
        }
        self.theme.tint = self.theme.tint.clamp(0.0, 1.0);
        self.theme.radius = self.theme.radius.clamp(0.0, 60.0);
        self.theme.border = self.theme.border.clamp(0.0, 1.0);
        self.launcher.size = self.launcher.size.map(|s| s.clamp(0.5, 1.4));
        for kind in std::mem::take(&mut self.launcher.widgets) {
            if !self.launcher.cards.iter().any(|c| c.kind == kind) {
                board::add(&mut self.launcher.cards, kind);
            }
        }
        board::settle(&mut self.launcher.cards, None);
        self.motion.custom = self.motion.custom.map(|t| t.clamp(0.25, 10.0));
        self.player.width = self.player.width.clamp(160.0, 420.0);
        self.clock.size = self.clock.size.clamp(9.0, 26.0);
    }
}

fn merge(old: &mut toml_edit::Table, new: &toml_edit::Table) {
    use toml_edit::Item;
    for (key, item) in new.iter() {
        match (old.get_mut(key), item) {
            (Some(Item::Table(o)), Item::Table(n)) => merge(o, n),
            (Some(Item::Value(o)), Item::Value(n)) => {
                if !same(o, n) {
                    let decor = o.decor().clone();
                    *o = tidy(n);
                    *o.decor_mut() = decor;
                }
            }
            (Some(o), n) if o.to_string().trim() == n.to_string().trim() => {}
            (_, Item::Value(n)) => {
                old.insert(key, Item::Value(tidy(n)));
            }
            (_, n) => {
                let mut n = n.clone();
                if let Item::Table(t) = &mut n {
                    tidy_table(t);
                } else if let Item::ArrayOfTables(list) = &mut n {
                    list.iter_mut().for_each(tidy_table);
                }
                // Removing first drops the old position in the file.
                old.remove(key);
                old.insert(key, n);
            }
        }
    }
}

fn same(a: &toml_edit::Value, b: &toml_edit::Value) -> bool {
    match (a.as_float(), b.as_float()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-4,
        _ => a.to_string().trim() == b.to_string().trim(),
    }
}

/// 0.62, not 0.6200000047683716.
fn tidy(v: &toml_edit::Value) -> toml_edit::Value {
    match v.as_float() {
        Some(f) => ((f * 1000.0).round() / 1000.0).into(),
        None => v.clone(),
    }
}

fn tidy_table(t: &mut toml_edit::Table) {
    // After every table that is already in the file.
    t.set_position(10_000);
    for (_, item) in t.iter_mut() {
        if let toml_edit::Item::Value(v) = item {
            let decor = v.decor().clone();
            *v = tidy(v);
            *v.decor_mut() = decor;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_round_trip() {
        let c = Config::default();
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()).unwrap(), c);
    }

    #[test]
    fn partial_file_and_monitor_override() {
        let c = Config::parse(
            "[theme]\nglass = false\n[[monitor]]\nid = \"gsm5bb4\"\nstyle = \"dock\"\nheight = 500.0\n",
        )
        .unwrap();
        assert!(!c.theme.glass);
        assert_eq!(c.rule(r"\\?\DISPLAY#GSM5BB4#5", false).height, 120.0);
        assert_eq!(c.rule(r"\\?\DISPLAY#MSI3CE6#5", true), &c.primary);
        assert_eq!(c.rule("other", false).style, Style::Edge);
    }

    #[test]
    fn saving_keeps_comments_and_changes_only_what_differs() {
        let text = "# mine\n[theme]\nglass = false # oled\ntint = 0.62\n";
        let mut c = Config::parse(text).unwrap();
        c.theme.tint = 0.4;
        c.motion.speed = Speed::Fast;
        let out = c.write_into(text).unwrap();
        for part in ["# mine", "glass = false # oled", "tint = 0.4\n", "[motion]\nspeed = \"fast\""] {
            assert!(out.contains(part), "{part} missing in:\n{out}");
        }
        assert_eq!(Config::parse(&out).unwrap(), c);
        assert_eq!(c.write_into(&out).unwrap(), out);
        assert!(c.write_into("nope [").is_err());
    }

    #[test]
    fn saving_monitor_rules() {
        let mut c = Config::default();
        let first = c.write_into("").unwrap();
        assert!(first.contains("tint = 0.62\n"), "{first}");
        for id in ["A", "B"] {
            c.monitor.push(MonitorRule { id: id.into(), bar: BarRule { height: 40.5, icon_size: 20.0, ..BarRule::default() } });
            let out = c.write_into(&first).unwrap();
            assert_eq!(Config::parse(&out).unwrap(), c, "{out}");
        }
        let two = c.write_into(&first).unwrap();
        c.monitor.clear();
        assert_eq!(Config::parse(&c.write_into(&two).unwrap()).unwrap(), c);
    }

    #[test]
    fn blocks_can_be_added_by_hand_to_a_saved_file() {
        let old = "monitor = []\n[menu]\nenabled = true\ncommand = []\n";
        for text in ["", old] {
            let saved = Config::default().write_into(text).unwrap();
            let edited = saved + "\n[[menu.command]]\nname = \"a\"\nrun = \"b\"\n[[monitor]]\nid = \"X\"\n";
            let c = Config::parse(&edited).unwrap();
            assert_eq!((c.menu.command.len(), c.monitor.len()), (1, 1));
        }
    }

    #[test]
    fn pins_and_language() {
        let mut c = Config::default();
        let pin = |k: &str| Pin { name: k.into(), key: format!(r"C:\{k}.exe"), target: format!(r"C:\{k}.exe") };
        c.pin = vec![pin("a"), pin("b")];
        c.language = Language::En;
        let text = c.write_into("[theme]\nglass = false # mine\n").unwrap();
        assert!(text.contains("# mine"));
        c.theme.glass = true;
        let text = c.write_into(&text).unwrap();
        assert_eq!(Config::parse(&text).unwrap(), c);
        c.pin.remove(0);
        let text = c.write_into(&text).unwrap();
        assert_eq!(Config::parse(&text).unwrap().pin, [pin("b")]);
        c.pin.clear();
        assert_eq!(Config::parse(&c.write_into(&text).unwrap()).unwrap(), c);
    }

    #[test]
    fn settings_of_version_0_4_0_are_read() {
        let old = "[games]\npause = true\nlist = [\"a.exe\"]\n";
        let c = Config::parse(old).unwrap();
        assert_eq!((c.games.mode, c.games.list.len()), (GameMode::Quiet, 1));
        assert!(!c.write_into(old).unwrap().contains("pause"));
    }

    #[test]
    fn background_icons() {
        let mut c = Config::default();
        assert!(c.tray.on_bar("a.exe", true) && !c.tray.on_bar("a.exe", false));
        c.tray.set("a.exe", true);
        assert!(c.tray.on_bar("A.exe", false));
        c.tray.set("a.exe", false);
        assert!(!c.tray.on_bar("a.exe", true) && c.tray.show.is_empty());
        let text = c.write_into("").unwrap();
        assert_eq!(Config::parse(&text).unwrap(), c);
        c.tray = Tray::default();
        assert_eq!(Config::parse(&c.write_into(&text).unwrap()).unwrap(), c);
    }

    #[test]
    fn looks_are_optional_and_survive_saving() {
        // A file from before these settings existed.
        let mut c = Config::parse("[theme]\ntint = 0.4\n[launcher]\nwin_key = false\n").unwrap();
        assert_eq!((c.clock.clone(), c.status.clone()), (Clock::default(), StatusArea::default()));
        assert_eq!((c.launcher.icon, c.primary.spacing), (StartIcon::Onyx, 16.0));
        assert_eq!((c.theme.background_rgb(), c.theme.text_rgb()), ((0.0, 0.0, 0.0), (1.0, 1.0, 1.0)));

        c.theme.background = "#f5f5f7".into();
        assert!(c.theme.text_rgb().0 < 0.2, "dark text over a light bar");
        c.theme.text = "#ff0000".into();
        assert_eq!(c.theme.text_rgb(), (1.0, 0.0, 0.0));
        c.launcher.icon = StartIcon::Image;
        c.launcher.image = r"C:\a\b.png".into();
        c.clock.date = "dd/MM/yyyy".into();
        c.status.extra = Extra::ALL.to_vec();
        c.primary.style = Style::Capsule;
        c.player.enabled = true;
        c.player.source = Source::Any;
        c.panel.themes.clear();
        let text = c.write_into("[launcher]\nwin_key = false # mine\n").unwrap();
        assert!(text.contains("# mine"));
        assert_eq!(Config::parse(&text).unwrap(), c);
        c.launcher.image.clear();
        c.status.extra.clear();
        assert_eq!(Config::parse(&c.write_into(&text).unwrap()).unwrap(), c);
    }

    #[test]
    fn the_start_button_has_its_own_size_until_the_user_chooses() {
        let mut c = Config::default();
        assert_eq!(c.launcher.button_size(), 0.88);
        c.launcher.icon = StartIcon::Dots;
        assert_eq!(c.launcher.button_size(), 1.0);
        c.launcher.size = Some(1.2);
        let text = c.write_into("").unwrap();
        assert_eq!(Config::parse(&text).unwrap(), c);
        c.launcher.size = None;
        assert_eq!(Config::parse(&c.write_into(&text).unwrap()).unwrap(), c);
        assert_eq!(Config::parse("[launcher]\nsize = 9.0\n").unwrap().launcher.button_size(), 1.4);
    }

    #[test]
    fn launcher_home_and_cards() {
        let mut c = Config::parse("[launcher]\nwin_key = true\n[clock]\nseconds = true\n").unwrap();
        assert_eq!((c.launcher.home, c.launcher.cards.len()), (Home::Used, 0));
        c.launcher.home = Home::List;
        c.launcher.place = Some(Place { name: "Madrid".into(), latitude: 40.417, longitude: -3.703 });
        Widget::ALL.into_iter().for_each(|k| board::add(&mut c.launcher.cards, k));
        board::settle(&mut c.launcher.cards, None);
        let text = c.write_into("[launcher]\nwin_key = true # mine\n[clock]\nseconds = true\n").unwrap();
        assert!(text.contains("# mine"));
        assert_eq!(Config::parse(&text).unwrap(), c, "{text}");
        assert_eq!(c.write_into(&text).unwrap(), text);
        c.launcher.cards.swap(0, 3);
        board::settle(&mut c.launcher.cards, Some(0));
        let text = c.write_into(&text).unwrap();
        assert_eq!(Config::parse(&text).unwrap(), c, "{text}");
        c.launcher.place = None;
        c.launcher.cards.clear();
        assert_eq!(Config::parse(&c.write_into(&text).unwrap()).unwrap(), c);
    }

    #[test]
    fn cards_of_version_0_6_3_are_kept() {
        let old = "[launcher]\nwidgets = [\"clock\", \"music\", \"clock\"]\n";
        let c = Config::parse(old).unwrap();
        let kinds: Vec<Widget> = c.launcher.cards.iter().map(|c| c.kind).collect();
        assert_eq!(kinds, [Widget::Clock, Widget::Music]);
        let text = c.write_into(old).unwrap();
        assert!(!text.contains("widgets"), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), c);
    }

    #[test]
    fn speed_of_the_animations() {
        let mut c = Config::parse("[motion]\nspeed = \"veryfast\"\n").unwrap();
        assert_eq!(c.motion.duration(), 0.25);
        c.motion.custom = Some(8.0);
        let text = c.write_into("[motion]\nspeed = \"fast\" # mine\n").unwrap();
        assert_eq!((Config::parse(&text).unwrap(), c.motion.duration()), (c.clone(), 0.125));
        c.motion.custom = None;
        assert_eq!(Config::parse(&c.write_into(&text).unwrap()).unwrap(), c);
        assert_eq!(Config::parse("[motion]\ncustom = 0.0\n").unwrap().motion.duration(), 4.0);
    }

    #[test]
    fn own_menu_commands() {
        let text = "[menu]\n[[menu.command]]\nname = \"Notas\"\nrun = 'C:\\notas.txt'\n";
        let mut c = Config::parse(text).unwrap();
        assert!(c.menu.enabled);
        assert_eq!((c.menu.command[0].run.as_str(), c.menu.command[0].args.as_str()), (r"C:\notas.txt", ""));
        c.menu.enabled = false;
        assert_eq!(Config::parse(&c.write_into(text).unwrap()).unwrap(), c);
    }

    #[test]
    fn editing_one_display_leaves_the_other_alone() {
        let (a, b) = (r"\\?\DISPLAY#AAA#1", r"\\?\DISPLAY#BBB#1");
        let mut c = Config::default();
        let before = c.rule(b, false).clone();
        c.set_rule(a, true, "AAA", BarRule::default());
        assert!(c.monitor.is_empty(), "nothing changed, no rule needed");
        for height in [40.0, 48.0] {
            c.set_rule(a, true, "AAA", BarRule { height, ..BarRule::default() });
        }
        assert_eq!((c.monitor.len(), c.rule(a, true).height), (1, 48.0));
        assert_eq!(*c.rule(b, false), before);
    }

    #[test]
    fn bad_file_is_reported() {
        assert!(Config::parse("primary = 3").is_err());
    }
}
