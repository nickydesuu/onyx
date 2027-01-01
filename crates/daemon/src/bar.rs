//! One taskbar on one display.
//!
//! The window is always as wide as the display. What changes is the shape
//! drawn in it: a floating pill, or a strip from edge to edge. A window region
//! lets clicks beside the pill through.

use crate::{
    app::Shared,
    status::{self, Part, Status, Zone},
    win,
};
use shell_core::config::{BarRule, Clock, Extra, Pin, StartIcon, Style};
use shell_ui::{
    place, push,
    shape::{Shape, MORPH_MS},
    Align, Bitmap, Canvas, ContainerVisual, Font, Gfx, Layer, Rect, Rgba, Scene, SpriteVisual,
};
use win_hooks::{appbar::AppBar, apps::AppWindow, clock, media, monitors::{self, Monitor}};
use windows::{
    core::Result,
    Win32::{
        Foundation::{HWND, POINT, RECT},
        UI::WindowsAndMessaging::{DestroyWindow, KillTimer, SetTimer},
    },
};

pub const TIMER_REVEAL: usize = 1;
pub const TIMER_HIDE: usize = 2;
pub const TIMER_HIDDEN: usize = 3;
pub const TIMER_SHAPED: usize = 4;

/// Space between the status icons and the clock.
const CLOCK_GAP: f32 = 8.0;
/// Space between the clock and the end of the bar, besides `PAD`.
const CLOCK_END: f32 = 4.0;
/// Between the date and the time when they share a line.
const CLOCK_MIDDLE: f32 = 9.0;
const GAP: f32 = 8.0;
const PAD: f32 = 8.0;
/// Between the apps and the status area of a dock.
const MIDDLE: f32 = 10.0;
/// Room for the line that separates the apps in a capsule.
const DIVIDER: f32 = 14.0;
/// Around the song.
const AROUND: f32 = 6.0;
/// Previous, pause and next.
const BUTTONS: [f32; 3] = [30.0, 36.0, 34.0];
const SENSOR_PX: i32 = 2;
/// How far the mouse moves before a click becomes a drag.
const DRAG_START: f32 = 6.0;

pub enum Click {
    Launcher,
    App { key: String, windows: Vec<HWND> },
    /// A button of the status area; `x` is its centre in screen pixels.
    Status { zone: Zone, x: i32 },
    /// Dragged to another place: the pinned apps in their new order.
    Reordered(Vec<String>),
}

/// An app being moved along the bar.
struct Drag {
    from: usize,
    to: usize,
    /// Pointer when pressed, and its distance to the left of the icon's cell.
    start: f32,
    grab: f32,
    moving: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Item(usize),
    Status(usize),
}

/// A button of the status area, in 96-dpi units from its left.
#[derive(Clone, Copy, PartialEq)]
struct Seat {
    zone: Zone,
    x: f32,
    w: f32,
}

/// How the status area is shared out.
#[derive(Clone, PartialEq, Default)]
struct Seats {
    all: Vec<Seat>,
    /// Left and width of the song.
    song: Option<(f32, f32)>,
    clock_x: f32,
    /// 0 while the song takes its place.
    clock_w: f32,
    w: f32,
}

struct Song {
    layer: Layer,
    line: SpriteVisual,
    /// Width, height and corners.
    form: (f32, f32, f32),
}

struct Item {
    /// Empty for the launcher button.
    key: String,
    windows: Vec<HWND>,
    icon: Layer,
    drawn: bool,
}

/// Where everything goes, in 96-dpi units inside the window.
#[derive(Clone, Copy, PartialEq, Default)]
struct Form {
    x: f32,
    w: f32,
    h: f32,
    radius: f32,
    apps_x: f32,
    status_x: f32,
    /// Top of the row of icons, which keeps the bar's own height.
    row_y: f32,
}

pub struct Bar {
    pub hwnd: HWND,
    pub sensor: Option<HWND>,
    pub monitor: Monitor,
    rule: BarRule,
    /// Reserves space, and tells us when an app goes full screen.
    appbar: Option<AppBar>,
    /// That space had to be taken by hand, and in the same way it is given back.
    taken: bool,
    /// Times in a row that it was gone.
    lost: u8,
    scene: Option<Scene>,
    panel: ContainerVisual,
    background: ContainerVisual,
    shape: Option<Shape>,
    apps: ContainerVisual,
    icons: ContainerVisual,
    hover_pill: Layer,
    dots: Option<(Layer, f32)>,
    status: ContainerVisual,
    status_pill: Layer,
    status_layer: Option<(Layer, f32)>,
    zones: Vec<Zone>,
    seats: Seats,
    song: Option<Song>,
    /// A card or menu hangs from this bar, so it must stay visible.
    pub pinned: bool,
    /// The studio is open: stay visible to show every change.
    preview: bool,
    items: Vec<Item>,
    hover: Option<Target>,
    pressed: Option<Target>,
    drag: Option<Drag>,
    active: HWND,
    shown: bool,
    fullscreen: bool,
    /// On top of a full-screen game or video, because the launcher is open.
    peek: bool,
    /// A dock turned into a strip because a window is maximised.
    stretched: bool,
    form: Form,
    /// The window, in screen pixels.
    rect: RECT,
}

impl Bar {
    pub fn new(s: &Shared, monitor: Monitor, rule: BarRule, callback: u32) -> Result<Self> {
        let r = monitor.rect;
        let hwnd = win::create_bar(RECT { top: r.bottom - 1, ..r })?;
        let scene = s.gfx.scene(hwnd)?;
        let (panel, background) = (s.gfx.container()?, s.gfx.container()?);
        let (apps, icons, status) = (s.gfx.container()?, s.gfx.container()?, s.gfx.container()?);
        let hover_pill = s.gfx.layer(Self::pill_w(&rule), rule.height - 10.0, monitor.scale)?;
        let status_pill = s.gfx.layer(status::CELL, rule.height - 14.0, monitor.scale)?;
        hover_pill.visual.SetOpacity(0.0)?;
        status_pill.visual.SetOpacity(0.0)?;
        push(&scene.root, &panel)?;
        push(&panel, &background)?;
        push(&panel, &apps)?;
        push(&apps, &hover_pill.visual)?;
        push(&apps, &icons)?;
        push(&panel, &status)?;
        push(&status, &status_pill.visual)?;
        let sensor = if rule.auto_hide {
            Some(win::create_sensor(RECT { top: r.bottom - SENSOR_PX, ..r })?)
        } else {
            None
        };
        let mut bar = Self {
            hwnd,
            sensor,
            appbar: Some(AppBar::new(hwnd, callback)),
            taken: false,
            lost: 0,
            scene: Some(scene),
            panel,
            background,
            shape: None,
            apps,
            icons,
            hover_pill,
            dots: None,
            status,
            status_pill,
            status_layer: None,
            zones: s.status.zones(&s.config.status),
            seats: Seats::default(),
            song: None,
            pinned: false,
            preview: false,
            items: Vec::new(),
            hover: None,
            pressed: None,
            drag: None,
            active: HWND::default(),
            shown: false,
            fullscreen: false,
            peek: false,
            stretched: false,
            form: Form::default(),
            rect: r,
            rule,
            monitor,
        };
        bar.items.push(bar.item(s, String::new())?);
        bar.paint_pills(s)?;
        bar.draw_launcher_button(s)?;
        bar.claim_space();
        bar.build_shape(s)?;
        bar.layout(s, false)?;
        if let Some(sensor) = bar.sensor {
            place(&bar.panel, 0.0, bar.hidden_offset())?;
            win::show(sensor, true);
        } else {
            bar.shown = true;
            win::show(bar.hwnd, true);
        }
        Ok(bar)
    }

