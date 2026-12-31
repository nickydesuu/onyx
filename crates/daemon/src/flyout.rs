//! Card that opens above the bar: volume with its mixer, network, Bluetooth, the
//! extra tray icons, the song, or the control panel with a bit of everything.

#[path = "panel.rs"]
mod panel;
#[path = "song.rs"]
mod song;

use crate::{
    app::Shared,
    bar::song_button,
    status::{glyph, paint_icon, volume_glyph, wifi_glyph, BLUETOOTH},
    win,
    win::tr,
};
use shell_ui::{place, push, shape::Shape, Align, Canvas, ContainerVisual, Font, Layer, Rect, Rgba, Scene};
use win_hooks::{
    apps,
    audio::{AppVolume, Output, Volume},
    bluetooth::State as BluetoothState,
    brightness, media,
    network::{Network, State as NetworkState},
};
use windows::{
    core::{w, Result},
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::HMONITOR,
        UI::WindowsAndMessaging::{SetTimer, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST},
    },
};

pub const TIMER_CLOSED: usize = 1;
/// Reads the mixer or the networks again while they are on screen.
pub const TIMER_REFRESH: usize = 2;
/// Checks whether the menu that a program opened for its icon is still there.
pub const TIMER_APP_MENU: usize = 3;

const WIDTH: f32 = 300.0;
const PAD: f32 = 10.0;
const RADIUS: f32 = 16.0;
const LINK_H: f32 = 28.0;

/// Name of the output; opens the list to choose another one.
const DEVICE: Rect = Rect::new(12.0, 8.0, WIDTH - 24.0, LINK_H);
const OUTS_TOP: f32 = 42.0;
const OUT_H: f32 = 36.0;
const OUTS_SHOWN: usize = 6;

const MASTER: Rect = Rect::new(56.0, 44.0, 184.0, 28.0);
const MUTE: Rect = Rect::new(14.0, 40.0, 36.0, 36.0);
const MIXER_LINK: Rect = Rect::new(12.0, 82.0, WIDTH - 24.0, LINK_H);
const APPS_TOP: f32 = 116.0;
const APP_H: f32 = 46.0;
const APPS_SHOWN: usize = 5;

const NETS_TOP: f32 = 74.0;
const NET_H: f32 = 36.0;
const NETS_SHOWN: usize = 6;
/// Switch of the Bluetooth card.
const SWITCH: Rect = Rect::new(WIDTH - 60.0, 21.0, 42.0, 24.0);

const CELL: f32 = 40.0;
const CAPTION: f32 = 24.0;

