//! Centred launcher opened by the Windows key.

use crate::{app::Shared, status::glyph, widgets, win, win::tr};
use serde::{Deserialize, Serialize};
use shell_core::{
    config::{Home, Pin, Speed},
    presets::Preset,
    files, search, versions,
};
use shell_ui::{
    icons::{App, Request, APPS_FOLDER},
    place, push, resize, set_scale, Align, Canvas, ContainerVisual, Font, Layer, Rect, Scene,
};
use std::collections::HashMap;
use win_hooks::{apps, media, monitors, system, weather};
use windows::{
    core::{w, Result, HSTRING},
    Win32::{
        Foundation::{HWND, RECT},
        UI::{
            Input::KeyboardAndMouse::*,
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                SetTimer, SW_SHOWNORMAL, WM_TIMER, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            },
        },
    },
};

pub const TIMER_CLOSED: usize = 1;
/// Keeps the clock and the rest of the cards moving while it is open.
pub const TIMER_WIDGETS: usize = 2;

const W: f32 = 640.0;
/// Room for the apps, or for the results.
const BODY: f32 = 362.0;
/// Key of the program's own icon.
const OWN_ICON: &str = "onyx";
const HEAD: f32 = 68.0;
const FOOT: f32 = 48.0;
/// Buttons at the bottom right, in this order.
const POWER: [Command; 4] = [Command::Lock, Command::Sleep, Command::Restart, Command::Shutdown];
const POWER_SIZE: f32 = 32.0;
const COLS: usize = 6;
const ROWS: usize = 3;
const CELL_H: f32 = (BODY - 16.0) / ROWS as f32;
const LINE_H: f32 = (BODY - 16.0) / 7.0;
/// Rows of the list from A to Z.
const ROW_H: f32 = 44.0;
const LETTER_H: f32 = 30.0;
/// Letters at the right end of that list.
const INDEX_W: f32 = 26.0;
/// Marks a program that is opened by its file.
const FILE: &str = "file:";
const WHITE: (f32, f32, f32, f32) = (1.0, 1.0, 1.0, 0.95);
const DIM: (f32, f32, f32, f32) = (1.0, 1.0, 1.0, 0.45);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Command {
    Restore,
    Reload,
    Config,
    Lock,
    Sleep,
    Restart,
    Shutdown,
    SignOut,
    Speed(Speed),
    /// From the music card.
    Song(media::Command),
    Player,
    /// From the cards with buttons.
    Open(widgets::Shortcut),
    Theme(&'static Preset),
}

const COMMANDS: [Command; 13] = [
    Command::Shutdown,
    Command::Restart,
    Command::Sleep,
    Command::SignOut,
    Command::Restore,
    Command::Reload,
    Command::Config,
    Command::Lock,
    Command::Speed(Speed::Slow),
    Command::Speed(Speed::Normal),
    Command::Speed(Speed::Fast),
    Command::Speed(Speed::VeryFast),
    Command::Speed(Speed::Off),
];

impl Command {
    pub fn label(self) -> &'static str {
        match self {
            Self::Restore => tr("Desactivar Onyx (restaurar Windows)", "Turn off Onyx (restore Windows)"),
            Self::Reload => tr("Recargar ajustes de la barra", "Reload bar settings"),
            Self::Config => "Onyx",
            Self::Lock => tr("Bloquear el equipo", "Lock this PC"),
            Self::Sleep => tr("Suspender el equipo", "Put this PC to sleep"),
            Self::Restart => tr("Reiniciar el equipo", "Restart this PC"),
            Self::Shutdown => tr("Apagar el equipo", "Shut down this PC"),
            Self::SignOut => tr("Cerrar sesión", "Sign out"),
            Self::Speed(Speed::Slow) => tr("Animaciones: lentas", "Animations: slow"),
            Self::Speed(Speed::Normal) => tr("Animaciones: normales", "Animations: normal"),
            Self::Speed(Speed::Fast) => tr("Animaciones: rápidas", "Animations: fast"),
            Self::Speed(Speed::VeryFast) => tr("Animaciones: muy rápidas", "Animations: very fast"),
            Self::Song(_) | Self::Player | Self::Open(_) | Self::Theme(_) => "",
            Self::Speed(Speed::Off) => tr("Animaciones: ninguna", "Animations: off"),
        }
    }
}

impl Command {
    /// Other words that find it.
    fn also(self) -> &'static [&'static str] {
        match self {
            Self::Lock => &["Bloquear", "Lock"],
            Self::Sleep => &["Suspender", "Sleep"],
            Self::Restart => &["Reiniciar", "Restart", "Reboot"],
            Self::Shutdown => &["Apagar", "Shut down", "Power off"],
            Self::SignOut => &["Cerrar sesión", "Sign out", "Log off"],
            Self::Config => &["Configurar la barra", "Ajustes de Onyx", "Customize the bar", "Onyx settings"],
            _ => &[],
        }
    }

    /// What it asks before going ahead, for the ones that close everything.
    fn confirm(self) -> Option<&'static str> {
        match self {
            Self::Restart => Some(tr("Pulsa otra vez para reiniciar", "Press again to restart")),
            Self::Shutdown => Some(tr("Pulsa otra vez para apagar", "Press again to shut down")),
            Self::SignOut => Some(tr("Pulsa otra vez para cerrar sesión", "Press again to sign out")),
            _ => None,
        }
    }

    pub fn icon(self) -> char {
        match self {
            Self::Restore => '\u{E7A7}',
            Self::Reload => '\u{E72C}',
            Self::Config => '\u{E713}',
            Self::Lock => '\u{E72E}',
            Self::Sleep => '\u{E708}',
            Self::Restart => '\u{E777}',
            Self::Shutdown => '\u{E7E8}',
            Self::SignOut => '\u{F3B1}',
            Self::Speed(_) => '\u{EC4A}',
            Self::Song(_) | Self::Player | Self::Open(_) | Self::Theme(_) => '\u{E8D6}',
        }
    }

    /// How well it fits what was typed. Commands need a clear match.
    fn score(self, query: &str) -> Option<u32> {
        let names = std::iter::once(self.label()).chain(self.also().iter().copied());
        names.filter_map(|n| search::score(query, &search::fold(n))).max().filter(|s| *s >= 2000)
    }
}

