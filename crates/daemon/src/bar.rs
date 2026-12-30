//! One taskbar on one display.

use crate::{
    app::Shared,
    status::{self, Zone},
    win,
};
use shell_core::config::{BarRule, Style};
use shell_ui::{place, push, resize, Align, ContainerVisual, Font, Layer, Rect, Scene};
use win_hooks::{appbar::AppBar, apps::AppWindow, monitors::Monitor};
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

const CLOCK_W: f32 = 92.0;
const GAP: f32 = 8.0;
const PAD: f32 = 8.0;
const SENSOR_PX: i32 = 2;

pub enum Click {
    Launcher,
    Group(Vec<HWND>),
    /// A button of the status area; `x` is its centre in screen pixels.
    Status { zone: Zone, x: i32 },
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Item(usize),
    Status(usize),
}

struct Item {
    /// Empty for the launcher button.
    key: String,
    windows: Vec<HWND>,
    icon: Layer,
    drawn: bool,
}

pub struct Bar {
    pub hwnd: HWND,
    pub sensor: Option<HWND>,
    pub monitor: Monitor,
    rule: BarRule,
    appbar: Option<AppBar>,
    scene: Option<Scene>,
    panel: ContainerVisual,
    background: ContainerVisual,
    hover_pill: Layer,
    chrome: Option<(Layer, (f32, f32))>,
    status_pill: Layer,
    zones: Vec<Zone>,
    /// A card hangs from this bar, so it must stay visible.
    pub pinned: bool,
    /// The studio is open: stay visible to show every change.
    preview: bool,
    icons: ContainerVisual,
    items: Vec<Item>,
    hover: Option<Target>,
    pressed: Option<Target>,
    active: HWND,
    shown: bool,
    fullscreen: bool,
    /// Panel size and position inside the window, 96-dpi units.
    size: (f32, f32),
    rect: RECT,
}

impl Bar {
    pub fn new(s: &Shared, monitor: Monitor, rule: BarRule, callback: u32) -> Result<Self> {
        let r = monitor.rect;
        let hwnd = win::create_bar(RECT { top: r.bottom - 1, ..r })?;
        let scene = s.gfx.scene(hwnd)?;
        let panel = s.gfx.container()?;
        let background = s.gfx.container()?;
        let icons = s.gfx.container()?;
        let cell = Self::cell(&rule);
        let hover_pill = s.gfx.layer(cell, rule.height - 10.0, monitor.scale)?;
        s.gfx.draw(&hover_pill, |c| {
            c.fill(Rect::new(1.0, 0.0, cell - 2.0, rule.height - 10.0), 11.0, (1.0, 1.0, 1.0, 0.10))
        })?;
        hover_pill.visual.SetOpacity(0.0)?;
        let status_pill = s.gfx.layer(status::CELL, rule.height - 14.0, monitor.scale)?;
        s.gfx.draw(&status_pill, |c| {
            c.fill(Rect::new(0.0, 0.0, status::CELL, rule.height - 14.0), 9.0, (1.0, 1.0, 1.0, 0.12))
        })?;
        status_pill.visual.SetOpacity(0.0)?;
        push(&scene.root, &panel)?;
        push(&panel, &background)?;
        push(&panel, &hover_pill.visual)?;
        push(&panel, &status_pill.visual)?;
        push(&panel, &icons)?;
        let appbar = AppBar::new(hwnd, callback);
        let sensor = if rule.auto_hide {
            Some(win::create_sensor(RECT { top: r.bottom - SENSOR_PX, ..r })?)
        } else {
            None
        };
        let mut bar = Self {
            hwnd,
            sensor,
            rule,
            appbar: Some(appbar),
            scene: Some(scene),
            panel,
            background,
            hover_pill,
            chrome: None,
            status_pill,
            zones: s.status.zones(),
            pinned: false,
            preview: false,
            icons,
            items: Vec::new(),
            hover: None,
            pressed: None,
            active: HWND::default(),
            shown: false,
            fullscreen: false,
            size: (0.0, 0.0),
            rect: r,
            monitor,
        };
        bar.items.push(bar.item(s, String::new())?);
        bar.draw_launcher_button(s)?;
        bar.layout(s)?;
        if let Some(sensor) = bar.sensor {
            place(&bar.panel, 0.0, bar.hidden_offset())?;
            win::show(sensor, true);
        } else {
            bar.shown = true;
            win::show(bar.hwnd, true);
        }
        Ok(bar)
    }