    /// Whether a new rule needs no rebuilding: at most `stretch` differs.
    pub fn accepts(&self, rule: &BarRule) -> bool {
        BarRule { stretch: rule.stretch, ..self.rule.clone() } == *rule
    }

    /// The next `update` shows it with the usual animation.
    pub fn set_stretch(&mut self, on: bool) {
        self.rule.stretch = on;
    }

    /// The looks or the language changed.
    pub fn repaint(&mut self, s: &Shared) -> Result<()> {
        self.zones = s.status.zones(&s.config.status);
        self.clear_hover(s)?;
        self.paint_pills(s)?;
        self.draw_launcher_button(s)?;
        self.build_shape(s)?;
        self.layout(s, false)
    }

    /// The windows behind changed.
    pub fn stir(&self, s: &Shared) -> Result<()> {
        match &self.shape {
            Some(shape) if self.shown => s.gfx.stir(shape),
            _ => Ok(()),
        }
    }

    pub fn set_preview(&mut self, s: &Shared, on: bool) -> Result<()> {
        self.preview = on;
        if on && self.sensor.is_some() { self.reveal(s) } else { Ok(()) }
    }

    fn paint_pills(&self, s: &Shared) -> Result<()> {
        let (w, h) = (Self::pill_w(&self.rule), self.rule.height);
        s.gfx.draw(&self.hover_pill, |c| c.fill(Rect::new(1.0, 0.0, w - 2.0, h - 10.0), 11.0, (1.0, 1.0, 1.0, 0.10)))?;
        let w = status::CELL;
        s.gfx.draw(&self.status_pill, |c| c.fill(Rect::new(1.0, 0.0, w - 2.0, h - 14.0), 9.0, (1.0, 1.0, 1.0, 0.12)))
    }

    fn cell(rule: &BarRule) -> f32 {
        rule.icon_size + rule.spacing
    }

    /// Highlight behind an app, which does not grow with a wide spacing.
    fn pill_w(rule: &BarRule) -> f32 {
        rule.icon_size + rule.spacing.min(16.0)
    }

    fn margin(&self) -> f32 {
        if self.rule.style.floats() { GAP } else { 0.0 }
    }

    /// Height of the window, which is also the space it reserves.
    fn strip_h(&self) -> f32 {
        self.rule.height + self.margin()
    }

    fn strip_w(&self) -> f32 {
        (self.monitor.rect.right - self.monitor.rect.left) as f32 / self.monitor.scale
    }

    fn hidden_offset(&self) -> f32 {
        self.strip_h() * self.monitor.scale
    }

    fn claim_space(&mut self) {
        let m = self.monitor.rect;
        let h = (self.strip_h() * self.monitor.scale).round() as i32;
        self.rect = match (&self.appbar, self.rule.auto_hide) {
            (Some(bar), false) => {
                let granted = bar.reserve_bottom(m, h);
                RECT { top: granted.top, bottom: granted.bottom, ..m }
            }
            _ => RECT { top: m.bottom - h, ..m },
        };
        win::set_rect(self.hwnd, self.rect);
    }

    /// Explorer does not reserve space on the display of its own taskbar while
    /// that one hides. Maximised windows would go under the bar, so this makes
    /// sure that they end above it.
    pub fn keep_space(&mut self) {
        if self.rule.auto_hide || self.appbar.is_none() {
            return;
        }
        if monitors::work_bottom(self.monitor.handle).is_none_or(|b| b <= self.rect.top) {
            self.lost = 0;
        } else if self.lost < 5 {
            self.lost += 1;
            self.taken = true;
            monitors::set_work_area(RECT { bottom: self.rect.top, ..self.monitor.rect });
        }
    }

    fn build_shape(&mut self, s: &Shared) -> Result<()> {
        let k = self.monitor.scale;
        let theme = &s.config.theme;
        let tint = (0.0, 0.0, 0.0, if theme.glass { theme.tint } else { 1.0 });
        let shape =
            s.gfx.shape(self.strip_w() * k, self.strip_h() * k, tint, theme.glass, (1.0, 1.0, 1.0, theme.border), 1.0)?;
        if self.capsule() && theme.glass {
            s.gfx.shine(&shape, self.strip_w() * k, self.rule.height * k)?;
        }
        self.background.Children()?.RemoveAll()?;
        push(&self.background, &shape.visual)?;
        self.shape = Some(shape);
        self.form = Form::default();
        Ok(())
    }

    fn item(&self, s: &Shared, key: String) -> Result<Item> {
        // The start button can be bigger than the apps.
        let size = self.rule.icon_size + if key.is_empty() { self.start_room() * 2.0 } else { 0.0 };
        let icon = s.gfx.layer(size, size, self.monitor.scale)?;
        let half = size * self.monitor.scale / 2.0;
        shell_ui::center(&icon.visual, half, half)?;
        push(&self.icons, &icon.visual)?;
        Ok(Item { key, windows: Vec::new(), icon, drawn: false })
    }

    /// Extra space on each side of the start button, inside its own cell.
    fn start_room(&self) -> f32 {
        let k = self.monitor.scale;
        ((self.rule.icon_size * 0.2).min(self.rule.spacing / 2.0 + 1.0) * k).floor() / k
    }

    /// Margin and side of the start button inside its layer, in whole pixels.
    fn start_form(&self, s: &Shared) -> (f32, f32) {
        let k = self.monitor.scale;
        let n = self.rule.icon_size;
        let whole = ((n + self.start_room() * 2.0) * k).round();
        let side = (n * s.config.launcher.button_size() * k).min(whole);
        let edge = ((whole - side) / 2.0).round();
        (edge / k, (whole - edge * 2.0) / k)
    }