#[derive(Clone)]
enum Entry {
    App(App),
    Command(Command),
}

#[derive(Default, Serialize, Deserialize)]
struct Usage {
    #[serde(default)]
    count: HashMap<String, u32>,
}

pub struct Launcher {
    pub hwnd: HWND,
    _scene: Scene,
    panel: ContainerVisual,
    background: ContainerVisual,
    selection: ContainerVisual,
    content: Option<Layer>,
    apps: Vec<App>,
    usage: Usage,
    query: Vec<u16>,
    results: Vec<Entry>,
    /// Place of each result, from the top of everything that can be scrolled.
    slots: Vec<Rect>,
    /// First letters of the list and where each one starts.
    letters: Vec<(char, f32)>,
    /// Where the results are seen, and how far down they are.
    area: Rect,
    scroll: f32,
    /// Height now, and the most it takes while open. Typing can need more room.
    height: f32,
    tallest: f32,
    /// What fits on the display.
    room: f32,
    board: Option<Layer>,
    /// Rows of cards that fit on the display.
    rows: u32,
    meter: system::Meter,
    load: system::Load,
    /// Pointer over the cards.
    over: Option<(f32, f32)>,
    selected: usize,
    /// Waiting for a second press.
    armed: Option<Command>,
    /// Button of `POWER` under the pointer.
    power: Option<usize>,
    pub open: bool,
    /// Display it opened on.
    pub monitor: windows::Win32::Graphics::Gdi::HMONITOR,
    /// Closed by opening something, which gets the focus instead.
    pub chose: bool,
    scale: f32,
    /// Ignore the pointer until it really moves, so opening under a still
    /// mouse does not steal the selection.
    mouse: Option<(i32, i32)>,
}

impl Launcher {
    pub fn new(s: &Shared) -> Result<Self> {
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let hwnd = win::create(w!("Onyx launcher"), ex, RECT { left: 0, top: 0, right: 1, bottom: 1 })?;
        let scene = s.gfx.scene(hwnd)?;
        let (panel, background, selection) = (s.gfx.container()?, s.gfx.container()?, s.gfx.container()?);
        push(&scene.root, &panel)?;
        push(&panel, &background)?;
        push(&panel, &selection)?;
        panel.SetOpacity(0.0)?;
        let usage = std::fs::read_to_string(usage_path())
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default();
        Ok(Self {
            hwnd,
            _scene: scene,
            panel,
            background,
            selection,
            content: None,
            apps: Vec::new(),
            usage,
            query: Vec::new(),
            results: Vec::new(),
            slots: Vec::new(),
            letters: Vec::new(),
            area: Rect::default(),
            scroll: 0.0,
            height: 0.0,
            tallest: 0.0,
            room: 0.0,
            board: None,
            rows: 0,
            meter: system::Meter::default(),
            load: system::Load::default(),
            over: None,
            selected: 0,
            armed: None,
            power: None,
            open: false,
            monitor: Default::default(),
            chose: false,
            scale: 0.0,
            mouse: None,
        })
    }

    pub fn show(&mut self, s: &Shared) -> Result<()> {
        let Some(m) = monitors::under_cursor() else { return Ok(()) };
        self.scale = m.scale;
        self.room = (m.rect.bottom - m.rect.top) as f32 / m.scale * 0.9;
        self.query.clear();
        self.frame(s);
        let (w, h) = ((W * m.scale) as i32, (self.tallest * m.scale) as i32);
        let left = m.rect.left + (m.rect.right - m.rect.left - w) / 2;
        let top = m.rect.top + (m.rect.bottom - m.rect.top - h) / 2;
        win::set_rect(self.hwnd, RECT { left, top, right: left + w, bottom: top + h });
        self.paint_background(s)?;

        self.open = true;
        self.monitor = m.handle;
        self.chose = false;
        self.over = None;
        self.power = None;
        self.mouse = None;
        self.search(s)?;
        // Newly installed apps show up without a restart.
        s.loader.request(Request::Apps);
        let l = &s.config.launcher;
        if !l.cards.is_empty() {
            self.load = self.meter.read();
            // Soon, to have something to compare the processor with.
            unsafe { SetTimer(Some(self.hwnd), TIMER_WIDGETS, 350, None) };
        }
        if let Some(place) = l.place.as_ref().filter(|_| l.cards.iter().any(|c| c.kind.is_weather())) {
            weather::refresh(place, self.hwnd, WM_TIMER, TIMER_WIDGETS);
        }

        set_scale(&self.panel, 0.95)?;
        win::show(self.hwnd, true);
        win::set_topmost(self.hwnd, true);
        apps::activate(self.hwnd);
        s.gfx.fade(&self.panel, 1.0, 110)?;
        s.gfx.spring_scale(&self.panel, 1.0)
    }