    pub fn rule(&self) -> &BarRule {
        &self.rule
    }

    /// The theme changed.
    pub fn repaint(&mut self, s: &Shared) -> Result<()> {
        self.draw_launcher_button(s)?;
        self.paint_background(s)?;
        self.paint_chrome(s)
    }

    pub fn set_preview(&mut self, s: &Shared, on: bool) -> Result<()> {
        self.preview = on;
        if on && self.sensor.is_some() { self.reveal(s) } else { Ok(()) }
    }

    fn cell(rule: &BarRule) -> f32 {
        rule.icon_size + 16.0
    }

    fn margin(&self) -> f32 {
        if self.rule.style == Style::Dock { GAP } else { 0.0 }
    }

    fn hidden_offset(&self) -> f32 {
        (self.rule.height + self.margin()) * self.monitor.scale
    }

    fn item(&self, s: &Shared, key: String) -> Result<Item> {
        let size = self.rule.icon_size;
        let icon = s.gfx.layer(size, size, self.monitor.scale)?;
        let half = size * self.monitor.scale / 2.0;
        shell_ui::center(&icon.visual, half, half)?;
        push(&self.icons, &icon.visual)?;
        Ok(Item { key, windows: Vec::new(), icon, drawn: false })
    }

    fn draw_launcher_button(&mut self, s: &Shared) -> Result<()> {
        let n = self.rule.icon_size;
        let accent = s.accent();
        s.gfx.draw(&self.items[0].icon, |c| {
            let (dot, gap) = (n * 0.27, n * 0.13);
            let start = (n - dot * 2.0 - gap) / 2.0;
            for (i, (x, y)) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].into_iter().enumerate() {
                let r = Rect::new(start + x * (dot + gap), start + y * (dot + gap), dot, dot);
                c.fill(r, dot * 0.34, if i == 3 { accent } else { (1.0, 1.0, 1.0, 0.92) })?;
            }
            Ok(())
        })?;
        self.items[0].drawn = true;
        Ok(())
    }

    /// Updates buttons to match the open windows, keeping their order stable.
    pub fn update(&mut self, s: &Shared, windows: &[AppWindow], active: HWND) -> Result<()> {
        let mine = windows.iter().filter(|w| self.rule.all_windows || w.monitor == self.monitor.handle);
        let mut groups: Vec<(&str, Vec<HWND>)> = Vec::new();
        for w in mine {
            match groups.iter_mut().find(|g| g.0 == w.group()) {
                Some(g) => g.1.push(w.hwnd),
                None => groups.push((w.group(), vec![w.hwnd])),
            }
        }
        let before: Vec<(String, usize)> = self.items.iter().map(|i| (i.key.clone(), i.windows.len())).collect();

        let mut i = 1;
        while i < self.items.len() {
            match groups.iter().position(|g| g.0 == self.items[i].key) {
                Some(g) => {
                    self.items[i].windows = groups.swap_remove(g).1;
                    i += 1;
                }
                None => {
                    let gone = self.items.remove(i);
                    self.icons.Children()?.Remove(&gone.icon.visual)?;
                }
            }
        }
        // EnumWindows lists the most recent first; new apps go at the end.
        groups.sort_by_key(|g| windows.iter().rposition(|w| w.group() == g.0));
        for (key, hwnds) in groups.into_iter().rev() {
            let mut item = self.item(s, key.to_string())?;
            item.windows = hwnds;
            self.items.push(item);
        }
        self.draw_icons(s)?;

        let after = self.items.iter().map(|i| (i.key.clone(), i.windows.len()));
        let resized = !after.eq(before);
        if resized {
            self.clear_hover(s)?;
        }
        if resized || self.active != active {
            self.active = active;
            self.layout(s)?;
        }
        Ok(())
    }

    fn clear_hover(&mut self, s: &Shared) -> Result<()> {
        self.hover = None;
        self.pressed = None;
        s.gfx.fade(&self.hover_pill.visual, 0.0, 80)?;
        s.gfx.fade(&self.status_pill.visual, 0.0, 80)
    }

    /// Volume, network or tray icons changed.
    pub fn update_status(&mut self, s: &Shared) -> Result<()> {
        let zones = s.status.zones();
        if zones == self.zones {
            return self.paint_chrome(s);
        }
        let resized = zones.len() != self.zones.len();
        self.zones = zones;
        self.clear_hover(s)?;
        if resized { self.layout(s) } else { self.paint_chrome(s) }
    }

    fn status_w(&self) -> f32 {
        self.zones.len() as f32 * status::CELL
    }

    fn zone_rect(&self, i: usize) -> Rect {
        let x = self.size.0 - PAD - CLOCK_W - self.status_w() + i as f32 * status::CELL;
        Rect::new(x, 0.0, status::CELL, self.rule.height)
    }

    /// Paints icons that have finished loading since the last call.
    pub fn draw_icons(&mut self, s: &Shared) -> Result<()> {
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

    /// Recomputes size and position, and repaints the static parts.
    pub fn layout(&mut self, s: &Shared) -> Result<()> {
        let k = self.monitor.scale;
        let m = self.monitor.rect;
        let px = |v: f32| (v * k).round() as i32;
        let cell = Self::cell(&self.rule);
        let h = self.rule.height;
        let gap = if self.rule.style == Style::Dock { 10.0 } else { 0.0 };
        let content = PAD * 2.0 + self.items.len() as f32 * cell + gap + self.status_w() + CLOCK_W;
        let screen_w = (m.right - m.left) as f32 / k;

        let (rect, w) = match self.rule.style {
            Style::Dock => {
                let w = content.min(screen_w - GAP * 2.0);
                let left = m.left + ((m.right - m.left) - px(w)) / 2;
                let top = m.bottom - px(h + GAP);
                (RECT { left, top, right: left + px(w), bottom: m.bottom }, w)
            }
            Style::Edge => (RECT { top: m.bottom - px(h), ..m }, screen_w),
        };
        let rect = match (&self.appbar, self.rule.auto_hide) {
            (Some(bar), false) => {
                let granted = bar.reserve_bottom(m, rect.bottom - rect.top);
                RECT { top: granted.top, bottom: granted.bottom, ..rect }
            }
            _ => rect,
        };
        if rect != self.rect {
            win::set_rect(self.hwnd, rect);
            self.rect = rect;
        }

        if self.size != (w, h) {
            self.size = (w, h);
            self.paint_background(s)?;
        }
        for (i, item) in self.items.iter().enumerate() {
            let (x, y) = self.icon_pos(i);
            place(&item.icon.visual, x * k, y * k)?;
        }
        self.paint_chrome(s)
    }

    /// The launcher sits at the left edge of the group; the group is centred.
    fn first_x(&self) -> f32 {
        match self.rule.style {
            Style::Dock => PAD,
            Style::Edge => ((self.size.0 - self.items.len() as f32 * Self::cell(&self.rule)) / 2.0).max(PAD),
        }
    }

    fn icon_pos(&self, i: usize) -> (f32, f32) {
        let n = self.rule.icon_size;
        (self.first_x() + i as f32 * Self::cell(&self.rule) + 8.0, (self.rule.height - n) / 2.0 - 1.5)
    }

    fn paint_background(&self, s: &Shared) -> Result<()> {
        let k = self.monitor.scale;
        let (w, h) = (self.size.0 * k, self.size.1 * k);
        let theme = &s.config.theme;
        self.background.Children()?.RemoveAll()?;
        let mut sheets = Vec::new();
        if theme.glass {
            sheets.push(s.gfx.glass()?);
        }
        sheets.push(s.gfx.solid((0.0, 0.0, 0.0, if theme.glass { theme.tint } else { 1.0 }))?);
        for sheet in &sheets {
            resize(sheet, w, h)?;
            push(&self.background, sheet)?;
        }
        if self.rule.style == Style::Dock {
            s.gfx.round_clip(&self.background, w, h, self.radius(s) * k)?;
        }
        Ok(())
    }

    fn radius(&self, s: &Shared) -> f32 {
        s.config.theme.radius.min(self.rule.height / 2.0)
    }

    /// Border, running-app dots and clock.
    pub fn paint_chrome(&mut self, s: &Shared) -> Result<()> {
        let (w, h) = self.size;
        // Tray icons can change several times per second: reuse the surface.
        if self.chrome.as_ref().is_none_or(|c| c.1 != (w, h)) {
            if let Some((old, _)) = self.chrome.take() {
                self.panel.Children()?.Remove(&old.visual)?;
            }
            let layer = s.gfx.layer(w, h, self.monitor.scale)?;
            push(&self.panel, &layer.visual)?;
            self.chrome = Some((layer, (w, h)));
        }
        let Some((layer, _)) = &self.chrome else { return Ok(()) };
        let radius = self.radius(s);
        let accent = s.accent();
        s.gfx.draw(layer, |c| {
            let line = (1.0, 1.0, 1.0, 0.13);
            match self.rule.style {
                Style::Dock => c.stroke(Rect::new(0.0, 0.0, w, h), radius, line)?,
                Style::Edge => c.fill(Rect::new(0.0, 0.0, w, 1.0), 0.0, (1.0, 1.0, 1.0, 0.09))?,
            }
            for (i, item) in self.items.iter().enumerate().skip(1) {
                let (x, _) = self.icon_pos(i);
                let mid = x + self.rule.icon_size / 2.0;
                let (len, color) = if item.windows.contains(&self.active) {
                    (14.0, accent)
                } else if item.windows.len() > 1 {
                    (8.0, (1.0, 1.0, 1.0, 0.55))
                } else {
                    (4.0, (1.0, 1.0, 1.0, 0.55))
                };
                c.fill(Rect::new(mid - len / 2.0, h - 6.5, len, 3.0), 1.5, color)?;
            }
            for (i, zone) in self.zones.iter().enumerate() {
                s.status.paint(c, *zone, self.zone_rect(i))?;
            }
            let (time, date, _) = win::clock();
            let x = w - CLOCK_W - PAD;
            let top = h / 2.0 - 17.0;
            let font = |size, semibold| Font { size, semibold, align: Align::Right };
            c.text(&time, Rect::new(x, top, CLOCK_W - 4.0, 18.0), font(13.5, true), (1.0, 1.0, 1.0, 0.95))?;
            c.text(&date, Rect::new(x, top + 17.0, CLOCK_W - 4.0, 15.0), font(11.0, false), (1.0, 1.0, 1.0, 0.58))
        })?;
        Ok(())
    }

    fn hit(&self, x: i32, y: i32) -> Option<Target> {
        let k = self.monitor.scale;
        let (x, y) = (x as f32 / k, y as f32 / k);
        if let Some(i) = (0..self.zones.len()).find(|i| self.zone_rect(*i).contains(x, y)) {
            return Some(Target::Status(i));
        }
        let i = ((x - self.first_x()) / Self::cell(&self.rule)).floor();
        (i >= 0.0 && (i as usize) < self.items.len() && y < self.rule.height).then_some(Target::Item(i as usize))
    }

    /// Mouse moved over the bar (client pixels), or left it.
    pub fn mouse(&mut self, s: &Shared, at: Option<(i32, i32)>) -> Result<()> {
        let hover = at.and_then(|(x, y)| self.hit(x, y));
        if hover == self.hover {
            return Ok(());
        }
        let k = self.monitor.scale;
        let before = self.hover;
        self.hover = hover;

        if let Some(Target::Item(i)) = before {
            if let Some(old) = self.items.get(i) {
                s.gfx.spring_scale(&old.icon.visual, 1.0)?;
            }
        }
        match hover {
            Some(Target::Item(i)) => {
                s.gfx.spring_scale(&self.items[i].icon.visual, 1.14)?;
                let x = (self.first_x() + i as f32 * Self::cell(&self.rule)) * k;
                let sliding = matches!(before, Some(Target::Item(_)));
                self.slide(s, &self.hover_pill, x, 5.0 * k, sliding)?;
            }
            _ => s.gfx.fade(&self.hover_pill.visual, 0.0, 140)?,
        }
        match hover {
            Some(Target::Status(i)) => {
                let sliding = matches!(before, Some(Target::Status(_)));
                self.slide(s, &self.status_pill, self.zone_rect(i).x * k, 7.0 * k, sliding)?;
            }
            _ => s.gfx.fade(&self.status_pill.visual, 0.0, 140)?,
        }
        Ok(())
    }

    fn slide(&self, s: &Shared, pill: &Layer, x: f32, y: f32, sliding: bool) -> Result<()> {
        if sliding {
            s.gfx.spring_offset(&pill.visual, x, y)?;
        } else {
            place(&pill.visual, x, y)?;
        }
        s.gfx.fade(&pill.visual, 1.0, 90)
    }

    pub fn press(&mut self, x: i32, y: i32) {
        self.pressed = self.hit(x, y);
    }

    pub fn release(&mut self, x: i32, y: i32) -> Option<Click> {
        let target = self.pressed.take().filter(|p| self.hit(x, y) == Some(*p))?;
        Some(match target {
            Target::Item(0) => Click::Launcher,
            Target::Item(i) => Click::Group(self.items[i].windows.clone()),
            Target::Status(i) => {
                let r = self.zone_rect(i);
                let x = self.rect.left + ((r.x + r.w / 2.0) * self.monitor.scale) as i32;
                Click::Status { zone: self.zones[i], x }
            }
        })
    }

    pub fn zone_at(&self, x: i32, y: i32) -> Option<Zone> {
        match self.hit(x, y)? {
            Target::Status(i) => self.zones.get(i).copied(),
            Target::Item(_) => None,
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
                }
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
        self.stop_timer(TIMER_HIDDEN);
        win::show(self.hwnd, true);
        win::set_topmost(self.hwnd, true);
        s.gfx.spring_offset(&self.panel, 0.0, 0.0)?;
        // Keeps firing until the mouse is somewhere else.
        unsafe { SetTimer(Some(self.hwnd), TIMER_HIDE, self.rule.hide_delay_ms, None) };
        Ok(())
    }

    fn sensor_rect(&self) -> Option<RECT> {
        let r = self.monitor.rect;
        self.sensor.map(|_| RECT { top: r.bottom - SENSOR_PX, ..r })
    }

    fn in_use(&self, p: POINT) -> bool {
        self.pinned || self.preview || win::inside(&self.rect, p) || self.sensor_rect().is_some_and(|r| win::inside(&r, p))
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

impl Drop for Bar {
    fn drop(&mut self) {
        // Give the screen space back while the window still exists.
        self.appbar = None;
        self.scene = None;
        for h in [Some(self.hwnd), self.sensor].into_iter().flatten() {
            let _ = unsafe { DestroyWindow(h) };
        }
    }
}