    fn draw_launcher_button(&mut self, s: &Shared) -> Result<()> {
        let k = self.monitor.scale;
        let (edge, side) = self.start_form(s);
        let picture = s.start_picture((side * k).round() as u32);
        let r = Rect::new(edge, edge, side, side);
        s.gfx.draw(&self.items[0].icon, |c| match &picture {
            Some(Some(bmp)) => {
                c.image(bmp, r);
                Ok(())
            }
            // Still loading.
            Some(None) => Ok(()),
            None => c.shifted(edge, edge, |c| paint_start(c, s.config.launcher.icon, side, k, s.accent())),
        })?;
        self.items[0].drawn = !matches!(picture, Some(None));
        Ok(())
    }
    /// Updates buttons to match the pinned apps and the open windows, keeping
    /// their order stable.
    pub fn update(&mut self, s: &Shared, windows: &[AppWindow], active: HWND) -> Result<()> {
        let pins: &[Pin] = &s.config.pin;
        let mine = windows.iter().filter(|w| self.rule.all_windows || w.monitor == self.monitor.handle);
        let mut groups: Vec<(&str, Vec<HWND>)> = Vec::new();
        for w in mine {
            match groups.iter_mut().find(|g| g.0 == w.group()) {
                Some(g) => g.1.push(w.hwnd),
                None => groups.push((w.group(), vec![w.hwnd])),
            }
        }
        // Pinned first, then what was already there, then new apps.
        let mut order: Vec<String> = pins.iter().map(|p| p.key.clone()).collect();
        let here = self.items.iter().skip(1).map(|i| i.key.as_str());
        // EnumWindows lists the most recent first, so the oldest is last.
        let open: Vec<&str> = groups.iter().rev().map(|g| g.0).collect();
        for key in here.filter(|k| open.contains(k)).chain(open.iter().copied()).collect::<Vec<_>>() {
            if !order.iter().any(|k| k == key) {
                order.push(key.to_string());
            }
        }

        let before: Vec<(String, usize)> = self.items.iter().map(|i| (i.key.clone(), i.windows.len())).collect();
        let mut old: Vec<Item> = self.items.drain(1..).collect();
        let mut added = Vec::new();
        for key in order {
            let mut item = match old.iter().position(|i| i.key == key) {
                Some(i) => old.remove(i),
                None => {
                    added.push(self.items.len());
                    self.item(s, key)?
                }
            };
            item.windows = groups.iter().find(|g| g.0 == item.key).map(|g| g.1.clone()).unwrap_or_default();
            self.items.push(item);
        }
        for gone in old {
            self.icons.Children()?.Remove(&gone.icon.visual)?;
        }
        self.draw_icons(s)?;

        let stretch = self.rule.style.floats()
            && !self.rule.auto_hide
            && self.rule.stretch
            && windows.iter().any(|w| w.maximized && w.monitor == self.monitor.handle);
        let stretched = std::mem::replace(&mut self.stretched, stretch) != stretch;

        let after = self.items.iter().map(|i| (i.key.clone(), i.windows.len()));
        let changed = !after.eq(before);
        if changed || stretched {
            self.cancel_drag(s)?;
        }
        if changed {
            self.clear_hover(s)?;
        }
        // New icons appear in place instead of flying in from the left.
        for i in added {
            let (x, y) = self.icon_pos(i);
            place(&self.items[i].icon.visual, x * self.monitor.scale, y * self.monitor.scale)?;
        }
        // A drag in progress keeps the icons where the pointer has them.
        if self.drag.as_ref().is_some_and(|d| d.moving) {
            return Ok(());
        }
        if changed || stretched || self.active != active {
            self.active = active;
            self.layout(s, true)?;
        }
        Ok(())
    }

    fn clear_hover(&mut self, s: &Shared) -> Result<()> {
        if let Some(Target::Item(i)) = self.hover {
            if let Some(item) = self.items.get(i) {
                s.gfx.spring_scale(&item.icon.visual, 1.0)?;
            }
        }
        self.hover = None;
        self.pressed = None;
        s.gfx.fade(&self.hover_pill.visual, 0.0, 80)?;
        s.gfx.fade(&self.status_pill.visual, 0.0, 80)
    }

    fn capsule(&self) -> bool {
        self.rule.style == Style::Capsule
    }

    fn clock_face(&self, s: &Shared) -> ClockFace {
        ClockFace::new(&s.config.clock, self.rule.height, self.capsule())
    }

    fn share_out(&self, s: &Shared) -> Seats {
        let mut out = Seats::default();
        let mut x = if self.capsule() { DIVIDER } else { 0.0 };
        for zone in &self.zones {
            out.all.push(Seat { zone: *zone, x, w: status::CELL });
            x += status::CELL;
        }
        let player = &s.config.player;
        if player.enabled && s.status.song().is_some() {
            x += AROUND;
            out.song = Some((x, player.width));
            let mut part = |zone, w| {
                out.all.push(Seat { zone: Zone::Player(zone), x, w });
                x += w;
            };
            part(Part::Body, player.width - BUTTONS.iter().sum::<f32>());
            for (b, w) in [media::Command::Previous, media::Command::Toggle, media::Command::Next].into_iter().zip(BUTTONS) {
                part(Part::Button(b), w);
            }
            x += AROUND;
        }
        out.clock_x = x;
        if out.song.is_none() || !player.hide_clock {
            out.clock_w = self.clock_face(s).width(&s.gfx);
        }
        x += out.clock_w;
        for zone in Status::last_zones(&s.config.status) {
            let w = if zone == Zone::Extra(Extra::Desktop) { 16.0 } else { status::CELL + 6.0 };
            out.all.push(Seat { zone, x, w });
            x += w;
        }
        out.w = x;
        out
    }

    /// Another song, or the same one paused or moved.
    pub fn update_song(&mut self, s: &Shared) -> Result<()> {
        if self.share_out(s) != self.seats {
            self.clear_hover(s)?;
            return self.layout(s, true);
        }
        self.paint_song(s)
    }

    /// Volume, network or tray icons changed.
    pub fn update_status(&mut self, s: &Shared) -> Result<()> {
        let zones = s.status.zones(&s.config.status);
        if zones == self.zones {
            return self.paint_status(s);
        }
        self.zones = zones;
        self.clear_hover(s)?;
        self.layout(s, true)
    }

    /// Paints icons that have finished loading since the last call.
    pub fn draw_icons(&mut self, s: &Shared) -> Result<()> {
        if self.items.first().is_some_and(|i| !i.drawn) {
            self.draw_launcher_button(s)?;
        }
        let n = self.rule.icon_size;
        for item in self.items.iter_mut().filter(|i| !i.drawn) {
            if let Some(state) = s.icons.get(&item.key) {
                s.gfx.draw(&item.icon, |c| {
                    match state {
                        Some(bmp) => c.image(bmp, Rect::new(0.0, 0.0, n, n)),
                        None => c.fill(Rect::new(3.0, 3.0, n - 6.0, n - 6.0), 7.0, (1.0, 1.0, 1.0, 0.25))?,
                    }
                    Ok(())
                })?;
                item.drawn = true;
            }
        }
        Ok(())
    }

    /// A new minute, or a new second. The date is wider on some days than on
    /// others.
    pub fn tick(&mut self, s: &Shared, minute: bool) -> Result<()> {
        // Nobody sees the seconds of a hidden bar.
        if !minute && (!self.shown || (self.fullscreen && !self.peek)) {
            return Ok(());
        }
        if self.share_out(s) == self.seats { self.paint_status(s) } else { self.layout(s, true) }
    }

    fn apps_w(&self) -> f32 {
        self.items.len() as f32 * Self::cell(&self.rule)
    }