    /// For tests: lays everything out for a display of that height, without
    /// showing it. Then `picture` draws it.
    #[cfg(test)]
    pub fn pretend(&mut self, s: &Shared, room: f32, typed: &str, scroll: f32) -> Result<f32> {
        (self.scale, self.room, self.query) = (1.5, room, typed.encode_utf16().collect());
        self.search(s)?;
        self.scroll = scroll.min(self.furthest());
        self.load = system::Load { cpu: 0.23, memory: 0.61, disk: 0.93, down: 3_400_000.0, up: 51_200.0 };
        Ok(self.height)
    }

    /// For tests: how many things hang from the panel.
    #[cfg(test)]
    pub fn layers(&self) -> i32 {
        self.panel.Children().and_then(|c| c.Count()).unwrap()
    }

    #[cfg(test)]
    pub fn picture(&self, s: &Shared, c: &Canvas) -> Result<()> {
        c.fill(Rect::new(0.0, 0.0, W, self.height), 22.0, (0.0, 0.0, 0.0, s.config.theme.tint.max(0.5)))?;
        if self.selected < self.results.len() {
            c.clipped(self.area, |c| c.fill(self.slot(self.selected), 12.0, (1.0, 1.0, 1.0, 0.10)))?;
        }
        self.draw(s, c)?;
        if self.query.is_empty() {
            c.shifted(0.0, HEAD, |c| self.cards(s).paint(c))?;
        }
        Ok(())
    }

    /// The settings changed. Closed, it is painted when it opens.
    pub fn refresh(&mut self, s: &Shared) -> Result<()> {
        self.drop_board()?;
        if self.open {
            self.frame(s);
            self.paint_background(s)?;
            self.search(s)?;
        }
        Ok(())
    }

    /// Off the screen too: forgetting the layer alone would leave it there.
    fn drop_board(&mut self) -> Result<()> {
        match self.board.take() {
            Some(old) => self.panel.Children()?.Remove(&old.visual),
            None => Ok(()),
        }
    }

    /// Once per second while there are cards on screen.
    pub fn tick(&mut self, s: &Shared) -> Result<()> {
        unsafe { SetTimer(Some(self.hwnd), TIMER_WIDGETS, 1000, None) };
        self.load = self.meter.read();
        self.paint_board(s)
    }

    /// Name and shell path of an app on the bar. Programs without an entry in
    /// the Start menu are opened by their file.
    pub fn describe(&self, app_id: Option<&str>, exe: &str) -> (String, String) {
        let file = exe.rsplit('\\').next().unwrap_or(exe);
        let known = app_id.and_then(|id| self.apps.iter().find(|a| a.id.eq_ignore_ascii_case(id)));
        let listed = || {
            let tail = format!("\\{}", file.to_lowercase());
            self.apps.iter().find(|a| a.id.to_lowercase().ends_with(&tail))
        };
        let stem = file.rsplit_once('.').map_or(file, |f| f.0);
        let mut plain = stem.chars();
        let plain = plain.next().map(|c| c.to_uppercase().chain(plain).collect()).unwrap_or_default();
        let name = known.or_else(listed).map_or(plain, |a| a.name.clone());
        let target = known.map_or(versions::steady(exe), |a| format!("{APPS_FOLDER}{}", a.id));
        (name, target)
    }

    /// Pins made before by the folder of one version, with what does not change
    /// instead. `None` if they are all fine.
    pub fn steady_pins(&self, pins: &[Pin]) -> Option<Vec<Pin>> {
        let mut out: Vec<Pin> = Vec::new();
        for p in pins {
            let p = steady_pin(p, &self.apps);
            if !out.iter().any(|o| o.key == p.key) {
                out.push(p);
            }
        }
        (out != pins).then_some(out)
    }

    pub fn hide(&mut self, s: &Shared) -> Result<()> {
        if self.open {
            self.open = false;
            s.gfx.fade(&self.panel, 0.0, 90)?;
            unsafe { SetTimer(Some(self.hwnd), TIMER_CLOSED, s.gfx.after(110), None) };
        }
        Ok(())
    }

    pub fn set_apps(&mut self, s: &Shared, apps: Vec<App>) -> Result<()> {
        if apps != self.apps {
            self.apps = apps;
            if self.open {
                self.search(s)?;
            }
        }
        Ok(())
    }

    fn paint_background(&self, s: &Shared) -> Result<()> {
        let k = self.scale;
        let theme = &s.config.theme;
        self.background.Children()?.RemoveAll()?;
        let mut sheets = Vec::new();
        if theme.glass {
            sheets.push(s.gfx.glass()?);
        }
        sheets.push(s.gfx.solid((0.0, 0.0, 0.0, if theme.glass { theme.tint.max(0.5) } else { 1.0 }))?);
        for sheet in &sheets {
            resize(sheet, W * k, self.height * k)?;
            push(&self.background, sheet)?;
        }
        s.gfx.round_clip(&self.background, W * k, self.height * k, 22.0 * k)?;
        // Below it, clicks belong to whatever is behind.
        let part = RECT { left: 0, top: 0, right: (W * k) as i32, bottom: (self.height * k) as i32 };
        win::set_region(self.hwnd, (self.height < self.tallest).then_some(part));
        shell_ui::center(&self.panel, W * k / 2.0, self.height * k / 2.0)
    }