const TEXT: Rgba = (1.0, 1.0, 1.0, 0.93);
const DIM: Rgba = (1.0, 1.0, 1.0, 0.58);
const HOVER: Rgba = (1.0, 1.0, 1.0, 0.10);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Card {
    Volume,
    Network,
    Bluetooth,
    Tray,
    Control,
    Song,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Hit {
    Icon(u64),
    SoundSettings,
    NetworkSettings,
    /// Joins a network Windows already knows.
    Connect(String),
    /// A new network: Windows asks for its password.
    WindowsNetworks,
    Bluetooth(bool),
    BluetoothSettings,
    /// Opens or closes the mixer.
    Mixer,
    /// From the control panel to one of the others.
    Open(Card),
    Song(media::Command),
    /// The program that is playing.
    Player,
    Theme(&'static shell_core::presets::Preset),
    Studio,
}

/// What the wheel did over the card.
#[derive(PartialEq, Debug)]
pub enum Wheel {
    Volume,
    Mixer,
    Nothing,
}

pub struct MixerRow {
    pub name: String,
    pub sound: AppVolume,
}

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    Master,
    App(usize),
    Light,
    /// Volume of the player.
    Song,
}

pub struct Flyout {
    pub hwnd: HWND,
    _scene: Scene,
    panel: ContainerVisual,
    background: ContainerVisual,
    shape: Option<Shape>,
    content: Option<Layer>,
    pub open: Option<Card>,
    /// Apps with sound; `None` while the mixer is folded.
    mixer: Option<Vec<MixerRow>>,
    /// Outputs to choose from; `None` while that list is closed.
    outputs: Option<Vec<Output>>,
    network: NetworkState,
    bluetooth: BluetoothState,
    /// Display that the card is on, and its brightness if it can be changed.
    pub screen: HMONITOR,
    light: Option<f32>,
    /// What the player sounds like, on its card.
    sound: Option<AppVolume>,
    /// First app, output or network on screen.
    scroll: usize,
    scale: f32,
    size: (f32, f32),
    /// Anchor in screen pixels, to grow or shrink in place.
    anchor: (i32, i32, RECT),
    hover: Option<(f32, f32)>,
    grab: Option<Grab>,
}

impl Flyout {
    pub fn new(s: &Shared) -> Result<Self> {
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let hwnd = win::create(w!("Onyx card"), ex, RECT { left: 0, top: 0, right: 1, bottom: 1 })?;
        let scene = s.gfx.scene(hwnd)?;
        let (panel, background) = (s.gfx.container()?, s.gfx.container()?);
        push(&scene.root, &panel)?;
        push(&panel, &background)?;
        panel.SetOpacity(0.0)?;
        Ok(Self {
            hwnd,
            _scene: scene,
            panel,
            background,
            shape: None,
            content: None,
            open: None,
            mixer: None,
            outputs: None,
            network: NetworkState::default(),
            bluetooth: BluetoothState::default(),
            screen: HMONITOR::default(),
            light: None,
            sound: None,
            scroll: 0,
            scale: 1.0,
            size: (0.0, 0.0),
            anchor: (0, 0, RECT::default()),
            hover: None,
            grab: None,
        })
    }

    /// `x` is the centre of the button and `bottom` the top of the bar.
    pub fn show(&mut self, s: &Shared, card: Card, x: i32, bottom: i32, monitor: RECT, scale: f32) -> Result<()> {
        self.open = Some(card);
        self.scale = scale;
        self.anchor = (x, bottom, monitor);
        self.hover = None;
        self.grab = None;
        self.mixer = None;
        self.outputs = None;
        self.scroll = 0;
        self.size = (0.0, 0.0);
        self.paint(s)?;
        place(&self.panel, 0.0, 14.0 * scale)?;
        win::show(self.hwnd, true);
        win::set_topmost(self.hwnd, true);
        apps::activate(self.hwnd);
        s.gfx.fade(&self.panel, 1.0, 90)?;
        s.gfx.spring_offset(&self.panel, 0.0, 0.0)
    }

    /// For tests: the card of the song without any window.
    #[cfg(test)]
    pub fn song_picture(&mut self, s: &Shared, c: &Canvas) -> Result<()> {
        self.open = Some(Card::Song);
        self.read_sound(s);
        let r = Rect::new(0.0, 0.0, WIDTH, song::HEIGHT);
        c.fill(r, RADIUS, (0.0, 0.0, 0.0, s.config.theme.tint.max(0.5)))?;
        c.stroke(r, RADIUS, (1.0, 1.0, 1.0, 0.14))?;
        self.paint_song(s, c)
    }

    /// For tests: the control panel without any window.
    #[cfg(test)]
    pub fn picture(&mut self, s: &Shared, c: &Canvas) -> Result<()> {
        (self.open, self.light) = (Some(Card::Control), Some(0.81));
        let h = self.plan(s).h;
        let theme = &s.config.theme;
        let r = Rect::new(0.0, 0.0, panel::WIDTH, h);
        c.fill(r, panel::RADIUS, (0.0, 0.0, 0.0, if theme.glass { theme.tint.max(0.5) } else { 1.0 }))?;
        c.stroke(r, panel::RADIUS, (1.0, 1.0, 1.0, 0.14))?;
        self.paint_panel(s, c)
    }

    /// For tests: in place at once, and without the focus.
    #[cfg(test)]
    pub fn show_quietly(&mut self, s: &Shared, card: Card, x: i32, bottom: i32, m: RECT, scale: f32) -> Result<()> {
        (self.open, self.scale, self.anchor) = (Some(card), scale, (x, bottom, m));
        self.panel.SetOpacity(1.0)?;
        win::show(self.hwnd, true);
        win::set_topmost(self.hwnd, true);
        self.paint(s)
    }

    /// Another card in the same place.
    pub fn turn_to(&mut self, s: &Shared, card: Card) -> Result<()> {
        self.open = Some(card);
        (self.hover, self.scroll) = (None, 0);
        self.redress(s)
    }

    /// The colors changed while it was open.
    pub fn redress(&mut self, s: &Shared) -> Result<()> {
        self.size = (0.0, 0.0);
        self.paint(s)
    }

    pub fn hide(&mut self, s: &Shared) -> Result<()> {
        if self.open.take().is_some() {
            self.release();
            self.mixer = None;
            s.gfx.fade(&self.panel, 0.0, 90)?;
            unsafe { SetTimer(Some(self.hwnd), TIMER_CLOSED, s.gfx.after(110), None) };
        }
        Ok(())
    }

    pub fn mixer_open(&self) -> bool {
        self.mixer.is_some()
    }

    /// New readings for the mixer; `None` folds it.
    pub fn set_mixer(&mut self, s: &Shared, rows: Option<Vec<MixerRow>>) -> Result<()> {
        // The rows must not change under a slider being dragged.
        if self.grab.is_some() || self.open != Some(Card::Volume) {
            return Ok(());
        }
        self.scroll = self.scroll.min(rows.as_ref().map_or(0, |r| r.len().saturating_sub(APPS_SHOWN)));
        self.mixer = rows;
        self.paint(s)
    }

    pub fn set_network(&mut self, state: NetworkState) {
        let count = state.wifi.as_ref().map_or(0, Vec::len);
        self.scroll = self.scroll.min(count.saturating_sub(NETS_SHOWN));
        self.network = state;
    }

    pub fn set_bluetooth(&mut self, state: BluetoothState) {
        if self.open == Some(Card::Bluetooth) {
            self.scroll = self.scroll.min(state.devices.len().saturating_sub(NETS_SHOWN));
        }
        self.bluetooth = state;
    }

    /// Rows under the title of the Bluetooth card; one of them can be a note.
    fn devices_shown(&self) -> usize {
        if self.bluetooth.on == Some(true) { self.bluetooth.devices.len().clamp(1, NETS_SHOWN) } else { 0 }
    }

    fn apps_shown(&self) -> usize {
        // One row says that nothing is playing.
        self.mixer.as_ref().map_or(0, |m| m.len().clamp(1, APPS_SHOWN))
    }

    fn outs_shown(&self) -> usize {
        self.outputs.as_ref().map_or(0, |o| o.len().min(OUTS_SHOWN))
    }

    fn out_rect(&self, i: usize) -> Rect {
        Rect::new(12.0, OUTS_TOP + (i - self.scroll) as f32 * OUT_H, WIDTH - 24.0, OUT_H)
    }

    fn nets_shown(&self) -> usize {
        self.network.wifi.as_ref().map_or(0, |w| w.len().clamp(1, NETS_SHOWN))
    }

    /// Link at the bottom of the volume and network cards.
    fn settings_link(&self) -> Rect {
        let y = match self.open {
            Some(Card::Network) if self.network.wifi.is_some() => NETS_TOP + self.nets_shown() as f32 * NET_H + 6.0,
            Some(Card::Network) => 66.0,
            Some(Card::Bluetooth) if self.devices_shown() > 0 => NETS_TOP + self.devices_shown() as f32 * NET_H + 6.0,
            Some(Card::Bluetooth) => 66.0,
            _ if self.outputs.is_some() => OUTS_TOP + self.outs_shown() as f32 * OUT_H + 6.0,
            _ if self.mixer.is_some() => APPS_TOP + self.apps_shown() as f32 * APP_H + 4.0,
            _ => MIXER_LINK.y + LINK_H + 2.0,
        };
        Rect::new(12.0, y, WIDTH - 24.0, LINK_H)
    }

    fn measure(&self, s: &Shared) -> (f32, f32) {
        match self.open {
            Some(Card::Tray) => {
                let n = s.status.overflow().len();
                let rows = n.div_ceil(tray_cols(n)) as f32;
                (tray_width(n), rows * CELL + PAD * 2.0 + CAPTION - 4.0)
            }
            Some(Card::Control) => (panel::WIDTH, self.plan(s).h),
            Some(Card::Song) => (WIDTH, song::HEIGHT),
            _ => (WIDTH, self.settings_link().y + LINK_H + 8.0),
        }
    }

    /// Resizes the window, letting the card grow upwards from the bar.
    fn fit(&mut self, s: &Shared) -> Result<()> {
        let size = self.measure(s);
        if size == self.size {
            return Ok(());
        }
        let old = std::mem::replace(&mut self.size, size);
        self.content = None;
        let k = self.scale;
        let (w, h) = ((size.0 * k) as i32, (size.1 * k) as i32);
        let (x, bottom, m) = self.anchor;
        let gap = (10.0 * k) as i32;
        let left = (x - w / 2).clamp(m.left + gap, (m.right - w - gap).max(m.left + gap));
        let top = bottom - gap - h;
        win::set_rect(self.hwnd, RECT { left, top, right: left + w, bottom: top + h });

        let theme = &s.config.theme;
        let tint = (0.0, 0.0, 0.0, if theme.glass { theme.tint.max(0.5) } else { 1.0 });
        let (w, h) = (w as f32, h as f32);
        let shape = s.gfx.shape(w, h, tint, theme.glass, (1.0, 1.0, 1.0, 0.14), 1.0)?;
        // Also drops the old content layer from the tree.
        self.panel.Children()?.RemoveAll()?;
        self.background.Children()?.RemoveAll()?;
        push(&self.panel, &self.background)?;
        push(&self.background, &shape.visual)?;
        let radius = if self.open == Some(Card::Control) { panel::RADIUS } else { RADIUS };
        let full = Rect::new(0.0, 0.0, w, h);
        let before = old.1 * k;
        let grows = old.0 == size.0 && before < h;
        if grows {
            s.gfx.morph(&shape, Rect::new(0.0, h - before, w, before), radius * k, false)?;
        }
        s.gfx.morph(&shape, full, radius * k, grows)?;
        self.shape = Some(shape);
        Ok(())
    }

    /// Repaints with the current data, resizing if needed.
    pub fn paint(&mut self, s: &Shared) -> Result<()> {
        let Some(card) = self.open else { return Ok(()) };
        self.fit(s)?;
        if self.content.is_none() {
            let layer = s.gfx.layer(self.size.0, self.size.1, self.scale)?;
            push(&self.panel, &layer.visual)?;
            layer.visual.SetOpacity(0.0)?;
            s.gfx.fade(&layer.visual, 1.0, 150)?;
            self.content = Some(layer);
        }
        let Some(layer) = &self.content else { return Ok(()) };
        s.gfx.draw(layer, |c| match card {
            Card::Volume => self.paint_volume(s, c),
            Card::Network => self.paint_network(c),
            Card::Bluetooth => self.paint_bluetooth(s, c),
            Card::Tray => self.paint_tray(s, c),
            Card::Control => self.paint_panel(s, c),
            Card::Song => self.paint_song(s, c),
        })
    }

    fn hovered(&self, r: Rect) -> bool {
        self.hover.is_some_and(|(x, y)| r.contains(x, y))
    }

    /// A row that reacts to the pointer, with an optional arrow at its end.
    fn link(&self, c: &Canvas, r: Rect, text: &str, arrow: Option<char>) -> Result<()> {
        if self.hovered(r) {
            c.fill(r, 9.0, HOVER)?;
        }
        let label = Rect::new(r.x + 8.0, r.y, r.w - 40.0, r.h);
        c.text(text, label, font(12.5, Align::Left), (1.0, 1.0, 1.0, 0.78))?;
        match arrow {
            Some(a) => glyph(c, a, Rect::new(r.x + r.w - 28.0, r.y, 20.0, r.h), 9.5, DIM),
            None => Ok(()),
        }
    }

    fn slider(&self, s: &Shared, c: &Canvas, r: Rect, level: f32, muted: bool, held: bool) -> Result<()> {
        let mid = r.y + r.h / 2.0;
        let x = r.x + r.w * level;
        let color = if muted { (1.0, 1.0, 1.0, 0.3) } else { s.accent() };
        c.fill(Rect::new(r.x, mid - 2.5, r.w, 5.0), 2.5, (1.0, 1.0, 1.0, 0.16))?;
        c.fill(Rect::new(r.x, mid - 2.5, r.w * level, 5.0), 2.5, color)?;
        let knob = if held || self.hovered(r) { 8.5 } else { 7.0 };
        c.fill(Rect::new(x - knob, mid - knob, knob * 2.0, knob * 2.0), knob, (1.0, 1.0, 1.0, 1.0))?;
        let number = format!("{}", (level * 100.0).round() as u32);
        c.text(&number, Rect::new(WIDTH - 50.0, r.y, 34.0, r.h), font(13.0, Align::Right), TEXT)
    }

    fn paint_volume(&self, s: &Shared, c: &Canvas) -> Result<()> {
        let v = s.status.volume.unwrap_or_default();
        let device = s.status.audio.as_ref().map(|a| a.device.as_str()).unwrap_or_default();
        if let Some(list) = &self.outputs {
            self.link(c, DEVICE, tr("Salida de sonido", "Sound output"), Some('\u{E70E}'))?;
            for (i, o) in list.iter().enumerate().skip(self.scroll).take(OUTS_SHOWN) {
                let r = self.out_rect(i);
                if self.hovered(r) {
                    c.fill(r, 9.0, HOVER)?;
                }
                let color = if o.current { TEXT } else { (1.0, 1.0, 1.0, 0.82) };
                glyph(c, '\u{E7F5}', Rect::new(r.x + 6.0, r.y, 24.0, r.h), 15.0, color)?;
                c.text(&o.name, Rect::new(r.x + 40.0, r.y, r.w - 74.0, r.h), font(12.5, Align::Left), color)?;
                if o.current {
                    glyph(c, '\u{E73E}', Rect::new(r.x + r.w - 28.0, r.y, 20.0, r.h), 12.0, s.accent())?;
                }
            }
            self.scrollbar(c, list.len(), OUTS_SHOWN, OUTS_TOP, OUT_H)?;
            return self.link(c, self.settings_link(), tr("Ajustes de sonido", "Sound settings"), None);
        }
        self.link(c, DEVICE, device, Some('\u{E70D}'))?;
        if self.hovered(MUTE) {
            c.fill(MUTE, 10.0, HOVER)?;
        }
        glyph(c, volume_glyph(s.status.volume), MUTE, 17.0, TEXT)?;
        self.slider(s, c, MASTER, v.level, v.muted, self.grab == Some(Grab::Master))?;

        let arrow = if self.mixer.is_some() { '\u{E70E}' } else { '\u{E70D}' };
        self.link(c, MIXER_LINK, tr("Volumen de cada app", "Volume of each app"), Some(arrow))?;
        if let Some(rows) = &self.mixer {
            if rows.is_empty() {
                let r = Rect::new(20.0, APPS_TOP, WIDTH - 40.0, APP_H);
                c.text(tr("Ninguna app tiene sonido", "No app is playing sound"), r, font(12.5, Align::Left), DIM)?;
            }
            for (i, row) in rows.iter().enumerate().skip(self.scroll).take(APPS_SHOWN) {
                let (button, slider) = self.app_rects(i);
                if self.hovered(button) {
                    c.fill(button, 10.0, HOVER)?;
                }
                let icon = Rect::new(button.x + 8.0, button.y + 8.0, 20.0, 20.0);
                match s.icons.get(&row.sound.exe).and_then(|i| i.as_ref()) {
                    Some(bmp) => c.image(bmp, icon),
                    None => glyph(c, '\u{E7F6}', button, 15.0, DIM)?,
                }
                if row.sound.muted {
                    glyph(c, '\u{E74F}', Rect::new(icon.x + 10.0, icon.y + 9.0, 14.0, 14.0), 11.0, (1.0, 0.55, 0.5, 1.0))?;
                }
                let name = Rect::new(slider.x, slider.y - 16.0, slider.w, 16.0);
                c.text(&row.name, name, font(11.5, Align::Left), (1.0, 1.0, 1.0, 0.7))?;
                self.slider(s, c, slider, row.sound.level, row.sound.muted, self.grab == Some(Grab::App(i)))?;
            }
            self.scrollbar(c, rows.len(), APPS_SHOWN, APPS_TOP, APP_H)?;
        }
        self.link(c, self.settings_link(), tr("Ajustes de sonido", "Sound settings"), None)
    }

    fn scrollbar(&self, c: &Canvas, total: usize, shown: usize, top: f32, row: f32) -> Result<()> {
        if total <= shown {
            return Ok(());
        }
        let height = shown as f32 * row - 8.0;
        let part = shown as f32 / total as f32;
        let y = top + 4.0 + height * self.scroll as f32 / total as f32;
        c.fill(Rect::new(WIDTH - 7.0, y, 3.0, height * part), 1.5, (1.0, 1.0, 1.0, 0.25))
    }

    /// Mute button and slider of an app of the mixer.
    fn app_rects(&self, i: usize) -> (Rect, Rect) {
        let y = APPS_TOP + (i - self.scroll) as f32 * APP_H;
        (Rect::new(14.0, y + 5.0, 36.0, 36.0), Rect::new(MASTER.x, y + 20.0, MASTER.w, 20.0))
    }

    fn paint_network(&self, c: &Canvas) -> Result<()> {
        let n = &self.network;
        let icon = match n.now {
            Network::Wired => '\u{E839}',
            Network::Wifi(b) => wifi_glyph(b),
            Network::Offline => '\u{F384}',
        };
        glyph(c, icon, Rect::new(16.0, 16.0, 34.0, 34.0), 21.0, TEXT)?;
        let title = match n.now {
            Network::Offline => tr("Sin conexión", "Offline"),
            _ => n.details.name.as_str(),
        };
        let big = Font { size: 14.0, semibold: true, align: Align::Left };
        c.text(title, Rect::new(60.0, 14.0, WIDTH - 78.0, 20.0), big, TEXT)?;
        let kind = match n.now {
            Network::Wired => tr("Por cable", "Wired"),
            Network::Wifi(_) => "Wi-Fi",
            Network::Offline => "",
        };
        let parts = [kind.to_string(), speed(n.details.speed), n.details.address.clone()];
        let line = parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ");
        c.text(&line, Rect::new(60.0, 34.0, WIDTH - 78.0, 18.0), font(11.5, Align::Left), DIM)?;

        if let Some(list) = &n.wifi {
            c.fill(Rect::new(18.0, 64.0, WIDTH - 36.0, 1.0), 0.0, HOVER)?;
            if list.is_empty() {
                let r = Rect::new(20.0, NETS_TOP, WIDTH - 40.0, NET_H);
                c.text(tr("Wi-Fi apagado o sin redes cerca", "Wi-Fi is off or no networks nearby"), r, font(12.5, Align::Left), DIM)?;
            }
            for (i, w) in list.iter().enumerate().skip(self.scroll).take(NETS_SHOWN) {
                let r = self.net_rect(i);
                if self.hovered(r) {
                    c.fill(r, 9.0, HOVER)?;
                }
                let color = if w.connected { TEXT } else { (1.0, 1.0, 1.0, 0.82) };
                glyph(c, wifi_glyph(w.bars), Rect::new(r.x + 6.0, r.y, 24.0, r.h), 15.0, color)?;
                c.text(&w.name, Rect::new(r.x + 40.0, r.y, r.w - 150.0, r.h), font(13.0, Align::Left), color)?;
                let note = match (w.connected, &w.profile) {
                    (true, _) => tr("Conectada", "Connected"),
                    (_, Some(_)) => tr("Guardada", "Saved"),
                    _ => "",
                };
                c.text(note, Rect::new(r.x + r.w - 108.0, r.y, 78.0, r.h), font(11.0, Align::Right), DIM)?;
                if w.secure {
                    glyph(c, '\u{E72E}', Rect::new(r.x + r.w - 26.0, r.y, 18.0, r.h), 10.5, DIM)?;
                }
            }
            self.scrollbar(c, list.len(), NETS_SHOWN, NETS_TOP, NET_H)?;
        }
        self.link(c, self.settings_link(), tr("Ajustes de red", "Network settings"), None)
    }

    fn paint_bluetooth(&self, s: &Shared, c: &Canvas) -> Result<()> {
        let b = &self.bluetooth;
        glyph(c, BLUETOOTH, Rect::new(16.0, 16.0, 34.0, 34.0), 21.0, if b.on == Some(true) { TEXT } else { DIM })?;
        let big = Font { size: 14.0, semibold: true, align: Align::Left };
        c.text("Bluetooth", Rect::new(60.0, 14.0, WIDTH - 130.0, 20.0), big, TEXT)?;
        let line = match b.on {
            None => tr("Este PC no tiene Bluetooth", "This PC has no Bluetooth"),
            Some(true) => tr("Activado", "On"),
            Some(false) => tr("Desactivado", "Off"),
        };
        c.text(line, Rect::new(60.0, 34.0, WIDTH - 130.0, 18.0), font(11.5, Align::Left), DIM)?;
        if let Some(on) = b.on {
            c.fill(SWITCH, SWITCH.h / 2.0, if on { s.accent() } else { (1.0, 1.0, 1.0, 0.22) })?;
            let knob = SWITCH.h - 6.0;
            let x = if on { SWITCH.x + SWITCH.w - knob - 3.0 } else { SWITCH.x + 3.0 };
            c.fill(Rect::new(x, SWITCH.y + 3.0, knob, knob), knob / 2.0, (0.99, 0.99, 0.99, 1.0))?;
        }
        if b.on == Some(true) {
            c.fill(Rect::new(18.0, 64.0, WIDTH - 36.0, 1.0), 0.0, HOVER)?;
            if b.devices.is_empty() {
                let r = Rect::new(20.0, NETS_TOP, WIDTH - 40.0, NET_H);
                c.text(tr("Ningún dispositivo vinculado", "No paired devices"), r, font(12.5, Align::Left), DIM)?;
            }
            for (i, d) in b.devices.iter().enumerate().skip(self.scroll).take(NETS_SHOWN) {
                let r = self.net_rect(i);
                let color = if d.connected { TEXT } else { DIM };
                glyph(c, BLUETOOTH, Rect::new(r.x + 6.0, r.y, 24.0, r.h), 14.0, color)?;
                c.text(&d.name, Rect::new(r.x + 40.0, r.y, r.w - 124.0, r.h), font(13.0, Align::Left), color)?;
                let note = if d.connected { tr("Conectado", "Connected") } else { "" };
                c.text(note, Rect::new(r.x + r.w - 84.0, r.y, 72.0, r.h), font(11.0, Align::Right), DIM)?;
            }
            self.scrollbar(c, b.devices.len(), NETS_SHOWN, NETS_TOP, NET_H)?;
        }
        let link = tr("Añadir o quitar dispositivos", "Add or remove devices");
        self.link(c, self.settings_link(), link, None)
    }

    fn net_rect(&self, i: usize) -> Rect {
        Rect::new(12.0, NETS_TOP + (i - self.scroll) as f32 * NET_H, WIDTH - 24.0, NET_H)
    }

    fn paint_tray(&self, s: &Shared, c: &Canvas) -> Result<()> {
        let (w, h) = self.size;
        let mut caption = "";
        let icons = s.status.overflow();
        let n = icons.len();
        for (i, t) in icons.into_iter().enumerate() {
            let r = cell(i, n);
            if self.hovered(r) {
                caption = t.tip.lines().next().unwrap_or_default();
                c.fill(Rect::new(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 4.0), 10.0, HOVER)?;
            }
            paint_icon(c, t, r);
        }
        let r = Rect::new(PAD, h - CAPTION - 6.0, w - PAD * 2.0, CAPTION);
        c.text(caption, r, font(11.5, Align::Center), (1.0, 1.0, 1.0, 0.7))
    }

    fn at(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.scale, y as f32 / self.scale)
    }

    pub fn icon_at(&self, s: &Shared, x: i32, y: i32) -> Option<u64> {
        let (x, y) = self.at(x, y);
        (self.open == Some(Card::Tray))
            .then(|| {
                let icons = s.status.overflow();
                let n = icons.len();
                icons.iter().enumerate().find(|(i, _)| cell(*i, n).contains(x, y)).map(|(_, t)| t.id)
            })
            .flatten()
    }

    fn app_at(&self, test: impl Fn(Rect, Rect) -> bool) -> Option<usize> {
        let last = self.mixer.as_ref()?.len().min(self.scroll + APPS_SHOWN);
        (self.scroll..last).find(|i| {
            let (button, slider) = self.app_rects(*i);
            test(button, slider)
        })
    }

    pub fn mouse(&mut self, s: &Shared, at: Option<(i32, i32)>) -> Result<()> {
        self.hover = at.map(|(x, y)| self.at(x, y));
        self.drag(s);
        self.paint(s)
    }

    pub fn press(&mut self, s: &Shared, x: i32, y: i32) -> Result<()> {
        let (x, y) = self.at(x, y);
        self.hover = Some((x, y));
        if self.open == Some(Card::Control) {
            self.grab = self.panel_grab(s, x, y);
            return self.hold(s);
        }
        if self.open == Some(Card::Song) {
            self.grab = Self::song_grab(x, y);
            return self.hold(s);
        }
        if self.open != Some(Card::Volume) || self.outputs.is_some() {
            return Ok(());
        }
        let near = |r: Rect| Rect::new(r.x - 10.0, r.y, r.w + 20.0, r.h).contains(x, y);
        self.grab = if near(MASTER) { Some(Grab::Master) } else { self.app_at(|_, r| near(r)).map(Grab::App) };
        self.hold(s)
    }

    fn hold(&mut self, s: &Shared) -> Result<()> {
        if self.grab.is_some() {
            win::capture_mouse(self.hwnd);
            self.drag(s);
            self.paint(s)?;
        }
        Ok(())
    }

    fn drag(&mut self, s: &Shared) {
        let (Some(grab), Some((x, _))) = (self.grab, self.hover) else { return };
        let level = match self.open {
            Some(Card::Control) => Self::panel_level(x),
            Some(Card::Song) => return self.set_song(s, Self::song_level(x), false),
            _ => ((x - MASTER.x) / MASTER.w).clamp(0.0, 1.0),
        };
        if grab == Grab::Light {
            return self.set_light(s, level);
        }
        let Some(audio) = &s.status.audio else { return };
        match grab {
            Grab::Light | Grab::Song => {}
            Grab::Master => {
                audio.set_level(level);
                if s.status.volume.is_some_and(|v| v.muted) {
                    audio.set_muted(false);
                }
            }
            Grab::App(i) => {
                if let Some(row) = self.mixer.as_mut().and_then(|m| m.get_mut(i)) {
                    row.sound.level = level;
                    row.sound.muted = false;
                    audio.set_app(&row.sound);
                }
            }
        }
    }

    pub fn release(&mut self) -> bool {
        let was = self.grab.take().is_some();
        if was {
            win::release_mouse();
        }
        was
    }

    /// Left button released.
    pub fn click(&mut self, s: &Shared, x: i32, y: i32) -> Option<Hit> {
        if self.release() {
            return None;
        }
        let (fx, fy) = self.at(x, y);
        let on = |r: Rect| r.contains(fx, fy);
        match self.open? {
            Card::Tray => self.icon_at(s, x, y).map(Hit::Icon),
            Card::Control => self.panel_click(s, fx, fy),
            Card::Song => self.song_click(s, fx, fy),
            Card::Volume if on(self.settings_link()) => Some(Hit::SoundSettings),
            Card::Volume if on(DEVICE) => {
                let list = s.status.audio.as_ref().filter(|_| self.outputs.is_none()).map(|a| a.outputs());
                self.show_outputs(s, list);
                None
            }
            Card::Volume if self.outputs.is_some() => {
                let list = self.outputs.as_ref()?;
                let last = list.len().min(self.scroll + OUTS_SHOWN);
                let o = &list[(self.scroll..last).find(|i| on(self.out_rect(*i)))?];
                if let Some(Err(e)) = s.status.audio.as_ref().filter(|_| !o.current).map(|a| a.set_output(o)) {
                    crate::log::write(&format!("could not change the sound output: {e}"));
                }
                self.show_outputs(s, None);
                None
            }
            Card::Volume if on(MUTE) => {
                if let (Some(a), Some(Volume { muted, .. })) = (&s.status.audio, s.status.volume) {
                    a.set_muted(!muted);
                }
                None
            }
            Card::Volume if on(MIXER_LINK) => Some(Hit::Mixer),
            Card::Volume => {
                let i = self.app_at(|button, _| on(button))?;
                let row = self.mixer.as_mut()?.get_mut(i)?;
                row.sound.muted = !row.sound.muted;
                if let Some(a) = &s.status.audio {
                    a.set_app(&row.sound);
                }
                let _ = self.paint(s);
                None
            }
            Card::Bluetooth if on(self.settings_link()) => Some(Hit::BluetoothSettings),
            Card::Bluetooth if on(SWITCH) => self.bluetooth.on.map(|on| Hit::Bluetooth(!on)),
            Card::Bluetooth => None,
            Card::Network if on(self.settings_link()) => Some(Hit::NetworkSettings),
            Card::Network => {
                let list = self.network.wifi.as_ref()?;
                let last = list.len().min(self.scroll + NETS_SHOWN);
                let n = &list[(self.scroll..last).find(|i| on(self.net_rect(*i)))?];
                match &n.profile {
                    _ if n.connected => None,
                    Some(p) => Some(Hit::Connect(p.clone())),
                    None => Some(Hit::WindowsNetworks),
                }
            }
        }
    }

    fn show_outputs(&mut self, s: &Shared, list: Option<Vec<Output>>) {
        self.mixer = None;
        // Starts with the one in use in view.
        let now = list.as_ref().and_then(|l| l.iter().position(|o| o.current)).unwrap_or(0);
        self.scroll = (now + 1).saturating_sub(OUTS_SHOWN);
        self.outputs = list;
        let _ = self.paint(s);
    }

    /// Over the main slider the wheel changes the volume. Elsewhere it unfolds
    /// the mixer, moves through the list, and folds the mixer at the top.
    pub fn wheel(&mut self, s: &Shared, delta: i32) -> Wheel {
        let down = delta < 0;
        let (total, shown) = match self.open {
            Some(Card::Control) => return self.panel_wheel(s, down),
            Some(Card::Song) => {
                self.song_wheel(s, down);
                return Wheel::Nothing;
            }
            Some(Card::Volume) if self.outputs.is_some() => {
                (self.outputs.as_ref().map_or(0, Vec::len), OUTS_SHOWN)
            },
            Some(Card::Volume) => {
                if self.hover.is_some_and(|(_, y)| y < MIXER_LINK.y) {
                    return Wheel::Volume;
                }
                match &self.mixer {
                    None => return if down { Wheel::Mixer } else { Wheel::Nothing },
                    Some(_) if !down && self.scroll == 0 => return Wheel::Mixer,
                    Some(m) => (m.len(), APPS_SHOWN),
                }
            }
            Some(Card::Network) => (self.network.wifi.as_ref().map_or(0, Vec::len), NETS_SHOWN),
            Some(Card::Bluetooth) => (self.bluetooth.devices.len(), NETS_SHOWN),
            _ => return Wheel::Nothing,
        };
        let most = total.saturating_sub(shown);
        self.scroll = if down { (self.scroll + 1).min(most) } else { self.scroll.saturating_sub(1) };
        let _ = self.paint(s);
        Wheel::Nothing
    }
}

