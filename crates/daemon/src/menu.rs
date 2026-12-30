//! Right-click menu for the desktop, with one level of submenus.

use crate::{app::Shared, launcher::Command, status::glyph, win, win::tr};
use shell_core::config::{MenuCommand, Pin};
use shell_ui::{place, push, resize, set_scale, Align, ContainerVisual, Font, Layer, Rect, Scene};
use win_hooks::{apps, desktop, monitors};
use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::{HWND, POINT, RECT},
        UI::{
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::{
                SetTimer, WINDOW_EX_STYLE, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
                WS_EX_TOPMOST,
            },
        },
    },
};

const ROW: f32 = 32.0;
const LINE: f32 = 9.0;
const PAD: f32 = 6.0;
const RADIUS: f32 = 13.0;
const LABEL_X: f32 = 42.0;
const FONT: Font = Font { size: 13.0, semibold: false, align: Align::Left };

#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    NewFolder,
    NewText,
    Paste,
    Terminal,
    Refresh,
    ToggleIcons,
    Display,
    Wallpaper,
    ToggleAutoHide,
    ToggleGlass,
    Studio,
    Run(MenuCommand),
    NativeMenu,
    // On the bar
    Focus(HWND),
    Launch(String),
    Close(Vec<HWND>),
    End(Vec<HWND>),
    Pin(Pin),
    Unpin(String),
    TaskManager,
    RestoreWindows,
    Power(Command),
    // On a background program
    TrayOpen(u64),
    TrayShow(String, bool),
    TrayOptions(u64),
    EndProcess(u32),
}

/// A background program, as its menu needs it.
pub struct TrayInfo {
    pub id: u64,
    pub name: String,
    pub exe: String,
    pub on_bar: bool,
    /// `None` for parts of Windows, which must not be ended.
    pub process: Option<u32>,
}

/// An app of the bar, as its menu needs it.
pub struct AppInfo {
    pub pin: Pin,
    pub pinned: bool,
    pub windows: Vec<HWND>,
}

enum Kind {
    Line,
    Do(Action),
    Sub(Vec<Entry>),
}

struct Entry {
    icon: char,
    label: String,
    checked: bool,
    enabled: bool,
    kind: Kind,
}

impl Entry {
    fn new(icon: char, label: impl Into<String>, action: Action) -> Self {
        Self { icon, label: label.into(), checked: false, enabled: true, kind: Kind::Do(action) }
    }
    fn sub(icon: char, label: &str, items: Vec<Entry>) -> Self {
        Self { icon, label: label.into(), checked: false, enabled: true, kind: Kind::Sub(items) }
    }
    fn line() -> Self {
        Self { icon: ' ', label: String::new(), checked: false, enabled: false, kind: Kind::Line }
    }
    fn checked(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }
    fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
    fn height(&self) -> f32 {
        if matches!(self.kind, Kind::Line) { LINE } else { ROW }
    }
}

/// One floating panel.
struct Panel {
    hwnd: HWND,
    _scene: Scene,
    root: ContainerVisual,
    background: ContainerVisual,
    pill: ContainerVisual,
    content: Option<Layer>,
    size: (f32, f32),
    rect: RECT,
    selected: Option<usize>,
}

impl Panel {
    fn new(s: &Shared, title: PCWSTR, extra: WINDOW_EX_STYLE) -> Result<Self> {
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | extra;
        let hwnd = win::create(title, ex, RECT { left: 0, top: 0, right: 1, bottom: 1 })?;
        let scene = s.gfx.scene(hwnd)?;
        let (root, background, pill) = (s.gfx.container()?, s.gfx.container()?, s.gfx.container()?);
        push(&scene.root, &root)?;
        push(&root, &background)?;
        push(&root, &pill)?;
        root.SetOpacity(0.0)?;
        Ok(Self {
            hwnd,
            _scene: scene,
            root,
            background,
            pill,
            content: None,
            size: (0.0, 0.0),
            rect: RECT::default(),
            selected: None,
        })
    }

    fn measure(s: &Shared, items: &[Entry]) -> (f32, f32) {
        let text = items.iter().map(|e| s.gfx.text_width(&e.label, FONT)).fold(0.0, f32::max);
        let height: f32 = items.iter().map(Entry::height).sum();
        ((text + LABEL_X + 44.0).clamp(210.0, 360.0).ceil(), height + PAD * 2.0)
    }