    fn text(&self) -> String {
        String::from_utf16_lossy(&self.query)
    }

    /// Shares out the height between the cards and the apps.
    fn frame(&mut self, s: &Shared) {
        let l = &s.config.launcher;
        let least = if l.home == Home::Search { 0.0 } else { CELL_H + 16.0 };
        self.rows = widgets::rows_in(self.room - HEAD - FOOT - least);
        let cards = widgets::height(&l.cards, self.rows);
        let body = if least == 0.0 { 0.0 } else { (self.room - HEAD - FOOT - cards).clamp(least, BODY) };
        let home = HEAD + cards + body + FOOT;
        self.tallest = home.max(HEAD + BODY + FOOT);
        let typing = !self.query.is_empty();
        self.height = if typing { self.tallest } else { home };
        let top = if typing { HEAD } else { HEAD + cards };
        self.area = Rect::new(0.0, top, W, self.height - top - FOOT);
    }

    /// The home view, or `None` while typing.
    fn home(&self, s: &Shared) -> Option<Home> {
        self.query.is_empty().then_some(s.config.launcher.home)
    }

    fn grid(&self, s: &Shared) -> bool {
        matches!(self.home(s), Some(Home::Used | Home::Pinned | Home::All))
    }

    fn uses(&self, a: &App) -> u32 {
        self.usage.count.get(&a.id).copied().unwrap_or(0)
    }

    fn home_apps(&self, s: &Shared, home: Home) -> Vec<App> {
        let mut list: Vec<App> = self.apps.iter().filter(|a| !is_noise(&a.name)).cloned().collect();
        let room = COLS * (((self.area.h - 16.0) / CELL_H).round() as usize).max(1);
        match home {
            Home::Search => list.clear(),
            Home::Used | Home::Pinned => {
                list.sort_by_key(|a| std::cmp::Reverse(self.uses(a)));
                if home == Home::Pinned {
                    let mut first: Vec<App> = s.config.pin.iter().map(|p| self.pinned(p)).collect();
                    list.retain(|a| !first.iter().any(|f| f.id == a.id || f.name == a.name));
                    first.append(&mut list);
                    list = first;
                }
                list.truncate(room);
            }
            Home::All | Home::List => list.sort_by_cached_key(|a| (initial(&a.name) != '#', search::fold(&a.name))),
        }
        list
    }

    fn pinned(&self, p: &Pin) -> App {
        let known = listed(p, &self.apps);
        known.cloned().unwrap_or_else(|| App { name: p.name.clone(), id: format!("{FILE}{}", p.target) })
    }

    fn search(&mut self, s: &Shared) -> Result<()> {
        let query = search::fold(self.text().trim());
        let before = self.height;
        self.frame(s);
        if self.height != before && before > 0.0 {
            self.paint_background(s)?;
        }
        self.results = if let Some(home) = self.home(s) {
            self.home_apps(s, home).into_iter().map(Entry::App).collect()
        } else {
            let mut hits: Vec<(u32, Entry)> = self
                .apps
                .iter()
                // Its Start menu entry would repeat our own result.
                .filter(|a| !a.id.to_lowercase().ends_with(win_hooks::release::STUDIO))
                .filter_map(|a| {
                    let score = search::score(&query, &search::fold(&a.name))?;
                    Some((score + self.uses(a).min(50) * 4, Entry::App(a.clone())))
                })
                .collect();
            hits.extend(COMMANDS.iter().filter_map(|c| Some((c.score(&query)?, Entry::Command(*c)))));
            hits.sort_by_key(|h| std::cmp::Reverse(h.0));
            // Whole lines only; the margin is for rounding.
            let lines = ((self.area.h - 16.0) / LINE_H + 0.01) as usize;
            hits.into_iter().take(lines).map(|h| h.1).collect()
        };
        self.selected = 0;
        self.scroll = 0.0;
        self.armed = None;
        self.arrange(s);
        if self.results.iter().any(|e| matches!(e, Entry::Command(Command::Config))) {
            let own = crate::studio::path().or_else(|| std::env::current_exe().ok());
            let path = own.map(|p| p.to_string_lossy().into_owned());
            s.want_icon(OWN_ICON, path.into_iter().collect());
        }
        self.paint(s)
    }

    /// Gives each result its place.
    fn arrange(&mut self, s: &Shared) {
        let n = self.results.len();
        self.letters.clear();
        self.slots = match self.home(s) {
            None => (0..n).map(|i| Rect::new(12.0, 8.0 + i as f32 * LINE_H, W - 24.0, LINE_H)).collect(),
            Some(Home::List) => {
                let mut y = 6.0;
                let mut out = Vec::with_capacity(n);
                for e in &self.results {
                    let Entry::App(a) = e else { continue };
                    let letter = initial(&a.name);
                    if self.letters.last().is_none_or(|l| l.0 != letter) {
                        self.letters.push((letter, y));
                        y += LETTER_H;
                    }
                    out.push(Rect::new(12.0, y, W - 24.0 - INDEX_W, ROW_H));
                    y += ROW_H;
                }
                out
            }
            Some(home) => {
                let w = (W - 32.0) / COLS as f32;
                // A fixed number of rows fills the space; all of them scroll.
                let rows = ((self.area.h - 16.0) / CELL_H).round().max(1.0);
                let h = if home == Home::All { CELL_H } else { (self.area.h - 16.0) / rows };
                let at = |i: usize| Rect::new(16.0 + (i % COLS) as f32 * w, 8.0 + (i / COLS) as f32 * h, w, h);
                (0..n).map(at).collect()
            }
        };
    }

