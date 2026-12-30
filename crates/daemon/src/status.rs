//! The area next to the clock: other programs' icons, network and volume.

use shell_core::config::Tray;
use shell_ui::{Align, Bitmap, Canvas, Font, Gfx, Rect};
use std::collections::HashMap;
use win_hooks::{
    audio::{Audio, Volume},
    network::{self, Network},
    tray,
};
use windows::{core::Result, Win32::Foundation::HWND};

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
}

pub struct TrayView {
    pub id: u64,
    pub tip: String,
    pub exe: String,
    /// On the bar instead of behind the arrow.
    pub promoted: bool,
    bitmap: Bitmap,
}

pub struct Status {
    pub audio: Option<Audio>,
    pub volume: Option<Volume>,
    pub network: Network,
    pub network_monitor: network::Monitor,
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

    pub fn poll_network(&self) {
        self.network_monitor.refresh();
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
            self.tray.push(TrayView { id: icon.id, tip: icon.tip, exe: icon.exe, promoted, bitmap });
        }
    }

    /// What the bar shows, left to right.
    pub fn zones(&self) -> Vec<Zone> {
        let mut z = Vec::new();
        if self.tray.iter().any(|t| !t.promoted) {
            z.push(Zone::More);
        }
        z.extend(self.tray.iter().filter(|t| t.promoted).map(|t| Zone::Tray(t.id)));
        z.push(Zone::Network);
        if self.volume.is_some() {
            z.push(Zone::Volume);
        }
        z
    }

    /// Icons that live in the card.
    pub fn overflow(&self) -> Vec<&TrayView> {
        self.tray.iter().filter(|t| !t.promoted).collect()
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
        }
    }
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