    fn row(items: &[Entry], i: usize) -> Rect {
        let y: f32 = items[..i].iter().map(Entry::height).sum();
        Rect::new(PAD, PAD + y, 0.0, items[i].height())
    }

    fn hit(&self, items: &[Entry], x: f32, y: f32) -> Option<usize> {
        if x < 0.0 || x >= self.size.0 {
            return None;
        }
        (0..items.len()).find(|i| {
            let r = Self::row(items, *i);
            y >= r.y && y < r.y + r.h && !matches!(items[*i].kind, Kind::Line)
        })
    }

    fn show(&mut self, s: &Shared, items: &[Entry], size: (f32, f32), left: i32, top: i32, k: f32) -> Result<()> {
        let (w, h) = ((size.0 * k) as i32, (size.1 * k) as i32);
        self.size = size;
        self.rect = RECT { left, top, right: left + w, bottom: top + h };
        self.selected = None;
        win::set_rect(self.hwnd, self.rect);

        let theme = &s.config.theme;
        self.background.Children()?.RemoveAll()?;
        self.pill.Children()?.RemoveAll()?;
        let mut sheets = Vec::new();
        if theme.glass {
            sheets.push(s.gfx.glass()?);
        }
        sheets.push(s.gfx.solid((0.0, 0.0, 0.0, if theme.glass { theme.tint.max(0.5) } else { 1.0 }))?);
        for sheet in &sheets {
            resize(sheet, w as f32, h as f32)?;
            push(&self.background, sheet)?;
        }
        s.gfx.round_clip(&self.background, w as f32, h as f32, RADIUS * k)?;

        let layer = s.gfx.layer(size.0, size.1, k)?;
        s.gfx.draw(&layer, |c| {
            c.stroke(Rect::new(0.0, 0.0, size.0, size.1), RADIUS, (1.0, 1.0, 1.0, 0.15))?;
            for (i, e) in items.iter().enumerate() {
                let r = Self::row(items, i);
                if matches!(e.kind, Kind::Line) {
                    c.fill(Rect::new(12.0, r.y + LINE / 2.0, size.0 - 24.0, 1.0), 0.0, (1.0, 1.0, 1.0, 0.10))?;
                    continue;
                }
                let alpha = if e.enabled { 0.93 } else { 0.32 };
                let white = (1.0, 1.0, 1.0, alpha);
                glyph(c, e.icon, Rect::new(12.0, r.y, 20.0, r.h), 15.0, (1.0, 1.0, 1.0, alpha * 0.85))?;
                c.text(&e.label, Rect::new(LABEL_X, r.y, size.0 - LABEL_X - 34.0, r.h), FONT, white)?;
                let end = Rect::new(size.0 - 32.0, r.y, 20.0, r.h);
                if e.checked {
                    glyph(c, '\u{E73E}', end, 12.0, s.accent())?;
                } else if matches!(e.kind, Kind::Sub(_)) {
                    glyph(c, '\u{E76C}', end, 10.0, (1.0, 1.0, 1.0, 0.5))?;
                }
            }
            Ok(())
        })?;
        if let Some(old) = self.content.take() {
            self.root.Children()?.Remove(&old.visual)?;
        }
        push(&self.root, &layer.visual)?;
        self.content = Some(layer);

        shell_ui::center(&self.root, 0.0, 0.0)?;
        set_scale(&self.root, 0.96)?;
        win::show(self.hwnd, true);
        win::set_topmost(self.hwnd, true);
        s.gfx.fade(&self.root, 1.0, 70)?;
        s.gfx.spring_scale(&self.root, 1.0)
    }

    fn hide(&mut self, s: &Shared) -> Result<()> {
        self.selected = None;
        s.gfx.fade(&self.root, 0.0, 70)?;
        unsafe { SetTimer(Some(self.hwnd), 1, s.gfx.after(90), None) };
        Ok(())
    }

