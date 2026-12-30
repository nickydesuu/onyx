//! Small card that opens above the bar: volume, or the extra tray icons.

use crate::{
    app::Shared,
    status::{glyph, paint_icon, volume_glyph},
    win,
    win::tr,
};
use shell_ui::{place, push, resize, Align, ContainerVisual, Font, Layer, Rect, Scene};
use win_hooks::{apps, audio::Volume};
use windows::{
    core::{w, Result},
    Win32::{
        Foundation::{HWND, RECT},
        UI::{
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
            WindowsAndMessaging::{SetTimer, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST},
        },
    },
};

const VOLUME_W: f32 = 300.0;
const VOLUME_H: f32 = 118.0;
const SLIDER: Rect = Rect::new(56.0, 44.0, 184.0, 28.0);
const MUTE: Rect = Rect::new(14.0, 40.0, 36.0, 36.0);
const SETTINGS: Rect = Rect::new(12.0, 82.0, VOLUME_W - 24.0, 28.0);
const COLS: usize = 5;
const CELL: f32 = 42.0;
const PAD: f32 = 10.0;
const CAPTION: f32 = 24.0;
const RADIUS: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Card {
    Volume,
    Tray,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Icon(u64),
    SoundSettings,
}

pub struct Flyout {
    pub hwnd: HWND,
    _scene: Scene,
    panel: ContainerVisual,
    background: ContainerVisual,
    content: Option<Layer>,
    pub open: Option<Card>,
    scale: f32,
    size: (f32, f32),
    /// Anchor in screen pixels, to grow or shrink in place.
    anchor: (i32, i32, RECT),
    hover: Option<(f32, f32)>,
    dragging: bool,
}

