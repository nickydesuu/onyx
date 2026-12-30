//! Centred launcher opened by the Windows key.

use crate::{app::Shared, win, win::tr};
use serde::{Deserialize, Serialize};
use shell_core::{config::Speed, files, search};
use shell_ui::{
    icons::{App, Request, APPS_FOLDER},
    place, push, resize, set_scale, Align, ContainerVisual, Font, Layer, Rect, Scene,
};
use std::collections::HashMap;
use win_hooks::{apps, monitors};
use windows::{
    core::{w, Result, HSTRING},
    Win32::{
        Foundation::{HWND, RECT},
        UI::{
            Input::KeyboardAndMouse::*,
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                SetTimer, SW_SHOWNORMAL, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            },
        },
    },
};

pub const TIMER_CLOSED: usize = 1;

const W: f32 = 640.0;
const H: f32 = 470.0;
/// Key of the program's own icon.
const OWN_ICON: &str = "onyx";
const STUDIO: &str = "onyx-studio.exe";
const HEAD: f32 = 68.0;
const FOOT: f32 = 40.0;
const COLS: usize = 6;
const ROWS: usize = 3;
const LINES: usize = 7;
const WHITE: (f32, f32, f32, f32) = (1.0, 1.0, 1.0, 0.95);
const DIM: (f32, f32, f32, f32) = (1.0, 1.0, 1.0, 0.45);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Command {
    Restore,
    Reload,
    Config,
    Lock,
    Speed(Speed),
}

const COMMANDS: [Command; 8] = [
    Command::Restore,
    Command::Reload,
    Command::Config,
    Command::Lock,
    Command::Speed(Speed::Slow),
    Command::Speed(Speed::Normal),
    Command::Speed(Speed::Fast),
    Command::Speed(Speed::Off),
];

impl Command {
    fn label(self) -> &'static str {
        match self {
            Self::Restore => tr("Desactivar Onyx (restaurar Windows)", "Turn off Onyx (restore Windows)"),
            Self::Reload => tr("Recargar ajustes de la barra", "Reload bar settings"),
            Self::Config => "Onyx",
            Self::Lock => tr("Bloquear el equipo", "Lock this PC"),
            Self::Speed(Speed::Slow) => tr("Animaciones: lentas", "Animations: slow"),
            Self::Speed(Speed::Normal) => tr("Animaciones: normales", "Animations: normal"),
            Self::Speed(Speed::Fast) => tr("Animaciones: rápidas", "Animations: fast"),
            Self::Speed(Speed::Off) => tr("Animaciones: ninguna", "Animations: off"),
        }
    }
}

impl Command {
    /// Other words that find it.
    fn also(self) -> &'static [&'static str] {
        match self {
            Self::Config => &["Configurar la barra", "Ajustes de Onyx", "Customize the bar", "Onyx settings"],
            _ => &[],
        }
    }

    /// How well it fits what was typed. Commands need a clear match.
    fn score(self, query: &str) -> Option<u32> {
        let names = std::iter::once(self.label()).chain(self.also().iter().copied());
        names.filter_map(|n| search::score(query, &search::fold(n))).max().filter(|s| *s >= 2000)
    }
}