    fn select(&mut self, s: &Shared, items: &[Entry], to: Option<usize>, k: f32) -> Result<()> {
        if to == self.selected {
            return Ok(());
        }
        self.selected = to;
        self.pill.Children()?.RemoveAll()?;
        let Some(i) = to.filter(|i| items[*i].enabled) else { return Ok(()) };
        let r = Self::row(items, i);
        let pill = s.gfx.layer(self.size.0 - PAD * 2.0, r.h, k)?;
        s.gfx.draw(&pill, |c| {
            c.fill(Rect::new(0.0, 0.0, self.size.0 - PAD * 2.0, r.h), 8.0, (1.0, 1.0, 1.0, 0.12))
        })?;
        place(&pill.visual, r.x * k, r.y * k)?;
        push(&self.pill, &pill.visual)
    }
}

pub struct Menu {
    main: Panel,
    child: Panel,
    items: Vec<Entry>,
    /// Entry of the main panel whose submenu is showing.
    expanded: Option<usize>,
    /// Arrow keys act on the submenu.
    in_child: bool,
    pub open: bool,
    /// Where the click was, for the actions that need it.
    pub at: POINT,
    monitor: RECT,
    scale: f32,
}

impl Menu {
    pub fn new(s: &Shared) -> Result<Self> {
        Ok(Self {
            main: Panel::new(s, w!("Onyx menu"), WINDOW_EX_STYLE(0))?,
            // Never takes the focus, which would close the main panel.
            child: Panel::new(s, w!("Onyx submenu"), WS_EX_NOACTIVATE)?,
            items: Vec::new(),
            expanded: None,
            in_child: false,
            open: false,
            at: POINT::default(),
            monitor: RECT::default(),
            scale: 1.0,
        })
    }

    pub fn main_window(&self) -> HWND {
        self.main.hwnd
    }

    pub fn owns(&self, h: HWND) -> bool {
        h == self.main.hwnd || h == self.child.hwnd
    }

    /// Menu of the desktop background.
    pub fn show_desktop(&mut self, s: &Shared, at: POINT) -> Result<()> {
        match monitors::at(at) {
            Some(m) => self.show(s, at, entries(s, &m), None),
            None => Ok(()),
        }
    }

    /// Menu of an app of the bar, or of the bar itself.
    pub fn show_bar(&mut self, s: &Shared, x: i32, bar_top: i32, app: Option<AppInfo>) -> Result<()> {
        let items = app.map_or_else(bar_entries, app_entries);
        self.show(s, POINT { x, y: bar_top }, items, Some(bar_top))
    }

    /// Menu of a background program, above the bar or at the pointer.
    pub fn show_tray(&mut self, s: &Shared, at: POINT, bar_top: Option<i32>, icon: TrayInfo) -> Result<()> {
        self.show(s, at, tray_entries(icon), bar_top)
    }

    /// Opens at the pointer, or centred above `above`.
    fn show(&mut self, s: &Shared, at: POINT, items: Vec<Entry>, above: Option<i32>) -> Result<()> {
        let Some(m) = monitors::at(at) else { return Ok(()) };
        self.at = at;
        self.monitor = m.rect;
        self.scale = m.scale;
        self.expanded = None;
        self.in_child = false;
        self.items = items;
        self.child.hide(s)?;
        let size = Panel::measure(s, &self.items);
        let (w, h) = ((size.0 * m.scale) as i32, (size.1 * m.scale) as i32);
        // Opens towards the side with room, like every Windows menu.
        let gap = (8.0 * m.scale) as i32;
        let (left, top) = match above {
            Some(y) => ((at.x - w / 2).min(m.rect.right - w - gap).max(m.rect.left + gap), y - gap - h),
            None => (
                if at.x + w > m.rect.right { at.x - w } else { at.x },
                if at.y + h > m.rect.bottom { at.y - h } else { at.y },
            ),
        };
        self.main.show(s, &self.items, size, left.max(m.rect.left), top.max(m.rect.top), m.scale)?;
        self.open = true;
        apps::activate(self.main.hwnd);
        Ok(())
    }

    pub fn hide(&mut self, s: &Shared) -> Result<()> {
        if self.open {
            self.open = false;
            self.expanded = None;
            self.child.hide(s)?;
            self.main.hide(s)?;
        }
        Ok(())
    }