    fn furthest(&self) -> f32 {
        let end = self.slots.last().map_or(0.0, |r| r.y + r.h + 8.0);
        (end - self.area.h).max(0.0)
    }

    /// Where a result is now, inside the window.
    fn slot(&self, i: usize) -> Rect {
        let r = self.slots[i];
        Rect::new(r.x, r.y + self.area.y - self.scroll, r.w, r.h)
    }

    fn seen(&self, r: Rect) -> bool {
        r.y + r.h > self.area.y && r.y < self.area.y + self.area.h
    }

    pub fn wheel(&mut self, s: &Shared, delta: i32) -> Result<()> {
        let to = (self.scroll - delta as f32 / 120.0 * 110.0).clamp(0.0, self.furthest());
        if to != self.scroll {
            self.scroll = to;
            self.paint(s)?;
        }
        Ok(())
    }

    /// The cards, on their own layer: they change every second.
    pub fn paint_board(&mut self, s: &Shared) -> Result<()> {
        let h = widgets::height(&s.config.launcher.cards, self.rows);
        if h == 0.0 || !self.query.is_empty() {
            return self.drop_board();
        }
        if self.board.is_none() {
            let layer = s.gfx.layer(W, h, self.scale)?;
            place(&layer.visual, 0.0, HEAD * self.scale)?;
            push(&self.panel, &layer.visual)?;
            self.board = Some(layer);
        }
        let Some(layer) = &self.board else { return Ok(()) };
        s.gfx.draw(layer, |c| self.cards(s).paint(c))
    }

