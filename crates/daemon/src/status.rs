//! The area next to the clock: other programs' icons, network and volume.

use shell_core::{
    board::Widget,
    config::{Config, Extra, Source, StatusArea, Tray},
};
use shell_ui::{Align, Bitmap, Canvas, Font, Gfx, Rect};
use std::collections::HashMap;
use win_hooks::{
    audio::{Audio, Volume},
    bluetooth, brightness, media,
    network::{self, Network},
    tray,
};
use windows::{
    core::Result,
    Win32::{
        Foundation::HWND,
        System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
    },
};

pub const CELL: f32 = 28.0;
const ICON: f32 = 16.0;
const GLYPH: (f32, f32, f32, f32) = (1.0, 1.0, 1.0, 0.92);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Zone {
    Tray(u64),
    /// Opens the card with the icons that do not fit on the bar.
    More,
    Network,
    Volume,
    Extra(Extra),
    Player(Part),
}

/// The song on the bar.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    /// Opens its card.
    Body,
    Button(media::Command),
}

#[derive(Clone, Copy, PartialEq)]
pub struct Battery {
    percent: u8,
    plugged: bool,
}

pub struct TrayView {
    pub id: u64,
    pub tip: String,
    /// On the bar instead of behind the arrow.
    pub promoted: bool,
    bitmap: Bitmap,
}

pub struct Status {
    pub audio: Option<Audio>,
    pub volume: Option<Volume>,
    pub network: Network,
    pub network_monitor: network::Monitor,
    /// Only while its icon is on the bar.
    pub bluetooth: Option<bluetooth::Monitor>,
    pub brightness: Option<brightness::Control>,
    pub media: Option<media::Monitor>,
    battery: Option<Battery>,
    pub tray: Vec<TrayView>,
    bitmaps: HashMap<u64, (u64, Bitmap)>,
}

impl Status {
    pub fn new(target: HWND, audio_message: u32, network_message: u32) -> Self {
        let audio = Audio::new(target, audio_message)
            .inspect_err(|e| crate::log::write(&format!("volume unavailable: {e}")))
            .ok();
        Self {
            volume: audio.as_ref().and_then(Audio::volume),
            audio,
            network: network::current(),
            network_monitor: network::Monitor::new(target, network_message),
            bluetooth: None,
            brightness: None,
            media: None,
            battery: None,
            tray: Vec::new(),
            bitmaps: HashMap::new(),
        }
    }

    /// Each of these returns true if the bar has to be repainted.
    pub fn update_volume(&mut self, device_changed: bool) -> bool {
        if let Some(a) = self.audio.as_mut().filter(|_| device_changed) {
            a.reopen();
        }
        let now = self.audio.as_ref().and_then(Audio::volume);
        std::mem::replace(&mut self.volume, now) != now || device_changed
    }

    pub fn update_network(&mut self) -> bool {
        let now = network::current();
        std::mem::replace(&mut self.network, now) != now
    }

    /// What has no event of its own; called every minute.
    pub fn poll(&mut self) {
        self.network_monitor.refresh();
        if let Some(b) = &self.bluetooth {
            b.refresh();
        }
        self.battery = battery();
    }

    /// Starts and stops what the chosen icons need. `messages` are the ones of
    /// Bluetooth, the music and the brightness.
    pub fn configure(&mut self, c: &Config, target: HWND, messages: [u32; 3]) {
        let has = |e| c.status.extra.contains(&e);
        let panel = has(Extra::Control);
        let wanted = has(Extra::Bluetooth) || (panel && c.panel.connections);
        if wanted != self.bluetooth.is_some() {
            self.bluetooth = wanted.then(|| bluetooth::Monitor::new(target, messages[0]));
        }
        let previews = c.previews.enabled && c.previews.music;
        let music = previews || c.player.enabled || (panel && c.panel.music) || c.launcher.cards.iter().any(|c| c.kind == Widget::Music);
        let spotify = c.player.source == Source::Spotify;
        if !music {
            self.media = None;
        } else if self.media.as_ref().is_none_or(|m| m.only_spotify != spotify) {
            self.media = Some(media::Monitor::new(target, messages[1], spotify));
        }
        let light = panel && c.panel.brightness;
        if light != self.brightness.is_some() {
            self.brightness = light.then(|| brightness::Control::new(target, messages[2]));
        }
        self.battery = battery();
    }