impl Flyout {
    pub fn new(s: &Shared) -> Result<Self> {
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let hwnd = win::create(w!("appcustom card"), ex, RECT { left: 0, top: 0, right: 1, bottom: 1 })?;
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
            content: None,
            open: None,
            scale: 1.0,
            size: (0.0, 0.0),
            anchor: (0, 0, RECT::default()),
            hover: None,
            dragging: false,
        })
    }

    /// `x` is the centre of the button and `bottom` the top of the bar.
    pub fn show(&mut self, s: &Shared, card: Card, x: i32, bottom: i32, monitor: RECT, scale: f32) -> Result<()> {
        self.open = Some(card);
        self.scale = scale;
        self.anchor = (x, bottom, monitor);
        self.hover = None;
        self.dragging = false;
        self.size = (0.0, 0.0);
        self.paint(s)?;
        place(&self.panel, 0.0, 14.0 * scale)?;
        win::show(self.hwnd, true);
        win::set_topmost(self.hwnd, true);
        apps::activate(self.hwnd);
        s.gfx.fade(&self.panel, 1.0, 90)?;
        s.gfx.spring_offset(&self.panel, 0.0, 0.0)
    }

    pub fn hide(&mut self, s: &Shared) -> Result<()> {
        if self.open.take().is_some() {
            self.release();
            s.gfx.fade(&self.panel, 0.0, 90)?;
            unsafe { SetTimer(Some(self.hwnd), 1, s.gfx.after(110), None) };
        }
        Ok(())
    }

    fn measure(&self, s: &Shared) -> (f32, f32) {
        match self.open {
            Some(Card::Tray) => {
                let n = s.status.overflow().len();
                (COLS as f32 * CELL + PAD * 2.0, n.div_ceil(COLS) as f32 * CELL + PAD * 2.0 + CAPTION)
            }
            _ => (VOLUME_W, VOLUME_H),
        }
    }

    fn fit(&mut self, s: &Shared) -> Result<()> {
        let size = self.measure(s);
        if size == self.size {
            return Ok(());
        }
        self.size = size;
        self.content = None;
        let k = self.scale;
        let (w, h) = ((size.0 * k) as i32, (size.1 * k) as i32);
        let (x, bottom, m) = self.anchor;
        let gap = (10.0 * k) as i32;
        let left = (x - w / 2).clamp(m.left + gap, (m.right - w - gap).max(m.left + gap));
        let top = bottom - gap - h;
        win::set_rect(self.hwnd, RECT { left, top, right: left + w, bottom: top + h });

        let theme = &s.config.theme;
        // Also drops the old content layer from the tree.
        self.panel.Children()?.RemoveAll()?;
        push(&self.panel, &self.background)?;
        self.background.Children()?.RemoveAll()?;
        let mut sheets = Vec::new();
        if theme.glass {
            sheets.push(s.gfx.glass()?);
        }
        sheets.push(s.gfx.solid((0.0, 0.0, 0.0, if theme.glass { theme.tint.max(0.5) } else { 1.0 }))?);
        for sheet in &sheets {
            resize(sheet, w as f32, h as f32)?;
            push(&self.background, sheet)?;
        }
        s.gfx.round_clip(&self.background, w as f32, h as f32, RADIUS * k)
    }

    /// Repaints with the current data, resizing if the number of icons changed.
    pub fn paint(&mut self, s: &Shared) -> Result<()> {
        let Some(card) = self.open else { return Ok(()) };
        self.fit(s)?;
        if self.content.is_none() {
            let layer = s.gfx.layer(self.size.0, self.size.1, self.scale)?;
            push(&self.panel, &layer.visual)?;
            self.content = Some(layer);
        }
        let Some(layer) = &self.content else { return Ok(()) };
        let (w, h) = self.size;
        let hovered = |r: Rect| self.hover.is_some_and(|(x, y)| r.contains(x, y));
        let light = (1.0, 1.0, 1.0, 0.10);
        s.gfx.draw(layer, |c| {
            c.stroke(Rect::new(0.0, 0.0, w, h), RADIUS, (1.0, 1.0, 1.0, 0.14))?;
            match card {
                Card::Volume => {
                    let v = s.status.volume.unwrap_or_default();
                    let device = s.status.audio.as_ref().map(|a| a.device.as_str()).unwrap_or_default();
                    let font = |size, align| Font { size, semibold: false, align };
                    c.text(device, Rect::new(18.0, 12.0, w - 36.0, 20.0), font(12.0, Align::Left), (1.0, 1.0, 1.0, 0.6))?;
                    if hovered(MUTE) {
                        c.fill(MUTE, 10.0, light)?;
                    }
                    glyph(c, volume_glyph(s.status.volume), MUTE, 17.0, (1.0, 1.0, 1.0, 0.95))?;

                    let mid = SLIDER.y + SLIDER.h / 2.0;
                    let x = SLIDER.x + SLIDER.w * v.level;
                    let accent = if v.muted { (1.0, 1.0, 1.0, 0.3) } else { s.accent() };
                    c.fill(Rect::new(SLIDER.x, mid - 2.5, SLIDER.w, 5.0), 2.5, (1.0, 1.0, 1.0, 0.16))?;
                    c.fill(Rect::new(SLIDER.x, mid - 2.5, SLIDER.w * v.level, 5.0), 2.5, accent)?;
                    let r = if self.dragging || hovered(SLIDER) { 8.5 } else { 7.0 };
                    c.fill(Rect::new(x - r, mid - r, r * 2.0, r * 2.0), r, (1.0, 1.0, 1.0, 1.0))?;
                    let percent = format!("{}", (v.level * 100.0).round() as u32);
                    let at = Rect::new(w - 50.0, SLIDER.y, 34.0, SLIDER.h);
                    c.text(&percent, at, font(14.0, Align::Right), (1.0, 1.0, 1.0, 0.95))?;

                    if hovered(SETTINGS) {
                        c.fill(SETTINGS, 9.0, light)?;
                    }
                    let label = Rect::new(SETTINGS.x + 8.0, SETTINGS.y, SETTINGS.w - 16.0, SETTINGS.h);
                    c.text(tr("Ajustes de sonido", "Sound settings"), label, font(12.5, Align::Left), (1.0, 1.0, 1.0, 0.75))
                }
                Card::Tray => {
                    let mut caption = "";
                    for (i, t) in s.status.overflow().into_iter().enumerate() {
                        let r = cell(i);
                        if hovered(r) {
                            caption = t.tip.lines().next().unwrap_or_default();
                            c.fill(Rect::new(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 4.0), 10.0, light)?;
                        }
                        paint_icon(c, t, r);
                    }
                    let r = Rect::new(PAD, h - CAPTION - 6.0, w - PAD * 2.0, CAPTION);
                    c.text(caption, r, Font { size: 11.5, semibold: false, align: Align::Center }, (1.0, 1.0, 1.0, 0.7))
                }
            }
        })
    }

    fn at(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.scale, y as f32 / self.scale)
    }

    pub fn icon_at(&self, s: &Shared, x: i32, y: i32) -> Option<u64> {
        let (x, y) = self.at(x, y);
        (self.open == Some(Card::Tray))
            .then(|| s.status.overflow().iter().enumerate().find(|(i, _)| cell(*i).contains(x, y)).map(|(_, t)| t.id))
            .flatten()
    }

    pub fn mouse(&mut self, s: &Shared, at: Option<(i32, i32)>) -> Result<()> {
        self.hover = at.map(|(x, y)| self.at(x, y));
        if self.dragging {
            self.drag(s);
        }
        self.paint(s)
    }

    pub fn press(&mut self, s: &Shared, x: i32, y: i32) -> Result<()> {
        let (x, y) = self.at(x, y);
        self.hover = Some((x, y));
        let near = Rect::new(SLIDER.x - 10.0, SLIDER.y, SLIDER.w + 20.0, SLIDER.h);
        if self.open == Some(Card::Volume) && near.contains(x, y) {
            self.dragging = true;
            unsafe { SetCapture(self.hwnd) };
            self.drag(s);
        }
        Ok(())
    }

    fn drag(&self, s: &Shared) {
        if let (Some((x, _)), Some(a)) = (self.hover, &s.status.audio) {
            a.set_level((x - SLIDER.x) / SLIDER.w);
            if s.status.volume.is_some_and(|v| v.muted) {
                a.set_muted(false);
            }
        }
    }

    pub fn release(&mut self) -> bool {
        let was = std::mem::take(&mut self.dragging);
        if was {
            let _ = unsafe { ReleaseCapture() };
        }
        was
    }

    /// Left button released.
    pub fn click(&mut self, s: &Shared, x: i32, y: i32) -> Option<Hit> {
        if self.release() {
            return None;
        }
        let (fx, fy) = self.at(x, y);
        match self.open? {
            Card::Tray => self.icon_at(s, x, y).map(Hit::Icon),
            Card::Volume if MUTE.contains(fx, fy) => {
                if let (Some(a), Some(Volume { muted, .. })) = (&s.status.audio, s.status.volume) {
                    a.set_muted(!muted);
                }
                None
            }
            Card::Volume => SETTINGS.contains(fx, fy).then_some(Hit::SoundSettings),
        }
    }
}

fn cell(i: usize) -> Rect {
    Rect::new(PAD + (i % COLS) as f32 * CELL, PAD + (i / COLS) as f32 * CELL, CELL, CELL)
}