    fn cards<'a>(&self, s: &'a Shared) -> widgets::View<'a> {
        widgets::View { s, width: W, rows: self.rows, load: self.load, hover: self.over }
    }

    pub fn paint(&mut self, s: &Shared) -> Result<()> {
        let layer = s.gfx.layer(W, self.height, self.scale)?;
        s.gfx.draw(&layer, |c| self.draw(s, c))?;
        if let Some(old) = self.content.take() {
            self.panel.Children()?.Remove(&old.visual)?;
        }
        push(&self.panel, &layer.visual)?;
        self.content = Some(layer);
        // Back on top of what was just painted.
        self.drop_board()?;
        self.paint_board(s)?;
        self.paint_selection(s)
    }

    fn draw(&self, s: &Shared, c: &Canvas) -> Result<()> {
        let (h, text, grid) = (self.height, self.text(), self.grid(s));
        c.stroke(Rect::new(0.0, 0.0, W, h), 22.0, (1.0, 1.0, 1.0, 0.14))?;
        let font = Font { size: 21.0, semibold: false, align: Align::Left };
        let line = Rect::new(28.0, 0.0, W - 56.0, HEAD);
        if text.is_empty() {
            c.text(tr("Buscar aplicaciones", "Search apps"), line, font, DIM)?;
            c.fill(Rect::new(23.0, HEAD / 2.0 - 13.0, 2.0, 26.0), 1.0, s.accent())?;
        } else {
            c.text(&text, line, font, WHITE)?;
            let x = 29.0 + s.gfx.text_width(&text, font).min(W - 58.0);
            c.fill(Rect::new(x, HEAD / 2.0 - 13.0, 2.0, 26.0), 1.0, s.accent())?;
        }
        c.fill(Rect::new(0.0, HEAD, W, 1.0), 0.0, (1.0, 1.0, 1.0, 0.08))?;

        c.clipped(self.area, |c| {
            for (letter, y) in &self.letters {
                let r = Rect::new(26.0, self.area.y + y - self.scroll, 60.0, LETTER_H);
                if self.seen(r) {
                    c.text(&letter.to_string(), r, Font { size: 13.0, semibold: true, align: Align::Left }, s.accent())?;
                }
            }
            for (i, e) in self.results.iter().enumerate() {
                let r = self.slot(i);
                if !self.seen(r) {
                    continue;
                }
                if let Entry::App(a) = e {
                    // Only what is on screen: there can be hundreds.
                    s.want_icon(&a.id, vec![target(&a.id)]);
                }
                let (name, icon) = match e {
                    Entry::App(a) => (a.name.as_str(), s.icons.get(&a.id).and_then(|i| i.as_ref())),
                    Entry::Command(Command::Config) => {
                        (Command::Config.label(), s.icons.get(OWN_ICON).and_then(|i| i.as_ref()))
                    }
                    Entry::Command(k) => {
                        (k.confirm().filter(|_| self.armed == Some(*k)).unwrap_or(k.label()), None)
                    }
                };
                let (at, label, font) = if grid {
                    (
                        Rect::new(r.x + r.w / 2.0 - 21.0, r.y + 16.0, 42.0, 42.0),
                        Rect::new(r.x + 6.0, r.y + 66.0, r.w - 12.0, 20.0),
                        Font { size: 12.0, semibold: false, align: Align::Center },
                    )
                } else {
                    (
                        Rect::new(r.x + 14.0, r.y + (r.h - 28.0) / 2.0, 28.0, 28.0),
                        Rect::new(r.x + 56.0, r.y, r.w - 72.0, r.h),
                        Font { size: 14.5, semibold: false, align: Align::Left },
                    )
                };
                match (icon, e) {
                    (Some(bmp), _) => c.image(bmp, at),
                    (None, Entry::Command(k)) => glyph(c, k.icon(), at, 18.0, s.accent())?,
                    (None, _) => c.fill(at, 9.0, (1.0, 1.0, 1.0, 0.08))?,
                }
                c.text(name, label, font, (1.0, 1.0, 1.0, 0.88))?;
            }
            Ok(())
        })?;
        for (i, (letter, _)) in self.letters.iter().enumerate() {
            let font = Font { size: 10.0, semibold: true, align: Align::Center };
            c.text(&letter.to_string(), self.index_spot(i), font, DIM)?;
        }
        let most = self.furthest();
        if most > 0.0 && self.letters.is_empty() {
            let whole = self.area.h - 16.0;
            let part = whole * self.area.h / (self.area.h + most);
            let y = self.area.y + 8.0 + (whole - part) * self.scroll / most;
            c.fill(Rect::new(W - 8.0, y, 3.0, part), 1.5, (1.0, 1.0, 1.0, 0.25))?;
        }
        if self.results.is_empty() && !text.is_empty() {
            let r = self.area;
            let font = Font { size: 14.0, semibold: false, align: Align::Center };
            c.text(tr("Sin resultados", "No results"), r, font, DIM)?;
        }

        // With only the search box, one line is enough.
        if h > HEAD + FOOT {
            c.fill(Rect::new(0.0, h - FOOT, W, 1.0), 0.0, (1.0, 1.0, 1.0, 0.08))?;
        }
        for (i, k) in POWER.iter().enumerate() {
            let r = power_button(i, h);
            let armed = self.armed == Some(*k) && self.power == Some(i);
            if armed {
                c.fill(r, 10.0, (0.93, 0.27, 0.27, 0.95))?;
            } else if self.power == Some(i) {
                c.fill(r, 10.0, (1.0, 1.0, 1.0, 0.13))?;
            }
            let alpha = if self.power == Some(i) { 1.0 } else { 0.62 };
            glyph(c, k.icon(), r, 15.0, (1.0, 1.0, 1.0, alpha))?;
        }
        // Says what the button under the pointer does.
        let note = match self.power.map(|i| POWER[i]) {
            Some(k) => k.confirm().filter(|_| self.armed == Some(k)).unwrap_or(k.label()),
            None => tr(
                "Intro abre · Esc cierra · Ctrl+Mayús+Alt+R restaura Windows",
                "Enter opens · Esc closes · Ctrl+Shift+Alt+R restores Windows",
            ),
        };
        let bright = if self.power.is_some() { (1.0, 1.0, 1.0, 0.85) } else { DIM };
        let foot = Rect::new(28.0, h - FOOT, W - 60.0 - POWER.len() as f32 * 38.0, FOOT);
        c.text(note, foot, Font { size: 11.5, semibold: false, align: Align::Left }, bright)
    }

    /// Letter of the index at the right end.
    fn index_spot(&self, i: usize) -> Rect {
        let h = ((self.area.h - 12.0) / self.letters.len().max(1) as f32).min(18.0);
        let top = self.area.y + (self.area.h - h * self.letters.len() as f32) / 2.0;
        Rect::new(W - INDEX_W - 6.0, top + i as f32 * h, INDEX_W, h)
    }

    fn paint_selection(&self, s: &Shared) -> Result<()> {
        self.selection.Children()?.RemoveAll()?;
        if self.selected >= self.results.len() {
            return Ok(());
        }
        // Cut where the list ends.
        let r = self.slot(self.selected);
        let (top, bottom) = (r.y.max(self.area.y), (r.y + r.h).min(self.area.y + self.area.h));
        if bottom - top < 8.0 {
            return Ok(());
        }
        let r = Rect::new(r.x, top, r.w, bottom - top);
        let pill = s.gfx.layer(r.w, r.h, self.scale)?;
        s.gfx.draw(&pill, |c| {
            let r = Rect::new(2.0, 2.0, r.w - 4.0, r.h - 4.0);
            c.fill(r, 12.0, (1.0, 1.0, 1.0, 0.10))
        })?;
        place(&pill.visual, r.x * self.scale, r.y * self.scale)?;
        push(&self.selection, &pill.visual)
    }

    fn select(&mut self, s: &Shared, i: usize) -> Result<()> {
        if i < self.results.len() && i != self.selected {
            self.selected = i;
            let r = self.slots[i];
            let to = self.scroll.clamp(r.y + r.h + 6.0 - self.area.h, (r.y - 6.0).max(r.y + r.h + 6.0 - self.area.h)).clamp(0.0, self.furthest());
            if to != self.scroll {
                self.scroll = to;
                self.armed = None;
                return self.paint(s);
            }
            // Moving away takes back the first press.
            if self.armed.take().is_some() {
                return self.paint(s);
            }
            self.paint_selection(s)?;
        }
        Ok(())
    }

    /// Returns a command for the app to run, if one was chosen.
    pub fn key(&mut self, s: &Shared, vk: u16) -> Result<Option<Command>> {
        let i = self.selected;
        let grid = self.grid(s);
        let step = if grid { COLS } else { 1 };
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => self.hide(s)?,
            VK_RETURN => return self.run(s, i),
            VK_DOWN => self.select(s, i + step)?,
            VK_UP => self.select(s, i.saturating_sub(step))?,
            VK_TAB => self.select(s, i + 1)?,
            VK_RIGHT if grid => self.select(s, i + 1)?,
            VK_LEFT if grid => self.select(s, i.saturating_sub(1))?,
            _ => {}
        }
        Ok(None)
    }

    pub fn char(&mut self, s: &Shared, c: u16) -> Result<()> {
        match c {
            8 => {
                // Remove a whole character, including both surrogate halves.
                if self.query.pop().is_some_and(|u| (0xDC00..0xE000).contains(&u)) {
                    self.query.pop();
                }
            }
            32.. if c != 127 && self.query.len() < 100 => self.query.push(c),
            _ => return Ok(()),
        }
        self.search(s)
    }

    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        self.area.contains(x, y).then(|| (0..self.results.len()).find(|i| self.slot(*i).contains(x, y))).flatten()
    }

    pub fn mouse(&mut self, s: &Shared, x: i32, y: i32) -> Result<()> {
        let moved = self.mouse.is_some_and(|m| m != (x, y));
        self.mouse = Some((x, y));
        let power = self.power_at(x, y);
        if power != self.power {
            self.power = power;
            self.armed = None;
            self.paint(s)?;
        }
        let at = (x as f32 / self.scale, y as f32 / self.scale - HEAD);
        let over = self.board.as_ref().map(|_| at).filter(|p| p.1 >= 0.0 && p.1 < self.area.y - HEAD);
        if over != self.over {
            self.over = over;
            self.paint_board(s)?;
        }
        match self.hit(x, y) {
            // Half-hidden rows wait for the wheel instead of making the list jump.
            Some(i) if moved && !self.whole(i) => Ok(()),
            Some(i) if moved => self.select(s, i),
            _ => Ok(()),
        }
    }

    fn whole(&self, i: usize) -> bool {
        let r = self.slot(i);
        r.y >= self.area.y && r.y + r.h <= self.area.y + self.area.h + 0.5
    }

    fn power_at(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        (0..POWER.len()).find(|i| power_button(*i, self.height).contains(x, y))
    }

    /// True once it may go ahead: the serious ones need a second press.
    fn agreed(&mut self, s: &Shared, c: Command) -> Result<bool> {
        if c.confirm().is_some() && self.armed != Some(c) {
            self.armed = Some(c);
            self.paint(s)?;
            return Ok(false);
        }
        Ok(true)
    }

    pub fn click(&mut self, s: &Shared, x: i32, y: i32) -> Result<Option<Command>> {
        if let Some(i) = self.power_at(x, y) {
            self.power = Some(i);
            if !self.agreed(s, POWER[i])? {
                return Ok(None);
            }
            self.chose = true;
            self.hide(s)?;
            return Ok(Some(POWER[i]));
        }
        let (fx, fy) = (x as f32 / self.scale, y as f32 / self.scale);
        if self.board.is_some() && fy < self.area.y {
            let chosen = self.cards(s).click(fx, fy - HEAD);
            // Music and looks are often changed more than once.
            if chosen.is_some_and(|c| !matches!(c, Command::Song(_) | Command::Theme(_))) {
                self.chose = true;
                self.hide(s)?;
            }
            return Ok(chosen);
        }
        if let Some(i) = (0..self.letters.len()).find(|i| self.index_spot(*i).contains(fx, fy)) {
            self.scroll = self.letters[i].1.min(self.furthest());
            self.paint(s)?;
            return Ok(None);
        }
        match self.hit(x, y) {
            Some(i) => self.run(s, i),
            None => Ok(None),
        }
    }

    fn run(&mut self, s: &Shared, i: usize) -> Result<Option<Command>> {
        let Some(entry) = self.results.get(i).cloned() else { return Ok(None) };
        if let Entry::Command(c) = entry {
            if !self.agreed(s, c)? {
                return Ok(None);
            }
        }
        self.chose = true;
        self.hide(s)?;
        match entry {
            Entry::Command(c) => Ok(Some(c)),
            Entry::App(a) => {
                *self.usage.count.entry(a.id.clone()).or_default() += 1;
                if let Ok(text) = toml::to_string(&self.usage) {
                    let _ = files::write_atomic(&usage_path(), &text);
                }
                open(target(&a.id));
                Ok(None)
            }
        }
    }
}