/// The studio, next to this program.
pub fn studio() -> Option<std::path::PathBuf> {
    std::env::current_exe().ok().map(|p| p.with_file_name(STUDIO)).filter(|p| p.exists())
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
    selected: usize,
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
            selected: 0,
            open: false,
            monitor: Default::default(),
            chose: false,
            scale: 0.0,
            mouse: None,
        })
    }

    pub fn show(&mut self, s: &Shared) -> Result<()> {
        let Some(m) = monitors::under_cursor() else { return Ok(()) };
        if self.scale != m.scale {
            self.scale = m.scale;
            self.paint_background(s)?;
        }
        let (w, h) = ((W * m.scale) as i32, (H * m.scale) as i32);
        let left = m.rect.left + (m.rect.right - m.rect.left - w) / 2;
        let top = m.rect.top + (m.rect.bottom - m.rect.top - h) / 2;
        win::set_rect(self.hwnd, RECT { left, top, right: left + w, bottom: top + h });

        self.open = true;
        self.monitor = m.handle;
        self.chose = false;
        self.query.clear();
        self.mouse = None;
        self.search(s)?;
        // Newly installed apps show up without a restart.
        s.loader.request(Request::Apps);

        set_scale(&self.panel, 0.95)?;
        win::show(self.hwnd, true);
        win::set_topmost(self.hwnd, true);
        apps::activate(self.hwnd);
        s.gfx.fade(&self.panel, 1.0, 110)?;
        s.gfx.spring_scale(&self.panel, 1.0)
    }

    /// The theme changed: repaint everything next time it opens.
    pub fn invalidate(&mut self) {
        self.scale = 0.0;
    }

    /// Start menu entry of a program, if it has one.
    pub fn find(&self, exe: &str) -> Option<String> {
        let tail = format!("\\{}", exe.rsplit('\\').next()?.to_lowercase());
        self.apps.iter().find(|a| a.id.to_lowercase().ends_with(&tail)).map(|a| format!("{APPS_FOLDER}{}", a.id))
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
        let target = known.map_or(exe.to_string(), |a| format!("{APPS_FOLDER}{}", a.id));
        (name, target)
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
            resize(sheet, W * k, H * k)?;
            push(&self.background, sheet)?;
        }
        s.gfx.round_clip(&self.background, W * k, H * k, 22.0 * k)?;
        shell_ui::center(&self.panel, W * k / 2.0, H * k / 2.0)
    }

    fn text(&self) -> String {
        String::from_utf16_lossy(&self.query)
    }

    fn grid(&self) -> bool {
        self.query.is_empty()
    }

    fn search(&mut self, s: &Shared) -> Result<()> {
        let query = search::fold(self.text().trim());
        let uses = |a: &App| self.usage.count.get(&a.id).copied().unwrap_or(0);
        self.results = if self.grid() {
            let mut list: Vec<&App> = self.apps.iter().filter(|a| !is_noise(&a.name)).collect();
            list.sort_by_key(|a| std::cmp::Reverse(uses(a)));
            list.into_iter().take(COLS * ROWS).cloned().map(Entry::App).collect()
        } else {
            let mut hits: Vec<(u32, Entry)> = self
                .apps
                .iter()
                // Its Start menu entry would repeat our own result.
                .filter(|a| !a.id.to_lowercase().ends_with(STUDIO))
                .filter_map(|a| {
                    let score = search::score(&query, &search::fold(&a.name))?;
                    Some((score + uses(a).min(50) * 4, Entry::App(a.clone())))
                })
                .collect();
            hits.extend(COMMANDS.iter().filter_map(|c| Some((c.score(&query)?, Entry::Command(*c)))));
            hits.sort_by_key(|h| std::cmp::Reverse(h.0));
            hits.into_iter().take(LINES).map(|h| h.1).collect()
        };
        self.selected = 0;
        for e in &self.results {
            match e {
                Entry::App(a) => s.want_icon(&a.id, vec![format!("{APPS_FOLDER}{}", a.id)]),
                Entry::Command(Command::Config) => {
                    let path = studio().map(|p| p.to_string_lossy().into_owned());
                    s.want_icon(OWN_ICON, path.into_iter().collect());
                }
                Entry::Command(_) => {}
            }
        }
        self.paint(s)
    }

    fn slot(&self, i: usize) -> Rect {
        if self.grid() {
            let (w, h) = ((W - 32.0) / COLS as f32, (H - HEAD - FOOT - 16.0) / ROWS as f32);
            Rect::new(16.0 + (i % COLS) as f32 * w, HEAD + 8.0 + (i / COLS) as f32 * h, w, h)
        } else {
            let h = (H - HEAD - FOOT - 16.0) / LINES as f32;
            Rect::new(12.0, HEAD + 8.0 + i as f32 * h, W - 24.0, h)
        }
    }

    pub fn paint(&mut self, s: &Shared) -> Result<()> {
        let layer = s.gfx.layer(W, H, self.scale)?;
        let text = self.text();
        s.gfx.draw(&layer, |c| {
            c.stroke(Rect::new(0.0, 0.0, W, H), 22.0, (1.0, 1.0, 1.0, 0.14))?;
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

            for (i, e) in self.results.iter().enumerate() {
                let r = self.slot(i);
                let (name, icon) = match e {
                    Entry::App(a) => (a.name.as_str(), s.icons.get(&a.id).and_then(|i| i.as_ref())),
                    Entry::Command(Command::Config) => {
                        (Command::Config.label(), s.icons.get(OWN_ICON).and_then(|i| i.as_ref()))
                    }
                    Entry::Command(k) => (k.label(), None),
                };
                let (at, label, font) = if self.grid() {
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
                    (None, Entry::Command(_)) => {
                        c.stroke(Rect::new(at.x + 4.0, at.y + 4.0, at.w - 8.0, at.h - 8.0), 6.0, s.accent())?
                    }
                    (None, _) => c.fill(at, 9.0, (1.0, 1.0, 1.0, 0.08))?,
                }
                c.text(name, label, font, (1.0, 1.0, 1.0, 0.88))?;
            }
            if self.results.is_empty() && !text.is_empty() {
                let r = Rect::new(0.0, HEAD, W, H - HEAD - FOOT);
                let font = Font { size: 14.0, semibold: false, align: Align::Center };
                c.text(tr("Sin resultados", "No results"), r, font, DIM)?;
            }

            let foot = Rect::new(28.0, H - FOOT, W - 56.0, FOOT - 6.0);
            let small = |align| Font { size: 11.5, semibold: false, align };
            c.text(tr("Intro abre · Esc cierra", "Enter opens · Esc closes"), foot, small(Align::Left), DIM)?;
            let panic = tr("Ctrl+Mayús+Alt+R restaura Windows", "Ctrl+Shift+Alt+R restores Windows");
            c.text(panic, foot, small(Align::Right), DIM)
        })?;
        if let Some(old) = self.content.take() {
            self.panel.Children()?.Remove(&old.visual)?;
        }
        push(&self.panel, &layer.visual)?;
        self.content = Some(layer);
        self.paint_selection(s)
    }

    fn paint_selection(&self, s: &Shared) -> Result<()> {
        self.selection.Children()?.RemoveAll()?;
        if self.selected >= self.results.len() {
            return Ok(());
        }
        let r = self.slot(self.selected);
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
            self.paint_selection(s)?;
        }
        Ok(())
    }

    /// Returns a command for the app to run, if one was chosen.
    pub fn key(&mut self, s: &Shared, vk: u16) -> Result<Option<Command>> {
        let i = self.selected;
        let step = if self.grid() { COLS } else { 1 };
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => self.hide(s)?,
            VK_RETURN => return self.run(s, i),
            VK_DOWN => self.select(s, i + step)?,
            VK_UP => self.select(s, i.saturating_sub(step))?,
            VK_TAB => self.select(s, i + 1)?,
            VK_RIGHT if self.grid() => self.select(s, i + 1)?,
            VK_LEFT if self.grid() => self.select(s, i.saturating_sub(1))?,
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
        (0..self.results.len()).find(|i| self.slot(*i).contains(x, y))
    }

    pub fn mouse(&mut self, s: &Shared, x: i32, y: i32) -> Result<()> {
        let moved = self.mouse.is_some_and(|m| m != (x, y));
        self.mouse = Some((x, y));
        match self.hit(x, y) {
            Some(i) if moved => self.select(s, i),
            _ => Ok(()),
        }
    }

    pub fn click(&mut self, s: &Shared, x: i32, y: i32) -> Result<Option<Command>> {
        match self.hit(x, y) {
            Some(i) => self.run(s, i),
            None => Ok(None),
        }
    }

    fn run(&mut self, s: &Shared, i: usize) -> Result<Option<Command>> {
        let Some(entry) = self.results.get(i).cloned() else { return Ok(None) };
        self.chose = true;
        self.hide(s)?;
        match entry {
            Entry::Command(c) => Ok(Some(c)),
            Entry::App(a) => {
                *self.usage.count.entry(a.id.clone()).or_default() += 1;
                if let Ok(text) = toml::to_string(&self.usage) {
                    let _ = files::write_atomic(&usage_path(), &text);
                }
                open(format!("{APPS_FOLDER}{}", a.id));
                Ok(None)
            }
        }
    }
}

fn usage_path() -> std::path::PathBuf {
    files::home().join("usage.toml")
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
    fn typing_onyx_opens_it_instead_of_turning_it_off() {
        let best = |q: &str| {
            let hits = COMMANDS.iter().filter_map(|c| Some((c.score(q)?, *c)));
            hits.max_by_key(|h| h.0).map(|h| h.1)
        };
        for q in ["o", "ony", "onyx", "configurar", "ajustes de onyx", "customize"] {
            assert_eq!(best(q), Some(Command::Config), "{q}");
        }
        assert_eq!(best("desactivar"), best("restaurar"));
        assert_eq!(best("zzz"), None);
    }
}