    fn target_form(&self, s: &Shared) -> Form {
        let (sw, sh, h) = (self.strip_w(), self.strip_h(), self.rule.height);
        let (status_w, capsule) = (self.seats.w, self.capsule());
        let pad = if capsule { PAD + 4.0 } else { PAD };
        if self.rule.style == Style::Edge || self.stretched {
            return Form {
                x: 0.0,
                w: sw,
                h: sh,
                radius: 0.0,
                apps_x: ((sw - self.apps_w()) / 2.0).max(PAD),
                status_x: sw - PAD - status_w,
                row_y: (sh - h) / 2.0,
            };
        }
        let w = (pad * 2.0 + self.apps_w() + MIDDLE + status_w).min(sw - GAP * 2.0);
        let x = ((sw - w) / 2.0).round();
        Form {
            x,
            w,
            h,
            radius: if capsule { h / 2.0 } else { s.config.theme.radius.min(h / 2.0) },
            apps_x: x + pad,
            status_x: x + w - pad - status_w,
            row_y: 0.0,
        }
    }

    /// Places everything, with one shared motion if `animate`.
    fn layout(&mut self, s: &Shared, animate: bool) -> Result<()> {
        let k = self.monitor.scale;
        self.seats = self.share_out(s);
        let to = self.target_form(s);
        let from = std::mem::replace(&mut self.form, to);
        if from != to {
            // Leaving the strip, the side borders must come back into view;
            // while it is a strip they sit just outside.
            let edge = to.radius == 0.0;
            let (out, below) = if edge { (2.0, 4.0) } else { (0.0, 0.0) };
            let r = Rect::new(to.x * k - out, 0.0, to.w * k + out * 2.0, to.h * k + below);
            let animate = animate && from != Form::default();
            if let Some(shape) = &self.shape {
                s.gfx.morph(shape, r, to.radius * k, animate)?;
            }
            s.gfx.glide(&self.apps, to.apps_x * k, to.row_y * k, animate)?;
            s.gfx.glide(&self.status, to.status_x * k, to.row_y * k, animate)?;
            // Both shapes stay clickable until the motion ends.
            let left = if animate { from.x.min(to.x) } else { to.x };
            let right = if animate { (from.x + from.w).max(to.x + to.w) } else { to.x + to.w };
            self.set_region(left, right);
            if animate {
                unsafe { SetTimer(Some(self.hwnd), TIMER_SHAPED, s.gfx.after(MORPH_MS as u32 + 60), None) };
            }
        }
        for (i, item) in self.items.iter().enumerate() {
            let (x, y) = self.icon_pos(i);
            place(&item.icon.visual, x * k, y * k)?;
        }
        self.paint_dots(s)?;
        self.paint_status(s)?;
        self.paint_song(s)
    }

    fn set_region(&self, left: f32, right: f32) {
        let k = self.monitor.scale;
        let whole = left <= 0.0 && right >= self.strip_w();
        let r = RECT {
            left: (left * k).floor() as i32,
            top: 0,
            right: (right * k).ceil() as i32,
            bottom: self.rect.bottom - self.rect.top,
        };
        win::set_region(self.hwnd, (!whole).then_some(r));
    }

    /// Relative to the group of apps.
    fn icon_pos(&self, i: usize) -> (f32, f32) {
        let room = if i == 0 { self.start_room() } else { 0.0 };
        let x = i as f32 * Self::cell(&self.rule) + self.rule.spacing / 2.0;
        (x - room, (self.rule.height - self.rule.icon_size) / 2.0 - 1.5 - room)
    }

    /// Marks under the apps that are open.
    fn paint_dots(&mut self, s: &Shared) -> Result<()> {
        let (w, h) = (self.apps_w(), self.rule.height);
        if self.dots.as_ref().is_none_or(|d| d.1 != w) {
            if let Some((old, _)) = self.dots.take() {
                self.apps.Children()?.Remove(&old.visual)?;
            }
            let layer = s.gfx.layer(w, 4.0, self.monitor.scale)?;
            place(&layer.visual, 0.0, (h - 7.0) * self.monitor.scale)?;
            push(&self.apps, &layer.visual)?;
            self.dots = Some((layer, w));
        }
        let Some((layer, _)) = &self.dots else { return Ok(()) };
        s.gfx.draw(layer, |c| {
            for (i, item) in self.items.iter().enumerate().filter(|(_, i)| !i.windows.is_empty()) {
                let mid = self.icon_pos(i).0 + self.rule.icon_size / 2.0;
                let (len, color) = if item.windows.contains(&self.active) {
                    (14.0, s.accent())
                } else if item.windows.len() > 1 {
                    (8.0, (1.0, 1.0, 1.0, 0.55))
                } else {
                    (4.0, (1.0, 1.0, 1.0, 0.55))
                };
                c.fill(Rect::new(mid - len / 2.0, 0.5, len, 3.0), 1.5, color)?;
            }
            Ok(())
        })
    }

    /// Status icons and clock. Tray icons can change several times per second,
    /// so the surface is reused.
    fn paint_status(&mut self, s: &Shared) -> Result<()> {
        let (w, h) = (self.seats.w, self.rule.height);
        if self.status_layer.as_ref().is_none_or(|l| l.1 != w) {
            if let Some((old, _)) = self.status_layer.take() {
                self.status.Children()?.Remove(&old.visual)?;
            }
            let layer = s.gfx.layer(w, h, self.monitor.scale)?;
            push(&self.status, &layer.visual)?;
            self.status_layer = Some((layer, w));
        }
        let Some((layer, _)) = &self.status_layer else { return Ok(()) };
        s.gfx.draw(layer, |c| self.draw_status(s, c))
    }

    fn draw_status(&self, s: &Shared, c: &Canvas) -> Result<()> {
        let h = self.rule.height;
        if self.capsule() {
            let line = h * 0.42;
            c.fill(Rect::new(DIVIDER / 2.0 - 2.0, (h - line) / 2.0, 1.0, line), 0.0, (1.0, 1.0, 1.0, 0.22))?;
        }
        for seat in &self.seats.all {
            s.status.paint(c, seat.zone, Rect::new(seat.x, 0.0, seat.w, h))?;
        }
        if self.seats.clock_w == 0.0 {
            return Ok(());
        }
        let color = if s.config.clock.accent { s.accent() } else { (1.0, 1.0, 1.0, 0.95) };
        let r = Rect::new(self.seats.clock_x, 0.0, self.seats.clock_w - CLOCK_END, h);
        self.clock_face(s).paint(&s.gfx, c, r, color)
    }

    /// Height and corners of the song.
    fn song_form(&self, s: &Shared) -> (f32, f32) {
        let h = (self.rule.height - 14.0).clamp(20.0, 64.0);
        let radius = if self.capsule() { h / 2.0 } else { s.config.theme.radius.min(h / 2.0) };
        (h, radius)
    }