    /// Charge and whether it is plugged in.
    pub fn battery(&self) -> Option<(u8, bool)> {
        self.battery.map(|b| (b.percent, b.plugged))
    }

    pub fn battery_glyph(&self) -> char {
        self.extra_glyph(Extra::Battery)
    }

    /// What is playing, if the user wants to see it.
    pub fn song(&self) -> Option<media::State> {
        self.media.as_ref().map(|_| media::state()).filter(|s| !s.title.is_empty())
    }

    pub fn update_tray(&mut self, gfx: &Gfx, choice: &Tray) {
        let mut old = std::mem::take(&mut self.bitmaps);
        self.tray.clear();
        for icon in tray::icons() {
            let side = tray::ICON_PX as u32;
            let bitmap = match old.remove(&icon.id) {
                Some((revision, b)) if revision == icon.revision => b,
                _ => match gfx.bitmap(&icon.pixels, side, side) {
                    Ok(b) => b,
                    Err(_) => continue,
                },
            };
            self.bitmaps.insert(icon.id, (icon.revision, bitmap.clone()));
            let promoted = choice.on_bar(&icon.exe, icon.promoted);
            self.tray.push(TrayView { id: icon.id, tip: icon.tip, promoted, bitmap });
        }
    }

    /// What the bar shows, left to right.
    pub fn zones(&self, area: &StatusArea) -> Vec<Zone> {
        let mut z = Vec::new();
        if self.tray.iter().any(|t| !t.promoted) {
            z.push(Zone::More);
        }
        z.extend(self.tray.iter().filter(|t| t.promoted).map(|t| Zone::Tray(t.id)));
        let last = [Extra::Control, Extra::Desktop];
        let extra = Extra::ALL.into_iter().filter(|e| area.extra.contains(e) && !last.contains(e));
        // A desktop PC has no battery to show.
        z.extend(extra.filter(|e| *e != Extra::Battery || self.battery.is_some()).map(Zone::Extra));
        if area.network {
            z.push(Zone::Network);
        }
        if area.volume && self.volume.is_some() {
            z.push(Zone::Volume);
        }
        z
    }

    /// What goes after the clock.
    pub fn last_zones(area: &StatusArea) -> Vec<Zone> {
        [Extra::Control, Extra::Desktop].into_iter().filter(|e| area.extra.contains(e)).map(Zone::Extra).collect()
    }

    /// Icons that live in the card.
    pub fn overflow(&self) -> Vec<&TrayView> {
        self.tray.iter().filter(|t| !t.promoted).collect()
    }

    fn extra_glyph(&self, e: Extra) -> char {
        match e {
            Extra::Screenshot => '\u{F406}',
            Extra::Settings => '\u{E713}',
            Extra::Tasks => '\u{E9D9}',
            Extra::Power => '\u{E7E8}',
            Extra::Battery => battery_glyph(self.battery.unwrap_or(Battery { percent: 100, plugged: false })),
            Extra::Bluetooth => BLUETOOTH,
            // Drawn by hand.
            Extra::Control | Extra::Desktop => ' ',
        }
    }