    /// The fade finished.
    pub fn timer(&self, hwnd: HWND) {
        if !self.open || (hwnd == self.child.hwnd && self.expanded.is_none()) {
            win::show(hwnd, false);
        }
    }

    fn sub(&self) -> &[Entry] {
        match self.expanded.map(|i| &self.items[i].kind) {
            Some(Kind::Sub(list)) => list,
            _ => &[],
        }
    }

    fn expand(&mut self, s: &Shared, to: Option<usize>) -> Result<()> {
        let to = to.filter(|i| matches!(self.items[*i].kind, Kind::Sub(_)));
        if to == self.expanded {
            return Ok(());
        }
        self.expanded = to;
        self.in_child = false;
        let Some(i) = to else { return self.child.hide(s) };
        let Kind::Sub(list) = &self.items[i].kind else { return Ok(()) };
        let k = self.scale;
        let size = Panel::measure(s, list);
        let (w, h) = ((size.0 * k) as i32, (size.1 * k) as i32);
        let overlap = (4.0 * k) as i32;
        let mut left = self.main.rect.right - overlap;
        if left + w > self.monitor.right {
            left = self.main.rect.left - w + overlap;
        }
        let row = self.main.rect.top + ((Panel::row(&self.items, i).y - PAD) * k) as i32;
        let top = row.min(self.monitor.bottom - h).max(self.monitor.top);
        self.child.show(s, list, size, left, top, k)
    }

    /// Mouse position in the client pixels of `hwnd`.
    pub fn mouse(&mut self, s: &Shared, hwnd: HWND, x: i32, y: i32) -> Result<()> {
        if !self.open {
            return Ok(());
        }
        let (x, y, k) = (x as f32 / self.scale, y as f32 / self.scale, self.scale);
        if hwnd == self.child.hwnd {
            let hit = self.child.hit(self.sub(), x, y);
            let Some(Kind::Sub(list)) = self.expanded.map(|i| &self.items[i].kind) else { return Ok(()) };
            self.child.select(s, list, hit, k)
        } else {
            let hit = self.main.hit(&self.items, x, y);
            self.main.select(s, &self.items, hit, k)?;
            // A gap or a line keeps the submenu, to allow diagonal movement.
            if hit.is_some() { self.expand(s, hit) } else { Ok(()) }
        }
    }

    pub fn click(&mut self, s: &Shared, hwnd: HWND, x: i32, y: i32) -> Option<Action> {
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        let in_child = hwnd == self.child.hwnd;
        let hit = if in_child { self.child.hit(self.sub(), x, y) } else { self.main.hit(&self.items, x, y) }?;
        self.run(s, in_child, hit)
    }

    fn run(&mut self, s: &Shared, in_child: bool, i: usize) -> Option<Action> {
        if !self.open {
            return None;
        }
        let list = if in_child { self.sub() } else { &self.items };
        let action = match list.get(i) {
            Some(Entry { enabled: true, kind: Kind::Do(a), .. }) => a.clone(),
            _ => return None,
        };
        let _ = self.hide(s);
        Some(action)
    }

