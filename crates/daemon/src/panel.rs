//! The control panel: connections, sound, brightness, music and looks in one
//! card. Each part can be left out.

use super::*;
use shell_core::{
    config::Panel,
    presets::{self, Preset},
};

pub const WIDTH: f32 = 340.0;
pub const RADIUS: f32 = 24.0;
const EDGE: f32 = 12.0;
const GAP: f32 = 8.0;
const TILE_H: f32 = 56.0;
const TRACK_X: f32 = 52.0;
const TRACK_W: f32 = 214.0;
const TRACK_H: f32 = 24.0;
const SUN: Rgba = (0.965, 0.72, 0.29, 1.0);
const LIGHT: Rgba = (0.99, 0.99, 0.99, 1.0);

/// Where each part goes; `None` the ones that are not there.
#[derive(Default)]
pub(super) struct Plan {
    network: Option<Rect>,
    bluetooth: Option<Rect>,
    /// Around the sliders.
    sliders: Option<Rect>,
    volume: Option<Rect>,
    output: Option<Rect>,
    light: Option<Rect>,
    song: Option<Rect>,
    looks: Option<Rect>,
    chips: Vec<(&'static Preset, Rect)>,
    studio: Rect,
    pub h: f32,
}

/// Round dot at the start of a tile.
fn circle(tile: Rect) -> Rect {
    Rect::new(tile.x + 9.0, tile.y + (tile.h - 38.0) / 2.0, 38.0, 38.0)
}

fn rgba(hex: &str) -> Rgba {
    let (r, g, b) = shell_core::config::rgb(hex).unwrap_or((0.5, 0.5, 0.5));
    (r, g, b, 1.0)
}

impl Flyout {
    pub(super) fn plan(&self, s: &Shared) -> Plan {
        let what = &s.config.panel;
        let whole = WIDTH - EDGE * 2.0;
        let mut p = Plan::default();
        let mut y = EDGE;
        if what.connections {
            if self.bluetooth.on.is_some() {
                let w = (whole - GAP) / 2.0;
                p.network = Some(Rect::new(EDGE, y, w, TILE_H));
                p.bluetooth = Some(Rect::new(EDGE + w + GAP, y, w, TILE_H));
            } else {
                p.network = Some(Rect::new(EDGE, y, whole, TILE_H));
            }
            y += TILE_H + GAP;
        }
        let top = y;
        if what.volume && s.status.volume.is_some() {
            p.volume = Some(Rect::new(TRACK_X, y + 12.0, TRACK_W, TRACK_H));
            p.output = Some(Rect::new(EDGE + 6.0, y + 42.0, whole - 12.0, 30.0));
            y += 76.0;
        }
        if self.light.is_some() && what.brightness {
            let above = if p.volume.is_some() { 4.0 } else { 12.0 };
            p.light = Some(Rect::new(TRACK_X, y + above, TRACK_W, TRACK_H));
            y += above + TRACK_H + 12.0;
        }
        if y > top {
            p.sliders = Some(Rect::new(EDGE, top, whole, y - top));
            y += GAP;
        }
        if what.music && s.status.song().is_some() {
            p.song = Some(Rect::new(EDGE, y, whole, 66.0));
            y += 66.0 + GAP;
        }
        let mut x = EDGE + 10.0;
        for preset in what.themes.iter().filter_map(|n| presets::named(n)).take(Panel::THEMES) {
            let w = (s.gfx.text_width(preset.name, font(12.5, Align::Left)) + 40.0).ceil();
            // Long names share what is left instead of going over the edge.
            let w = w.min(WIDTH - EDGE - 10.0 - x);
            if w > 50.0 {
                p.chips.push((preset, Rect::new(x, y + 42.0, w, 32.0)));
                x += w + 7.0;
            }
        }
        let h = if p.chips.is_empty() { 42.0 } else { 86.0 };
        p.looks = Some(Rect::new(EDGE, y, whole, h));
        p.studio = Rect::new(WIDTH - EDGE - 126.0, y + 6.0, 120.0, 30.0);
        p.h = y + h + EDGE;
        p
    }