    pub fn paint(&self, c: &Canvas, zone: Zone, r: Rect) -> Result<()> {
        match zone {
            Zone::Tray(id) => {
                if let Some(t) = self.tray.iter().find(|t| t.id == id) {
                    paint_icon(c, t, r);
                }
                Ok(())
            }
            Zone::More => glyph(c, '\u{E70E}', r, 11.0, GLYPH),
            Zone::Network => match self.network {
                Network::Wired => glyph(c, '\u{E839}', r, 15.0, GLYPH),
                Network::Offline => glyph(c, '\u{F384}', r, 15.0, (1.0, 1.0, 1.0, 0.5)),
                Network::Wifi(bars) => {
                    // The full symbol stays dimmed behind the current strength.
                    glyph(c, '\u{E701}', r, 15.0, (1.0, 1.0, 1.0, 0.28))?;
                    glyph(c, wifi_glyph(bars), r, 15.0, GLYPH)
                }
            },
            Zone::Volume => glyph(c, volume_glyph(self.volume), r, 15.0, GLYPH),
            Zone::Extra(Extra::Bluetooth) => {
                let on = bluetooth::state().on == Some(true);
                glyph(c, BLUETOOTH, r, 15.0, if on { GLYPH } else { (1.0, 1.0, 1.0, 0.4) })
            }
            Zone::Extra(Extra::Control) => switches(c, r, GLYPH),
            Zone::Extra(Extra::Desktop) => {
                let h = (r.h * 0.4).min(22.0);
                c.fill(Rect::new(r.x + (r.w - 4.0) / 2.0, r.y + (r.h - h) / 2.0, 4.0, h), 2.0, (1.0, 1.0, 1.0, 0.38))
            }
            // Has its own drawing.
            Zone::Player(_) => Ok(()),
            Zone::Extra(e) => glyph(c, self.extra_glyph(e), r, 15.0, GLYPH),
        }
    }
}

/// Two switches, one on each side.
fn switches(c: &Canvas, r: Rect, color: (f32, f32, f32, f32)) -> Result<()> {
    let (w, h) = (19.0, 8.0);
    let (x, mid) = (r.x + (r.w - w) / 2.0, r.y + r.h / 2.0);
    for (y, on) in [(mid - h - 1.25, false), (mid + 1.25, true)] {
        for inset in [0.0, 0.5] {
            c.stroke(Rect::new(x + inset, y + inset, w - inset * 2.0, h - inset * 2.0), h / 2.0 - inset, color)?;
        }
        let knob = Rect::new(if on { x + w - h } else { x }, y, h, h);
        c.fill(knob, h / 2.0, color)?;
    }
    Ok(())
}

pub const BLUETOOTH: char = '\u{E702}';

fn battery() -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    // 128 means that there is none, 255 that it is not known.
    (s.BatteryFlag & 128 == 0 && s.BatteryLifePercent <= 100)
        .then_some(Battery { percent: s.BatteryLifePercent, plugged: s.ACLineStatus == 1 })
}

/// Eleven levels, from empty to full.
fn battery_glyph(b: Battery) -> char {
    let level = (b.percent as u32 + 5) / 10;
    let code = match (b.plugged, level) {
        (false, 10..) => 0xE83F,
        (false, n) => 0xE850 + n,
        (true, 10..) => 0xEA93,
        (true, 9) => 0xE83E,
        (true, n) => 0xE85A + n,
    };
    char::from_u32(code).unwrap_or('\u{E83F}')
}

pub fn paint_icon(c: &Canvas, t: &TrayView, r: Rect) {
    c.image(&t.bitmap, Rect::new(r.x + (r.w - ICON) / 2.0, r.y + (r.h - ICON) / 2.0, ICON, ICON));
}

pub fn wifi_glyph(bars: u8) -> char {
    match bars {
        0 | 1 => '\u{E872}',
        2 => '\u{E873}',
        3 => '\u{E874}',
        _ => '\u{E701}',
    }
}

pub fn volume_glyph(v: Option<Volume>) -> char {
    match v {
        Some(v) if !v.muted => match (v.level * 100.0).round() as u32 {
            0 => '\u{E992}',
            1..=33 => '\u{E993}',
            34..=66 => '\u{E994}',
            _ => '\u{E995}',
        },
        _ => '\u{E74F}',
    }
}

pub fn glyph(c: &Canvas, g: char, r: Rect, size: f32, color: (f32, f32, f32, f32)) -> Result<()> {
    c.symbol(g, r, Font { size, semibold: false, align: Align::Center }, color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_levels() {
        let g = |percent, plugged| battery_glyph(Battery { percent, plugged }) as u32;
        assert_eq!([0, 4, 50, 94, 95, 100].map(|p| g(p, false)), [0xE850, 0xE850, 0xE855, 0xE859, 0xE83F, 0xE83F]);
        assert_eq!([0, 84, 90, 100].map(|p| g(p, true)), [0xE85A, 0xE862, 0xE83E, 0xEA93]);
    }
}