    pub fn key(&mut self, s: &Shared, vk: u16) -> Result<Option<Action>> {
        let k = self.scale;
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE if self.in_child => self.leave_child(s)?,
            VK_ESCAPE => self.hide(s)?,
            VK_LEFT => self.leave_child(s)?,
            VK_DOWN | VK_UP => {
                let down = VIRTUAL_KEY(vk) == VK_DOWN;
                if self.in_child {
                    let to = step(self.sub(), self.child.selected, down);
                    let Some(Kind::Sub(list)) = self.expanded.map(|i| &self.items[i].kind) else { return Ok(None) };
                    self.child.select(s, list, to, k)?;
                } else {
                    let to = step(&self.items, self.main.selected, down);
                    self.main.select(s, &self.items, to, k)?;
                    self.expand(s, None)?;
                }
            }
            VK_RIGHT | VK_RETURN if !self.in_child => {
                let Some(i) = self.main.selected else { return Ok(None) };
                if matches!(self.items[i].kind, Kind::Sub(_)) {
                    self.expand(s, Some(i))?;
                    self.in_child = true;
                    let Kind::Sub(list) = &self.items[i].kind else { return Ok(None) };
                    self.child.select(s, list, step(list, None, true), k)?;
                } else if VIRTUAL_KEY(vk) == VK_RETURN {
                    return Ok(self.run(s, false, i));
                }
            }
            VK_RETURN => {
                if let Some(i) = self.child.selected {
                    return Ok(self.run(s, true, i));
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn leave_child(&mut self, s: &Shared) -> Result<()> {
        self.in_child = false;
        self.expand(s, None)
    }
}

/// Next usable entry, wrapping around.
fn step(items: &[Entry], from: Option<usize>, down: bool) -> Option<usize> {
    let n = items.len();
    let start = from.unwrap_or(if down { n.wrapping_sub(1) } else { 0 });
    (1..=n).map(|d| if down { (start + d) % n } else { (start + n - d) % n }).find(|i| items[*i].enabled)
}

fn app_entries(app: AppInfo) -> Vec<Entry> {
    const SHOWN: usize = 8;
    let AppInfo { pin, pinned, windows } = app;
    let mut list = Vec::new();
    // With several windows, choose which one to bring up.
    if windows.len() > 1 {
        for h in windows.iter().take(SHOWN) {
            let mut title: String = apps::title(*h).chars().take(48).collect();
            if title.is_empty() {
                title = pin.name.clone();
            }
            list.push(Entry::new('\u{E737}', title, Action::Focus(*h)));
        }
        list.push(Entry::line());
    }
    let open = if windows.is_empty() { tr("Abrir", "Open") } else { tr("Nueva ventana", "New window") };
    list.push(Entry::new('\u{E8A7}', format!("{open} · {}", pin.name), Action::Launch(pin.target.clone())));
    list.push(if pinned {
        Entry::new('\u{E77A}', tr("Desanclar de la barra", "Unpin from the bar"), Action::Unpin(pin.key))
    } else {
        Entry::new('\u{E718}', tr("Anclar a la barra", "Pin to the bar"), Action::Pin(pin))
    });
    if !windows.is_empty() {
        let close = match windows.len() {
            1 => tr("Cerrar ventana", "Close window"),
            _ => tr("Cerrar todas las ventanas", "Close all windows"),
        };
        let can_end = windows.iter().any(|h| apps::can_end(*h));
        list.push(Entry::line());
        list.push(Entry::new('\u{E711}', close, Action::Close(windows.clone())));
        let end = Entry::new('\u{E74D}', tr("Finalizar tarea", "End task"), Action::End(windows));
        list.push(end.enabled(can_end));
    }
    list
}

fn tray_entries(t: TrayInfo) -> Vec<Entry> {
    let mut list = vec![Entry::new('\u{E8A7}', format!("{} · {}", tr("Abrir", "Open"), t.name), Action::TrayOpen(t.id))];
    if !t.exe.is_empty() {
        let show = Action::TrayShow(t.exe, !t.on_bar);
        list.push(Entry::new('\u{E718}', tr("Siempre a la vista", "Always on the bar"), show).checked(t.on_bar));
    }
    list.push(Entry::line());
    list.push(Entry::new('\u{E712}', tr("Opciones de la app", "Options of the app"), Action::TrayOptions(t.id)));
    if let Some(pid) = t.process {
        list.push(Entry::new('\u{E74D}', tr("Finalizar tarea", "End task"), Action::EndProcess(pid)));
    }
    list
}

fn bar_entries() -> Vec<Entry> {
    vec![
        Entry::new('\u{E713}', tr("Configurar la barra", "Customize the bar"), Action::Studio),
        Entry::new('\u{E9D9}', tr("Administrador de tareas", "Task Manager"), Action::TaskManager),
        Entry::line(),
        // Two steps away, so there is no need to ask.
        Entry::sub(
            '\u{E7E8}',
            tr("Apagar o reiniciar", "Shut down or restart"),
            [Command::Lock, Command::Sleep, Command::SignOut, Command::Restart, Command::Shutdown]
                .map(|c| Entry::new(c.icon(), c.label(), Action::Power(c)))
                .into(),
        ),
        Entry::new('\u{E7A7}', tr("Desactivar Onyx", "Turn off Onyx"), Action::RestoreWindows),
    ]
}

fn entries(s: &Shared, m: &monitors::Monitor) -> Vec<Entry> {
    let rule = s.config.rule(&m.device_path, m.primary);
    let mut list = vec![
        Entry::sub(
            '\u{E710}',
            tr("Nuevo", "New"),
            vec![
                Entry::new('\u{E8F4}', tr("Carpeta", "Folder"), Action::NewFolder),
                Entry::new('\u{E8A5}', tr("Documento de texto", "Text document"), Action::NewText),
            ],
        ),
        Entry::new('\u{E77F}', tr("Pegar", "Paste"), Action::Paste).enabled(desktop::can_paste()),
        Entry::new('\u{E756}', tr("Abrir terminal aquí", "Open terminal here"), Action::Terminal),
        Entry::new('\u{E72C}', tr("Actualizar", "Refresh"), Action::Refresh),
        Entry::line(),
        Entry::new('\u{E7F4}', tr("Configuración de pantalla", "Display settings"), Action::Display),
        Entry::new('\u{E91B}', tr("Cambiar fondo", "Change wallpaper"), Action::Wallpaper),
        Entry::new('\u{E8A9}', tr("Mostrar iconos del escritorio", "Show desktop icons"), Action::ToggleIcons)
            .checked(desktop::icons_visible()),
        Entry::line(),
        Entry::sub(
            '\u{E771}',
            tr("Barra", "Bar"),
            vec![
                Entry::new('\u{E890}', tr("Ocultar en este monitor", "Auto-hide on this display"), Action::ToggleAutoHide)
                    .checked(rule.auto_hide)
                    .enabled(rule.enabled),
                Entry::new('\u{E706}', tr("Negro puro (OLED)", "Pure black (OLED)"), Action::ToggleGlass)
                    .checked(!s.config.theme.glass),
                Entry::line(),
                Entry::new('\u{E713}', tr("Configurar la barra", "Customize the bar"), Action::Studio),
            ],
        ),
    ];
    let own = &s.config.menu.command;
    if !own.is_empty() {
        list.push(Entry::line());
        list.extend(own.iter().map(|c| Entry::new('\u{E768}', c.name.clone(), Action::Run(c.clone()))));
    }
    list.push(Entry::line());
    list.push(Entry::new('\u{E712}', tr("Menú de Windows", "Windows menu"), Action::NativeMenu));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_skip_lines_and_disabled_entries() {
        let e = |on| Entry::new(' ', "", Action::Refresh).enabled(on);
        let list = [e(true), Entry::line(), e(false), e(true)];
        assert_eq!(step(&list, None, true), Some(0));
        assert_eq!(step(&list, Some(0), true), Some(3));
        assert_eq!(step(&list, Some(3), true), Some(0));
        assert_eq!(step(&list, Some(0), false), Some(3));
        assert_eq!(step(&list, None, false), Some(3));
        assert_eq!(step(&[], None, true), None);
        assert_eq!(step(&[e(false)], None, true), None);
    }

    fn actions(app: AppInfo) -> Vec<Action> {
        let list = app_entries(app).into_iter().filter(|e| e.enabled);
        list.filter_map(|e| if let Kind::Do(a) = e.kind { Some(a) } else { None }).collect()
    }

    #[test]
    fn app_menu_offers_what_makes_sense() {
        let pin = Pin { name: "A".into(), key: "k".into(), target: "t".into() };
        let info = |pinned, windows: &[HWND]| AppInfo { pin: pin.clone(), pinned, windows: windows.to_vec() };
        let launch = Action::Launch("t".into());
        assert_eq!(actions(info(true, &[])), [launch.clone(), Action::Unpin("k".into())]);
        // This window does not exist, so there is no task to end.
        let w = HWND(std::ptr::dangling_mut());
        assert_eq!(actions(info(false, &[w])), [launch.clone(), Action::Pin(pin.clone()), Action::Close(vec![w])]);
        let two = actions(info(false, &[w, w]));
        assert_eq!(two[..3], [Action::Focus(w), Action::Focus(w), launch]);
        assert_eq!(two.last(), Some(&Action::Close(vec![w, w])));
    }
}