    fn paint_song(&mut self, s: &Shared) -> Result<()> {
        let (Some((x, w)), Some(state)) = (self.seats.song, s.status.song()) else {
            if let Some(old) = self.song.take() {
                self.status.Children()?.Remove(&old.layer.visual)?;
                self.status.Children()?.Remove(&old.line)?;
            }
            return Ok(());
        };
        let k = self.monitor.scale;
        let (h, radius) = self.song_form(s);
        // Clear of the round corners.
        let inset = radius.max(10.0) * 0.8;
        if self.song.as_ref().is_none_or(|v| v.form != (w, h, radius)) {
            if let Some(old) = self.song.take() {
                self.status.Children()?.Remove(&old.layer.visual)?;
                self.status.Children()?.Remove(&old.line)?;
            }
            let layer = s.gfx.layer(w, h, k)?;
            let line = s.gfx.solid((0.99, 0.99, 0.99, 0.95))?;
            shell_ui::resize(&line, (w - inset * 2.0) * k, (2.0 * k).round())?;
            push(&self.status, &layer.visual)?;
            push(&self.status, &line)?;
            layer.visual.SetOpacity(0.0)?;
            s.gfx.fade(&layer.visual, 1.0, 220)?;
            self.song = Some(Song { layer, line, form: (w, h, radius) });
        }
        let Some(view) = &self.song else { return Ok(()) };
        let top = (self.rule.height - h) / 2.0;
        place(&view.layer.visual, x * k, top * k)?;
        place(&view.line, (x + inset) * k, (top + h - 3.5) * k)?;
        let hovered = match self.hover {
            Some(Target::Status(i)) => match self.seats.all.get(i) {
                Some(Seat { zone: Zone::Player(p), .. }) => Some(*p),
                _ => None,
            },
            _ => None,
        };
        let cover = s.cover.as_ref().filter(|_| s.config.player.cover);
        s.gfx.draw(&view.layer, |c| {
            draw_song(c, Rect::new(0.0, 0.0, w, h), radius, &state, cover, s.accent(), hovered)
        })?;
        match state.progress() {
            Some((at, left)) => {
                view.line.SetOpacity(1.0)?;
                s.gfx.fill_up(&view.line, at, state.playing.then_some(left))
            }
            None => view.line.SetOpacity(0.0),
        }
    }