fn font(size: f32, align: Align) -> Font {
    Font { size, semibold: false, align }
}

/// Columns that leave no big holes: one row for a few icons, then two, and so
/// on, up to six columns.
fn tray_cols(n: usize) -> usize {
    match n {
        0..=4 => n.max(1),
        5..=8 => n.div_ceil(2),
        _ => n.div_ceil(3).clamp(4, 6),
    }
}

/// Never narrower than three icons, to leave room for the names.
fn tray_width(n: usize) -> f32 {
    tray_cols(n).max(3) as f32 * CELL + PAD * 2.0
}

/// Each row is centred, also the last one if it is not full.
fn cell(i: usize, n: usize) -> Rect {
    let cols = tray_cols(n);
    let row = i / cols;
    let in_row = cols.min(n - row * cols);
    let left = (tray_width(n) - in_row as f32 * CELL) / 2.0;
    Rect::new(left + (i % cols) as f32 * CELL, PAD + row as f32 * CELL, CELL, CELL)
}

fn speed(bits: u64) -> String {
    match bits as f64 / 1e6 {
        m if m < 1.0 => String::new(),
        m if m < 1000.0 => format!("{m:.0} Mbps"),
        m => format!("{} Gbps", (m / 100.0).round() / 10.0),
    }
}

#[cfg(test)]
mod tests {
    use super::{cell, speed, tray_cols, tray_width};

    #[test]
    fn tray_card_fits_its_icons() {
        assert_eq!([1, 3, 4, 6, 8, 9, 12, 18].map(tray_cols), [1, 3, 4, 3, 4, 4, 4, 6]);
        for n in 1..40 {
            for i in 0..n {
                let r = cell(i, n);
                assert!(r.x >= 0.0 && r.x + r.w <= tray_width(n), "{i} of {n}");
                assert!((0..i).all(|j| (cell(j, n).x, cell(j, n).y) != (r.x, r.y)), "{i} of {n} overlaps");
            }
        }
    }

    #[test]
    fn speeds() {
        let all = [0, 54_000_000, 1_000_000_000, 2_500_000_000].map(speed);
        assert_eq!(all, ["", "54 Mbps", "1 Gbps", "2.5 Gbps"]);
    }
}