/// The entry of a pinned app in the list of all of them.
fn listed<'a>(p: &Pin, apps: &'a [App]) -> Option<&'a App> {
    let id = p.target.strip_prefix(APPS_FOLDER).unwrap_or(&p.key).to_lowercase();
    let file = id.rsplit('\\').next().unwrap_or_default();
    let tail = format!("\\{file}");
    let same = |a: &&App| a.id.eq_ignore_ascii_case(&id);
    apps.iter().find(same).or_else(|| {
        // Explorer goes by another name there.
        apps.iter().find(|a| match file {
            "explorer.exe" => a.id == "Microsoft.Windows.Explorer",
            _ => file.ends_with(".exe") && a.id.to_lowercase().ends_with(&tail),
        })
    })
}

/// What to open for an app of the list.
fn target(id: &str) -> String {
    id.strip_prefix(FILE).map_or_else(|| format!("{APPS_FOLDER}{id}"), str::to_string)
}

/// Letter an app goes under; `#` for numbers and symbols.
fn initial(name: &str) -> char {
    let first = search::fold(name.trim()).chars().next().unwrap_or('#');
    if first.is_alphabetic() { first.to_uppercase().next().unwrap_or(first) } else { '#' }
}

fn power_button(i: usize, h: f32) -> Rect {
    let x = W - 18.0 - (POWER.len() - i) as f32 * 38.0 + 6.0;
    Rect::new(x, h - FOOT + (FOOT - POWER_SIZE) / 2.0, POWER_SIZE, POWER_SIZE)
}