    /// The bar as it would look, over whatever is on the canvas already.
    #[cfg(test)]
    pub fn picture(&self, s: &Shared, c: &Canvas) -> Result<()> {
        let f = self.form;
        let theme = &s.config.theme;
        let r = Rect::new(0.0, 0.0, f.w, f.h);
        c.fill(r, f.radius, (0.0, 0.0, 0.0, if theme.glass { theme.tint } else { 1.0 }))?;
        c.stroke(r, f.radius, (1.0, 1.0, 1.0, theme.border))?;
        for (i, item) in self.items.iter().enumerate() {
            let (x, y) = self.icon_pos(i);
            let k = self.monitor.scale;
            let n = self.rule.icon_size;
            let (edge, side) = if i == 0 { self.start_form(s) } else { (0.0, n) };
            let snap = |v: f32| (v * k).round() / k;
            let at = Rect::new(snap(f.apps_x - f.x) + snap(x) + edge, snap(y) + edge, side, side);
            let start = s.start_picture((side * k).round() as u32).flatten();
            match if i == 0 { start.as_ref() } else { s.icons.get(&item.key).and_then(|i| i.as_ref()) } {
                Some(bmp) => c.image(bmp, at),
                None if i == 0 => {
                    c.shifted(at.x, at.y, |c| paint_start(c, s.config.launcher.icon, side, k, s.accent()))?
                }
                None => c.fill(at, 8.0, (1.0, 1.0, 1.0, 0.2))?,
            }
        }
        c.shifted(f.status_x - f.x, 0.0, |c| self.draw_status(s, c))?;
        if let (Some((x, w)), Some(song)) = (self.seats.song, s.status.song()) {
            let (h, radius) = self.song_form(s);
            let r = Rect::new(f.status_x - f.x + x, (self.rule.height - h) / 2.0, w, h);
            draw_song(c, r, radius, &song, s.cover.as_ref(), s.accent(), None)?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn size(&self) -> (f32, f32) {
        (self.form.w, self.form.h)
    }

    fn hit(&self, x: i32, y: i32) -> Option<Target> {
        let k = self.monitor.scale;
        let (x, y) = (x as f32 / k, y as f32 / k - self.form.row_y);
        if y >= self.rule.height {
            return None;
        }
        let index = |from: f32, cell: f32, n: usize| {
            let i = ((x - from) / cell).floor();
            (i >= 0.0 && (i as usize) < n).then_some(i as usize)
        };
        let inside = x - self.form.status_x;
        let seat = self.seats.all.iter().position(|z| inside >= z.x && inside < z.x + z.w);
        seat.map(Target::Status)
            .or_else(|| index(self.form.apps_x, Self::cell(&self.rule), self.items.len()).map(Target::Item))
    }

    /// Follows the pointer with the app that was pressed.
    fn drag_to(&mut self, s: &Shared, x: i32) -> Result<()> {
        let (k, cell) = (self.monitor.scale, Self::cell(&self.rule));
        let x = x as f32 / k - self.form.apps_x;
        let Some(d) = &mut self.drag else { return Ok(()) };
        if !d.moving {
            if (x - d.start).abs() < DRAG_START {
                return Ok(());
            }
            d.moving = true;
            // On top of the icons it passes over.
            let icon = &self.items[d.from].icon.visual;
            self.icons.Children()?.Remove(icon)?;
            push(&self.icons, icon)?;
            s.gfx.fade(&self.hover_pill.visual, 0.0, 80)?;
            if let Some((dots, _)) = &self.dots {
                s.gfx.fade(&dots.visual, 0.0, 80)?;
            }
        }
        // Pinned apps stay together at the front.
        let pins = s.config.pin.len();
        let (first, last) = if d.from <= pins { (1, pins) } else { (pins + 1, self.items.len() - 1) };
        let left = (x - d.grab).clamp(first as f32 * cell, last as f32 * cell);
        let to = (left / cell).round() as usize;
        let (from, moved) = (d.from, std::mem::replace(&mut d.to, to) != to);
        let y = self.icon_pos(from).1;
        place(&self.items[from].icon.visual, (left + self.rule.spacing / 2.0) * k, y * k)?;
        if moved {
            for (i, item) in self.items.iter().enumerate().filter(|(i, _)| *i != from) {
                let (x, y) = self.icon_pos(slot(i, from, to));
                s.gfx.spring_offset(&item.icon.visual, x * k, y * k)?;
            }
        }
        Ok(())
    }

    /// Settles every icon in its place and shows the marks again.
    fn settle(&mut self, s: &Shared) -> Result<()> {
        let k = self.monitor.scale;
        for (i, item) in self.items.iter().enumerate() {
            let (x, y) = self.icon_pos(i);
            s.gfx.spring_offset(&item.icon.visual, x * k, y * k)?;
        }
        self.paint_dots(s)?;
        match &self.dots {
            Some((dots, _)) => s.gfx.fade(&dots.visual, 1.0, 160),
            None => Ok(()),
        }
    }

    /// The button was released elsewhere, or the bar changed meanwhile.
    pub fn cancel_drag(&mut self, s: &Shared) -> Result<()> {
        match self.drag.take() {
            Some(d) => {
                self.pressed = None;
                win::release_mouse();
                if d.moving { self.settle(s) } else { Ok(()) }
            }
            None => Ok(()),
        }
    }

    /// Mouse moved over the bar (client pixels), or left it.
    pub fn mouse(&mut self, s: &Shared, at: Option<(i32, i32)>) -> Result<()> {
        if let (Some(_), Some((x, _))) = (&self.drag, at) {
            self.drag_to(s, x)?;
            if self.drag.as_ref().is_some_and(|d| d.moving) {
                return Ok(());
            }
        }
        let hover = at.and_then(|(x, y)| self.hit(x, y));
        if hover == self.hover {
            return Ok(());
        }
        let before = std::mem::replace(&mut self.hover, hover);
        if let Some(Target::Item(i)) = before {
            if let Some(old) = self.items.get(i) {
                s.gfx.spring_scale(&old.icon.visual, 1.0)?;
            }
        }
        match hover {
            Some(Target::Item(i)) => {
                s.gfx.spring_scale(&self.items[i].icon.visual, 1.14)?;
                let sliding = matches!(before, Some(Target::Item(_)));
                let inside = (Self::cell(&self.rule) - Self::pill_w(&self.rule)) / 2.0;
                self.slide(s, &self.hover_pill, i as f32 * Self::cell(&self.rule) + inside, 5.0, sliding)?;
            }
            _ => s.gfx.fade(&self.hover_pill.visual, 0.0, 140)?,
        }
        // The song shows it in its own way, and the end mark needs none.
        let pill = |t: Option<Target>| match t {
            Some(Target::Status(i)) => self.seats.all.get(i).filter(|z| {
                !matches!(z.zone, Zone::Player(_) | Zone::Extra(Extra::Desktop))
            }),
            _ => None,
        };
        match pill(hover) {
            Some(z) => {
                let x = z.x + (z.w - status::CELL) / 2.0;
                self.slide(s, &self.status_pill, x, 7.0, pill(before).is_some())?;
            }
            None => s.gfx.fade(&self.status_pill.visual, 0.0, 140)?,
        }
        if self.song.is_some() { self.paint_song(s) } else { Ok(()) }
    }

    fn slide(&self, s: &Shared, pill: &Layer, x: f32, y: f32, sliding: bool) -> Result<()> {
        let (x, y) = (x * self.monitor.scale, y * self.monitor.scale);
        if sliding {
            s.gfx.spring_offset(&pill.visual, x, y)?;
        } else {
            place(&pill.visual, x, y)?;
        }
        s.gfx.fade(&pill.visual, 1.0, 90)
    }

    pub fn press(&mut self, x: i32, y: i32) {
        self.pressed = self.hit(x, y);
        self.drag = None;
        if let Some(Target::Item(from)) = self.pressed.filter(|t| *t != Target::Item(0)) {
            let start = x as f32 / self.monitor.scale - self.form.apps_x;
            let grab = start - from as f32 * Self::cell(&self.rule);
            self.drag = Some(Drag { from, to: from, start, grab, moving: false });
            // Keeps receiving the mouse when it leaves the bar.
            win::capture_mouse(self.hwnd);
        }
    }

    pub fn release(&mut self, s: &Shared, x: i32, y: i32) -> Option<Click> {
        if let Some(d) = self.drag.take() {
            win::release_mouse();
            if d.moving {
                self.pressed = None;
                self.hover = None;
                let item = self.items.remove(d.from);
                let _ = s.gfx.spring_scale(&item.icon.visual, 1.0);
                self.items.insert(d.to, item);
                if let Err(e) = self.settle(s) {
                    crate::log::write(&format!("ui: {e}"));
                }
                let pins = &self.items[1..=s.config.pin.len().min(self.items.len() - 1)];
                return Some(Click::Reordered(pins.iter().map(|i| i.key.clone()).collect()));
            }
        }
        let target = self.pressed.take().filter(|p| self.hit(x, y) == Some(*p))?;
        Some(match target {
            Target::Item(0) => Click::Launcher,
            Target::Item(i) => Click::App { key: self.items[i].key.clone(), windows: self.items[i].windows.clone() },
            Target::Status(i) => {
                let seat = self.seats.all.get(i)?;
                let x = self.form.status_x + seat.x + seat.w / 2.0;
                Click::Status { zone: seat.zone, x: self.to_screen(x) }
            }
        })
    }

    fn to_screen(&self, x: f32) -> i32 {
        self.rect.left + (x * self.monitor.scale) as i32
    }

    pub fn zone_at(&self, x: i32, y: i32) -> Option<Zone> {
        match self.hit(x, y)? {
            Target::Status(i) => self.seats.all.get(i).map(|z| z.zone),
            Target::Item(_) => None,
        }
    }

    /// App under the pointer: key, windows and centre in screen pixels.
    pub fn app_at(&self, x: i32, y: i32) -> Option<(String, Vec<HWND>, i32)> {
        match self.hit(x, y)? {
            Target::Item(i) if i > 0 => {
                let centre = self.form.apps_x + (i as f32 + 0.5) * Self::cell(&self.rule);
                Some((self.items[i].key.clone(), self.items[i].windows.clone(), self.to_screen(centre)))
            }
            _ => None,
        }
    }

    /// Top edge of the visible bar, in screen pixels.
    pub fn top(&self) -> i32 {
        self.rect.top
    }

    // Auto-hide ------------------------------------------------------------

    pub fn sensor_touched(&self) {
        if !self.shown && !self.fullscreen {
            unsafe { SetTimer(Some(self.hwnd), TIMER_REVEAL, self.rule.reveal_delay_ms.max(10), None) };
        }
    }

    pub fn timer(&mut self, s: &Shared, id: usize) -> Result<()> {
        match id {
            TIMER_REVEAL => {
                self.stop_timer(id);
                if self.sensor_rect().is_some_and(|r| win::inside(&r, win::cursor())) {
                    self.reveal(s)?;
                }
            }
            TIMER_HIDE if !self.in_use(win::cursor()) => {
                self.stop_timer(id);
                self.shown = false;
                s.gfx.spring_offset(&self.panel, 0.0, self.hidden_offset() + 4.0)?;
                unsafe { SetTimer(Some(self.hwnd), TIMER_HIDDEN, s.gfx.after(420), None) };
            }
            TIMER_HIDDEN => {
                self.stop_timer(id);
                if !self.shown {
                    win::show(self.hwnd, false);
                } else if self.fullscreen && !self.peek {
                    // Back behind the game, ready for when it closes.
                    win::set_topmost(self.hwnd, false);
                    place(&self.panel, 0.0, 0.0)?;
                }
            }
            TIMER_SHAPED => {
                self.stop_timer(id);
                self.set_region(self.form.x, self.form.x + self.form.w);
            }
            _ => {}
        }
        Ok(())
    }

    fn reveal(&mut self, s: &Shared) -> Result<()> {
        if self.shown || self.fullscreen {
            return Ok(());
        }
        self.shown = true;
        if s.config.clock.seconds {
            self.paint_status(s)?;
        }
        self.stop_timer(TIMER_HIDDEN);
        win::show(self.hwnd, true);
        win::set_topmost(self.hwnd, true);
        s.gfx.spring_offset(&self.panel, 0.0, 0.0)?;
        // Keeps firing until the mouse is somewhere else.
        unsafe { SetTimer(Some(self.hwnd), TIMER_HIDE, self.rule.hide_delay_ms, None) };
        Ok(())
    }

    pub fn peeking(&self) -> bool {
        self.peek
    }

    pub fn is_covered(&self) -> bool {
        self.fullscreen
    }

    /// Comes out over whatever covers the display, or goes back.
    pub fn set_peek(&mut self, s: &Shared, on: bool) -> Result<()> {
        if self.peek == on {
            return Ok(());
        }
        self.peek = on;
        self.stop_timer(TIMER_HIDDEN);
        if on {
            place(&self.panel, 0.0, self.hidden_offset())?;
            self.shown = true;
            win::show(self.hwnd, true);
            win::set_topmost(self.hwnd, true);
            return s.gfx.spring_offset(&self.panel, 0.0, 0.0);
        }
        self.clear_hover(s)?;
        if self.sensor.is_some() {
            self.shown = false;
        } else if !self.fullscreen {
            // The game is gone and this bar is always visible.
            return s.gfx.spring_offset(&self.panel, 0.0, 0.0);
        }
        s.gfx.spring_offset(&self.panel, 0.0, self.hidden_offset() + 4.0)?;
        unsafe { SetTimer(Some(self.hwnd), TIMER_HIDDEN, s.gfx.after(420), None) };
        Ok(())
    }

    fn sensor_rect(&self) -> Option<RECT> {
        let r = self.monitor.rect;
        self.sensor.map(|_| RECT { top: r.bottom - SENSOR_PX, ..r })
    }

    fn in_use(&self, p: POINT) -> bool {
        let shape = RECT {
            left: self.to_screen(self.form.x),
            right: self.to_screen(self.form.x + self.form.w),
            ..self.rect
        };
        self.pinned
            || self.drag.is_some()
            || self.peek
            || self.preview
            || win::inside(&shape, p)
            || self.sensor_rect().is_some_and(|r| win::inside(&r, p))
    }

    fn stop_timer(&self, id: usize) {
        let _ = unsafe { KillTimer(Some(self.hwnd), id) };
    }

    /// A game or video covers this display: get out of the way entirely.
    pub fn set_fullscreen(&mut self, on: bool) {
        if self.fullscreen == on {
            return;
        }
        self.fullscreen = on;
        if let Some(sensor) = self.sensor {
            win::show(sensor, !on);
        }
        win::set_topmost(self.hwnd, !on);
    }
}

/// Where app `i` shows while the one at `from` is held over `to`.
fn slot(i: usize, from: usize, to: usize) -> usize {
    if i == from {
        to
    } else if from < i && i <= to {
        i - 1
    } else if to <= i && i < from {
        i + 1
    } else {
        i
    }
}

/// How the time and the date share the end of the bar.
struct ClockFace {
    time: String,
    date: String,
    widest: &'static str,
    /// Against the usual size.
    k: f32,
    two_lines: bool,
    /// Centred, with a bigger and lighter time.
    big: bool,
}

impl ClockFace {
    fn new(c: &Clock, bar_h: f32, big: bool) -> Self {
        let (time, date) = clock::read(c);
        let two_lines = c.time && !date.is_empty() && !c.one_line;
        // Two lines take 34 units at the usual size, or 38, and must fit.
        let most = if two_lines { (bar_h - 4.0) / if big { 38.0 } else { 34.0 } } else { (bar_h - 4.0) / 18.0 };
        Self { time, date, widest: clock::widest(c), k: (c.size / 13.5).min(most), two_lines, big }
    }

    fn fonts(&self) -> (Font, Font) {
        if self.big {
            let font = |size: f32| Font { size: size * self.k, semibold: false, align: Align::Center };
            return (font(18.5), font(if self.two_lines { 11.0 } else { 15.0 }));
        }
        let font = |size: f32, semibold| Font { size: size * self.k, semibold, align: Align::Right };
        // Sharing the line, or alone, the date is as big as the time.
        (font(13.5, true), font(if self.two_lines { 11.0 } else { 13.0 }, false))
    }

    fn width(&self, gfx: &Gfx) -> f32 {
        let (time, date) = self.fonts();
        // A fixed time, so that the bar does not change size every minute.
        let (t, d) = (gfx.text_width(self.widest, time), gfx.text_width(&self.date, date));
        let text = match (t > 0.0, d > 0.0) {
            (false, false) => return CLOCK_END,
            (true, true) if !self.two_lines => t + d + CLOCK_MIDDLE,
            _ => t.max(d),
        };
        text.ceil() + 1.0 + CLOCK_GAP + CLOCK_END
    }

    fn paint(&self, gfx: &Gfx, c: &Canvas, r: Rect, color: shell_ui::Rgba) -> Result<()> {
        const DIM: shell_ui::Rgba = (1.0, 1.0, 1.0, 0.58);
        let (time, date) = self.fonts();
        if self.big && self.two_lines {
            // The space before the clock also belongs to its centre.
            let r = Rect::new(r.x + CLOCK_GAP / 2.0, r.y, r.w - CLOCK_GAP / 2.0, r.h);
            let top = r.h / 2.0 - 19.5 * self.k;
            c.text(&self.time, Rect::new(r.x, top, r.w, 24.0 * self.k), time, color)?;
            return c.text(&self.date, Rect::new(r.x, top + 23.0 * self.k, r.w, 15.0 * self.k), date, DIM);
        }
        let right = |f: Font| Font { align: Align::Right, ..f };
        let (time, date) = (right(time), right(date));
        if self.two_lines {
            let top = r.h / 2.0 - 17.0 * self.k;
            c.text(&self.time, Rect::new(r.x, top, r.w, 18.0 * self.k), time, color)?;
            return c.text(&self.date, Rect::new(r.x, top + 17.0 * self.k, r.w, 15.0 * self.k), date, DIM);
        }
        c.text(&self.time, r, time, color)?;
        let taken = if self.time.is_empty() { 0.0 } else { gfx.text_width(self.widest, time) + CLOCK_MIDDLE };
        c.text(&self.date, Rect::new(r.x, r.y, r.w - taken, r.h), date, DIM)
    }
}

/// The song in a pill, over its own picture. Always light over dark, whatever
/// the colors of the bar.
fn draw_song(
    c: &Canvas, r: Rect, radius: f32, song: &media::State, cover: Option<&Bitmap>, accent: Rgba, hovered: Option<Part>,
) -> Result<()> {
    const LIGHT: Rgba = (0.99, 0.99, 0.99, 1.0);
    const DARK: Rgba = (0.03, 0.03, 0.04, 1.0);
    let shade = |a| (DARK.0, DARK.1, DARK.2, a);
    c.fill(r, radius, shade(0.86))?;
    if let Some(bmp) = cover {
        c.picture(bmp, r, radius, 1.0)?;
        c.fill(r, radius, shade(0.52))?;
    }
    if hovered == Some(Part::Body) {
        c.fill(r, radius, (LIGHT.0, LIGHT.1, LIGHT.2, 0.07))?;
    }
    c.stroke(r, radius, (LIGHT.0, LIGHT.1, LIGHT.2, 0.14))?;
    // 42 units high at the usual size.
    let k = (r.h / 42.0).clamp(0.7, 1.3);
    let left = r.x + (radius * 0.75).max(12.0);
    let buttons = r.x + r.w - BUTTONS.iter().sum::<f32>();
    let font = |size: f32, semibold| Font { size: size * k, semibold, align: Align::Left };
    let top = r.y + r.h / 2.0 - 18.0 * k;
    let line = |y: f32, h: f32| Rect::new(left, top + y * k, buttons - left - 6.0, h * k);
    // Podcasts and videos may have no artist.
    let title = if song.artist.is_empty() { line(0.0, 36.0) } else { line(0.0, 18.0) };
    c.text(&song.title, title, font(13.0, true), LIGHT)?;
    c.text(&song.artist, line(16.5, 15.0), font(11.0, false), (0.99, 0.99, 0.99, 0.78))?;

    let mut x = buttons;
    for (b, w) in [media::Command::Previous, media::Command::Toggle, media::Command::Next].into_iter().zip(BUTTONS) {
        let at = Rect::new(x, r.y, w, r.h);
        x += w;
        // Next leaves room for the round end.
        let mid = if b == media::Command::Next { at.x + 15.0 } else { at.x + w / 2.0 };
        song_button(c, b, (mid, r.y + r.h / 2.0), k, song.playing, accent, LIGHT, hovered == Some(Part::Button(b)))?;
    }
    Ok(())
}

/// Also used by the control panel.
#[allow(clippy::too_many_arguments)]
pub fn song_button(
    c: &Canvas, b: media::Command, (x, y): (f32, f32), k: f32, playing: bool, accent: Rgba, ink: Rgba, hovered: bool,
) -> Result<()> {
    let main = b == media::Command::Toggle;
    let half = if main { 14.5 } else { 12.5 } * k;
    let around = Rect::new(x - half, y - half, half * 2.0, half * 2.0);
    if main {
        let grow = if hovered { 1.0 } else { 0.0 };
        let circle = Rect::new(around.x - grow, around.y - grow, around.w + grow * 2.0, around.h + grow * 2.0);
        c.fill(circle, circle.w / 2.0, accent)?;
    } else if hovered {
        c.fill(around, half, (ink.0, ink.1, ink.2, 0.18))?;
    }
    let ink = if main && shell_ui::is_bright(accent) { (0.05, 0.05, 0.06, 1.0) } else { ink };
    let symbol = match b {
        media::Command::Previous => '\u{F8AC}',
        media::Command::Next => '\u{F8AD}',
        media::Command::Toggle if playing => '\u{F8AE}',
        media::Command::Toggle => '\u{F5B0}',
    };
    status::glyph(c, symbol, around, 13.0 * k, ink)
}

/// Button that opens the launcher, in a square of side `n`. Every edge falls on
/// a whole pixel of a display with that `scale`; otherwise it looks blurred.
fn paint_start(c: &Canvas, icon: StartIcon, n: f32, scale: f32, accent: shell_ui::Rgba) -> Result<()> {
    const INK: shell_ui::Rgba = (1.0, 1.0, 1.0, 0.99);
    let whole = (n * scale).round();
    let tiles = |per_side: usize, tile: f32, gap: f32, round: f32, last: shell_ui::Rgba| {
        let (start, tile, gap) = tile_form(whole, per_side, tile, gap);
        for i in 0..per_side * per_side {
            let at = |p: usize| (start + p as f32 * (tile + gap)) / scale;
            let color = if i + 1 == per_side * per_side { last } else { INK };
            let side = tile / scale;
            c.fill(Rect::new(at(i % per_side), at(i / per_side), side, side), side * round, color)?;
        }
        Ok(())
    };
    // In the middle, with about that part of the whole.
    let middle = |part: f32| {
        let edge = (whole * (1.0 - part) / 2.0).round();
        let side = (whole - edge * 2.0) / scale;
        Rect::new(edge / scale, edge / scale, side, side)
    };
    // Its thin lines look faint when they are small: the second time fills them.
    let symbol = |g: char| {
        for _ in 0..if whole < 40.0 { 2 } else { 1 } {
            status::glyph(c, g, Rect::new(0.0, 0.0, n, n), middle(0.72).w, INK)?;
        }
        Ok(())
    };
    match icon {
        StartIcon::Windows => tiles(2, 0.35, 0.05, 0.08, INK),
        StartIcon::Grid => tiles(3, 0.18, 0.1, 0.5, accent),
        StartIcon::Ring => {
            c.ring(middle(0.72), (whole * 0.11).round().max(1.0) / scale, INK)?;
            let dot = middle(0.22);
            c.fill(dot, dot.w / 2.0, accent)
        }
        StartIcon::Home => symbol('\u{E80F}'),
        StartIcon::Search => symbol('\u{E721}'),
        // Without its picture, the usual one.
        StartIcon::Dots | StartIcon::Onyx | StartIcon::Image => tiles(2, 0.27, 0.13, 0.34, accent),
    }
}

/// Where the first tile starts, side of each one and gap between them, in
/// pixels of a square of side `whole`. `tile` and `gap` are parts of it.
fn tile_form(whole: f32, per_side: usize, tile: f32, gap: f32) -> (f32, f32, f32) {
    let n = per_side as f32;
    let (mut tile, mut gap) = ((whole * tile).round().max(1.0), (whole * gap).round().max(1.0));
    // An odd pixel left over would leave it off center.
    if (whole - tile * n - gap * (n - 1.0)) % 2.0 != 0.0 {
        if per_side % 2 == 0 { gap += 1.0 } else { tile += 1.0 }
    }
    ((whole - tile * n - gap * (n - 1.0)) / 2.0, tile, gap)
}

impl Drop for Bar {
    fn drop(&mut self) {
        // Give the screen space back while the window still exists.
        self.appbar = None;
        if self.taken {
            monitors::set_work_area(self.monitor.rect);
        }
        self.scene = None;
        for h in [Some(self.hwnd), self.sensor].into_iter().flatten() {
            let _ = unsafe { DestroyWindow(h) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{slot, tile_form};

    #[test]
    fn the_start_button_falls_on_whole_pixels() {
        for whole in 12..=120 {
            for (per_side, tile, gap) in [(2, 0.35, 0.05), (3, 0.18, 0.1), (2, 0.27, 0.13)] {
                let (start, tile, gap) = tile_form(whole as f32, per_side, tile, gap);
                let used = tile * per_side as f32 + gap * (per_side - 1) as f32;
                assert!([start, tile, gap].iter().all(|v| v.fract() == 0.0 && *v >= 0.0), "{whole}: {start} {tile} {gap}");
                assert_eq!(start * 2.0 + used, whole as f32, "centered");
            }
        }
    }

    #[test]
    fn neighbours_make_room_for_the_dragged_app() {
        for (from, to) in [(1, 4), (4, 1), (2, 3), (3, 3)] {
            let mut order: Vec<usize> = (0..6).collect();
            let moved = order.remove(from);
            order.insert(to, moved);
            for i in 0..6 {
                assert_eq!(order[slot(i, from, to)], i, "{from} to {to}");
            }
        }
    }
}