    fn sheet(&self, c: &Canvas, r: Rect) -> Result<()> {
        c.fill(r, 15.0, (1.0, 1.0, 1.0, 0.065))?;
        c.stroke(r, 15.0, (1.0, 1.0, 1.0, 0.10))
    }

    pub(super) fn paint_panel(&self, s: &Shared, c: &Canvas) -> Result<()> {
        let p = self.plan(s);
        if let Some(r) = p.network {
            let n = &self.network;
            let (icon, title) = match n.now {
                Network::Wired => ('\u{E839}', tr("Red", "Network")),
                Network::Wifi(b) => (wifi_glyph(b), "Wi-Fi"),
                Network::Offline => ('\u{F384}', tr("Red", "Network")),
            };
            let on = n.now != Network::Offline;
            let line = match n.now {
                Network::Offline => tr("Sin conexión", "Offline"),
                Network::Wired => tr("Por cable", "Wired"),
                Network::Wifi(_) if n.details.name.is_empty() => tr("Conectada", "Connected"),
                Network::Wifi(_) => n.details.name.as_str(),
            };
            self.tile(s, c, r, icon, title, line, on)?;
        }
        if let Some(r) = p.bluetooth {
            let on = self.bluetooth.on == Some(true);
            let device = self.bluetooth.devices.iter().find(|d| d.connected).filter(|_| on);
            let line = match device {
                Some(d) => d.name.as_str(),
                None if on => tr("Activado", "On"),
                None => tr("Desactivado", "Off"),
            };
            self.tile(s, c, r, BLUETOOTH, "Bluetooth", line, on)?;
        }
        if let Some(r) = p.sliders {
            self.sheet(c, r)?;
        }
        if let Some(r) = p.volume {
            let v = s.status.volume.unwrap_or_default();
            if self.hovered(before(r)) {
                c.fill(before(r), 10.0, HOVER)?;
            }
            glyph(c, volume_glyph(s.status.volume), before(r), 17.0, TEXT)?;
            let color = if v.muted { (1.0, 1.0, 1.0, 0.3) } else { s.accent() };
            fat_slider(c, r, v.level, color)?;
        }
        if let Some(r) = p.output {
            if self.hovered(r) {
                c.fill(r, 9.0, HOVER)?;
            }
            glyph(c, '\u{E7F5}', Rect::new(r.x, r.y, 32.0, r.h), 15.0, TEXT)?;
            let name = s.status.audio.as_ref().map(|a| a.device.as_str()).unwrap_or_default();
            c.text(name, Rect::new(r.x + 34.0, r.y, r.w - 70.0, r.h), font(13.0, Align::Left), TEXT)?;
            glyph(c, '\u{E76C}', Rect::new(r.x + r.w - 28.0, r.y, 20.0, r.h), 11.0, DIM)?;
        }
        if let (Some(r), Some(level)) = (p.light, self.light) {
            glyph(c, '\u{E706}', before(r), 18.0, SUN)?;
            fat_slider(c, r, level, SUN)?;
        }
        if let (Some(r), Some(song)) = (p.song, s.status.song()) {
            self.sheet(c, r)?;
            if self.hovered(r) && self.song_part(r).is_none() {
                c.fill(r, 15.0, (1.0, 1.0, 1.0, 0.05))?;
            }
            let cover = Rect::new(r.x + 9.0, r.y + 9.0, 48.0, 48.0);
            match &s.cover {
                Some(bmp) => c.picture(bmp, cover, 9.0, 1.0)?,
                None => {
                    c.fill(cover, 9.0, HOVER)?;
                    glyph(c, '\u{E8D6}', cover, 20.0, DIM)?;
                }
            }
            let w = r.w - 66.0 - 122.0;
            let big = Font { size: 13.5, semibold: true, align: Align::Left };
            // Podcasts and videos may have no artist.
            let top = if song.artist.is_empty() { 23.0 } else { 14.0 };
            c.text(&song.title, Rect::new(r.x + 67.0, r.y + top, w, 20.0), big, TEXT)?;
            c.text(&song.artist, Rect::new(r.x + 67.0, r.y + 33.0, w, 18.0), font(12.0, Align::Left), DIM)?;
            for (b, x, y) in song_spots(r) {
                // On light panels a white symbol would not be seen.
                let ink = if b == media::Command::Toggle { LIGHT } else { TEXT };
                song_button(c, b, (x, y), 1.12, song.playing, s.accent(), ink, self.song_part(r) == Some(b))?;
            }
        }
        if let Some(r) = p.looks {
            self.sheet(c, r)?;
            let title = Font { size: 13.0, semibold: true, align: Align::Left };
            c.text(tr("Temas", "Themes"), Rect::new(r.x + 12.0, r.y + 6.0, 100.0, 30.0), title, TEXT)?;
            if self.hovered(p.studio) {
                c.fill(p.studio, 9.0, HOVER)?;
            }
            let at = p.studio;
            c.text("Onyx Studio", Rect::new(at.x, at.y, at.w - 26.0, at.h), font(13.0, Align::Right), TEXT)?;
            glyph(c, '\u{E76C}', Rect::new(at.x + at.w - 23.0, at.y, 18.0, at.h), 10.0, DIM)?;
        }
        for (preset, r) in &p.chips {
            let (color, on) = (rgba(preset.accent), preset.is_on(&s.config.theme));
            if on {
                c.fill(*r, r.h / 2.0, (color.0, color.1, color.2, 0.24))?;
                c.stroke(*r, r.h / 2.0, color)?;
            } else {
                c.fill(*r, r.h / 2.0, (1.0, 1.0, 1.0, if self.hovered(*r) { 0.13 } else { 0.07 }))?;
                c.stroke(*r, r.h / 2.0, (1.0, 1.0, 1.0, 0.12))?;
            }
            c.fill(Rect::new(r.x + 12.0, r.y + r.h / 2.0 - 5.0, 10.0, 10.0), 5.0, color)?;
            let text = Font { size: 12.5, semibold: on, align: Align::Left };
            c.text(preset.name, Rect::new(r.x + 28.0, r.y, r.w - 34.0, r.h), text, TEXT)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn tile(&self, s: &Shared, c: &Canvas, r: Rect, icon: char, title: &str, line: &str, on: bool) -> Result<()> {
        self.sheet(c, r)?;
        if self.hovered(r) {
            c.fill(r, 15.0, (1.0, 1.0, 1.0, 0.05))?;
        }
        let dot = circle(r);
        c.fill(dot, dot.w / 2.0, if on { s.accent() } else { (1.0, 1.0, 1.0, 0.16) })?;
        let ink = if !on {
            TEXT
        } else if shell_ui::is_bright(s.accent()) {
            (0.05, 0.05, 0.06, 1.0)
        } else {
            LIGHT
        };
        glyph(c, icon, dot, 18.0, ink)?;
        let x = dot.x + dot.w + 9.0;
        let w = r.x + r.w - x - 22.0;
        let big = Font { size: 13.0, semibold: true, align: Align::Left };
        c.text(title, Rect::new(x, r.y + 10.0, w, 18.0), big, TEXT)?;
        c.text(line, Rect::new(x, r.y + 28.0, w, 17.0), font(11.5, Align::Left), DIM)?;
        glyph(c, '\u{E76C}', Rect::new(r.x + r.w - 24.0, r.y, 16.0, r.h), 10.0, DIM)
    }

    fn song_part(&self, r: Rect) -> Option<media::Command> {
        let (x, y) = self.hover?;
        song_part_at(r, x, y)
    }

    pub(super) fn panel_grab(&self, s: &Shared, x: f32, y: f32) -> Option<Grab> {
        let p = self.plan(s);
        let on = |r: Option<Rect>| r.is_some_and(|r| Rect::new(r.x - 4.0, r.y, r.w + 8.0, r.h).contains(x, y));
        if on(p.volume) {
            Some(Grab::Master)
        } else {
            on(p.light).then_some(Grab::Light)
        }
    }

    /// Where the held slider has to go.
    pub(super) fn panel_level(x: f32) -> f32 {
        ((x - TRACK_X - TRACK_H / 2.0) / (TRACK_W - TRACK_H)).clamp(0.0, 1.0)
    }

    pub(super) fn panel_click(&self, s: &Shared, x: f32, y: f32) -> Option<Hit> {
        let p = self.plan(s);
        let on = |r: Option<Rect>| r.is_some_and(|r| r.contains(x, y));
        if on(p.network) {
            return Some(Hit::Open(Card::Network));
        }
        if on(p.bluetooth) {
            // The round button turns it on or off; the rest shows the devices.
            let switch = on(p.bluetooth.map(circle));
            return self.bluetooth.on.filter(|_| switch).map(|on| Hit::Bluetooth(!on)).or(Some(Hit::Open(Card::Bluetooth)));
        }
        if on(p.volume.map(before)) {
            if let (Some(a), Some(v)) = (&s.status.audio, s.status.volume) {
                a.set_muted(!v.muted);
            }
            return None;
        }
        if on(p.output) {
            return Some(Hit::Open(Card::Volume));
        }
        if let Some(r) = p.song.filter(|r| r.contains(x, y)) {
            return Some(song_part_at(r, x, y).map_or(Hit::Player, Hit::Song));
        }
        if p.studio.contains(x, y) {
            return Some(Hit::Studio);
        }
        p.chips.iter().find(|(_, r)| r.contains(x, y)).map(|(preset, _)| Hit::Theme(preset))
    }

    pub(super) fn panel_wheel(&mut self, s: &Shared, down: bool) -> Wheel {
        let p = self.plan(s);
        let Some((x, y)) = self.hover.filter(|(x, y)| p.sliders.is_some_and(|r| r.contains(*x, *y))) else {
            return Wheel::Nothing;
        };
        let row = |r: Rect| Rect::new(0.0, r.y - 4.0, WIDTH, r.h + 8.0);
        if p.light.is_some_and(|r| row(r).contains(x, y)) {
            let level = (self.light.unwrap_or(1.0) + if down { -0.05 } else { 0.05 }).clamp(0.0, 1.0);
            self.set_light(s, level);
            let _ = self.paint(s);
            return Wheel::Nothing;
        }
        Wheel::Volume
    }

    pub(super) fn set_light(&mut self, s: &Shared, level: f32) {
        self.light = Some(level);
        if let Some(b) = &s.status.brightness {
            b.set(self.screen, level);
        }
    }

    /// The display answered, or the card is about to open on it.
    pub fn read_light(&mut self) {
        if self.grab.is_none() {
            self.light = brightness::level(self.screen);
        }
    }
}

/// Symbol at the left of a slider.
fn before(r: Rect) -> Rect {
    Rect::new(EDGE + 5.0, r.y + r.h / 2.0 - 16.0, 32.0, 32.0)
}

fn fat_slider(c: &Canvas, r: Rect, level: f32, color: Rgba) -> Result<()> {
    let level = level.clamp(0.0, 1.0);
    let filled = r.h + (r.w - r.h) * level;
    c.fill(r, r.h / 2.0, (1.0, 1.0, 1.0, 0.13))?;
    c.fill(Rect::new(r.x, r.y, filled, r.h), r.h / 2.0, color)?;
    let knob = Rect::new(r.x + filled - r.h, r.y, r.h, r.h);
    c.fill(knob, r.h / 2.0, LIGHT)?;
    let number = format!("{}%", (level * 100.0).round() as u32);
    c.text(&number, Rect::new(r.x + r.w + 4.0, r.y, WIDTH - EDGE - 10.0 - r.x - r.w - 4.0, r.h), font(12.5, Align::Right), TEXT)
}

fn song_spots(r: Rect) -> [(media::Command, f32, f32); 3] {
    let (x, y) = (r.x + r.w, r.y + r.h / 2.0);
    [(media::Command::Previous, x - 101.0, y), (media::Command::Toggle, x - 63.0, y), (media::Command::Next, x - 25.0, y)]
}

fn song_part_at(r: Rect, x: f32, y: f32) -> Option<media::Command> {
    let near = |(_, bx, by): &(media::Command, f32, f32)| (x - bx).abs() <= 18.0 && (y - by).abs() <= 18.0;
    song_spots(r).into_iter().find(near).map(|b| b.0)
}