fn usage_path() -> std::path::PathBuf {
    files::home().join("usage.toml")
}

fn steady_pin(p: &Pin, apps: &[App]) -> Pin {
    if let Some(family) = versions::store_family(&p.key) {
        let family = format!("{family}!");
        let all: Vec<&App> = apps.iter().filter(|a| a.id.starts_with(&family)).collect();
        // A package can have several programs.
        let one = all.iter().find(|a| a.name == p.name).or(all.first().filter(|_| all.len() == 1));
        if let Some(a) = one {
            return Pin { name: p.name.clone(), key: a.id.clone(), target: format!("{APPS_FOLDER}{}", a.id) };
        }
    }
    Pin { name: p.name.clone(), key: versions::steady(&p.key), target: versions::steady(&p.target) }
}

fn is_noise(name: &str) -> bool {
    let n = search::fold(name);
    ["uninstall", "desinstalar", "readme", "release notes", "website"].iter().any(|w| n.contains(w))
}

/// Starting a program can block for seconds, so it gets its own thread.
pub fn open(target: String) {
    open_with(target, String::new(), None);
}

pub fn open_with(target: String, args: String, folder: Option<std::path::PathBuf>) {
    std::thread::spawn(move || unsafe {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let target = versions::current(&target);
        let folder = folder.map(|f| HSTRING::from(f.as_path())).unwrap_or_default();
        let r = ShellExecuteW(None, None, &HSTRING::from(&target), &HSTRING::from(&args), &folder, SW_SHOWNORMAL);
        if r.0 as isize <= 32 {
            crate::log::write(&format!("could not open {target}: {}", r.0 as isize));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_stop_depending_on_the_version() {
        let app = |name: &str, id: &str| App { name: name.into(), id: id.into() };
        let pin = |name: &str, path: &str| Pin { name: name.into(), key: path.into(), target: path.into() };
        let apps = [app("Claude", "Claude_abc!Claude"), app("One", "Two_abc!One"), app("Two", "Two_abc!Two")];
        let store = |folder: &str| format!(r"C:\Program Files\WindowsApps\{folder}\app\x.exe");
        let claude = steady_pin(&pin("Claude", &store("Claude_1.2.3.4_x64__abc")), &apps);
        assert_eq!((claude.key.as_str(), claude.target.as_str()), ("Claude_abc!Claude", "shell:AppsFolder\\Claude_abc!Claude"));
        assert_eq!(steady_pin(&pin("Two", &store("Two_1.0.0.0_x64__abc")), &apps).key, "Two_abc!Two");
        // Not sure which one, or not installed: better left alone.
        for (name, folder) in [("Other", "Two_1.0.0.0_x64__abc"), ("Gone", "Gone_1.0.0.0_x64__abc")] {
            let p = pin(name, &store(folder));
            assert_eq!(steady_pin(&p, &apps), p);
        }
        assert_eq!(steady_pin(&pin("G", r"C:\G\app-4.0.1\G.exe"), &apps).target, r"C:\G\app-*\G.exe");
        assert_eq!(steady_pin(&claude, &apps), claude);
    }

    #[test]
    fn pins_are_found_among_all_the_apps() {
        let app = |id: &str| App { name: id.into(), id: id.into() };
        let apps = [app("Microsoft.Windows.Explorer"), app(r"{6D80}\Yap\yapfast.exe"), app("Claude_abc!Claude")];
        let pin = |key: &str, target: &str| Pin { name: "x".into(), key: key.into(), target: target.into() };
        let id = |p: Pin| listed(&p, &apps).map(|a| a.id.as_str());
        assert_eq!(id(pin(r"C:\Windows\explorer.exe", r"C:\Windows\explorer.exe")), Some("Microsoft.Windows.Explorer"));
        assert_eq!(id(pin(r"C:\a\Yapfast.exe", r"C:\a\Yapfast.exe")), Some(r"{6D80}\Yap\yapfast.exe"));
        assert_eq!(id(pin("k", r"shell:AppsFolder\Claude_abc!Claude")), Some("Claude_abc!Claude"));
        assert_eq!(id(pin(r"C:\a\other.exe", r"C:\a\other.exe")), None);
    }

    #[test]
    fn letters_and_targets() {
        assert_eq!(["Ábaco", "7-Zip", " brave", "", "Ñu"].map(initial), ['A', '#', 'B', '#', 'N']);
        assert_eq!(target("a!b"), "shell:AppsFolder\\a!b");
        assert_eq!(target(r"file:C:\x.exe"), r"C:\x.exe");
    }

    #[test]
    fn typing_onyx_opens_it_instead_of_turning_it_off() {
        let best = |q: &str| {
            let hits = COMMANDS.iter().filter_map(|c| Some((c.score(q)?, *c)));
            hits.max_by_key(|h| h.0).map(|h| h.1)
        };
        for q in ["o", "ony", "onyx", "configurar", "ajustes de onyx", "customize"] {
            assert_eq!(best(q), Some(Command::Config), "{q}");
        }
        assert_eq!(best("desactivar"), best("restaurar"));
        for (q, c) in [("apagar", Command::Shutdown), ("reiniciar", Command::Restart), ("suspender", Command::Sleep)] {
            assert_eq!(best(q), Some(c), "{q}");
        }
        // Whatever closes everything asks first.
        assert!([Command::Shutdown, Command::Restart, Command::SignOut].iter().all(|c| c.confirm().is_some()));
        assert_eq!(best("zzz"), None);
    }
}