//! Owns every window and routes messages between them.

use crate::{
    bar::{Bar, Click},
    flyout::{self, Card, Flyout, Hit, MixerRow, Wheel},
    guard,
    launcher::{self, Command, Launcher},
    log,
    menu::{Action, AppInfo, Menu, TrayInfo},
    status::{Status, Zone},
    win,
};
use shell_core::{
    config::{Config, GameMode, Pin},
    files, lang,
};
use shell_ui::{
    icons::{Loader, Reply, Request, APPS_FOLDER},
    Bitmap, Gfx, Rgba,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
};
use win_hooks::{apps, desktop, games, keyboard, monitors, mouse, network, taskbar, tray};
use windows::{
    core::{w, Result},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        System::{
            Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
            Shutdown::LockWorkStation,
        },
        UI::{
            Accessibility::{SetWinEventHook, HWINEVENTHOOK},
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT},
            Shell::ABN_FULLSCREENAPP,
            WindowsAndMessaging::*,
        },
    },
};

const MSG_LAUNCHER: u32 = WM_APP + 10;
const MSG_REPLY: u32 = WM_APP + 11;
const MSG_APPBAR: u32 = WM_APP + 12;
const MSG_DEACTIVATED: u32 = WM_APP + 13;
const MSG_WINDOWS: u32 = WM_APP + 14;
const MSG_AUDIO: u32 = WM_APP + 15;
const MSG_NETWORK: u32 = WM_APP + 16;
const MSG_TRAY: u32 = WM_APP + 17;
const MSG_RELOAD: u32 = WM_APP + 18;
const MSG_MENU: u32 = WM_APP + 19;
const MSG_START: u32 = WM_APP + 20;

const TIMER_CLOCK: usize = 1;
const TIMER_WINDOWS: usize = 2;
const TIMER_REBUILD: usize = 3;
const TIMER_TRAY: usize = 4;
const TIMER_GAMES: usize = 5;
const TIMER_FRONT: usize = 6;
const TIMER_BACK: usize = 7;
const TIMER_LOCK: usize = 8;

const ICON_PX: u32 = 64;

/// What bars and the launcher need but do not own.
pub struct Shared {
    pub gfx: Gfx,
    pub config: Config,
    pub loader: Loader,
    pub status: Status,
    /// `None` means the shell had no icon for that key.
    pub icons: HashMap<String, Option<Bitmap>>,
    wanted: RefCell<HashSet<String>>,
}

impl Shared {
    pub fn accent(&self) -> Rgba {
        let (r, g, b) = self.config.theme.accent_rgb();
        (r, g, b, 1.0)
    }

    /// Asks for an icon once; it arrives later as a message.
    pub fn want_icon(&self, key: &str, sources: Vec<String>) {
        if self.wanted.borrow_mut().insert(key.to_string()) {
            let sources = sources.iter().map(|s| shell_core::versions::current(s)).collect();
            self.loader.request(Request::Icon { key: key.to_string(), sources });
        }
    }
}

struct App {
    control: HWND,
    shared: Shared,
    bars: Vec<Bar>,
    launcher: Launcher,
    flyout: Flyout,
    menu: Menu,
    /// When the card last closed. Clicking its button closes it first, by
    /// taking the focus away, and must not open it again.
    flyout_closed: std::time::Instant,
    /// The open menu belongs to an icon of the card, which waits behind it.
    menu_on_card: bool,
    /// The same for a menu of the program itself.
    app_menu: Option<tray::AppMenu>,
    explorer: u32,
    watcher: Option<taskbar::Watcher>,
    /// Foreground window before the launcher or a bar click.
    active: HWND,
    /// Open windows, most recent first.
    windows: Vec<apps::AppWindow>,
    zoom: Option<apps::ZoomWatch>,
    /// Bar that the open card or menu belongs to.
    holder: HWND,
    /// A game with an anti-cheat is open and we are on our way out.
    leaving: bool,
    /// A game is open and we stay without listening.
    quiet: bool,
    /// Puts the launcher in the place of Start meanwhile.
    start_watch: Option<apps::StartWatch>,
    /// Checks in a row without any game.
    clear: u8,
    /// Attempts left to bring the launcher in front of Start.
    tries: u8,
    /// Attempts left to give the focus back to the game.
    returns: u8,
    /// When the launcher last lost the focus.
    launcher_left: std::time::Instant,
    /// Full-screen game or video on top.
    covered: Option<apps::Fullscreen>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static CONTROL: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static SHELL_HOOK: Cell<u32> = const { Cell::new(0) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

pub fn config_path() -> std::path::PathBuf {
    files::home().join("config.toml")
}

pub fn load_config() -> Config {
    let (config, problem) = Config::load(&config_path());
    if let Some(p) = problem {
        log::write(&format!("config.toml: {p}"));
    }
    config
}

pub fn run() -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        win::register(Some(window_proc))?;
        // A real top-level window: message-only ones miss broadcasts.
        let control = win::create(w!("Onyx control"), WS_EX_TOOLWINDOW, RECT::default())?;
        CONTROL.set(control);
        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        SHELL_HOOK.set(RegisterWindowMessageW(w!("SHELLHOOK")));

        let config = load_config();
        let mut gfx = Gfx::new()?;
        gfx.time_scale = config.motion.speed.duration();
        lang::choose(config.language);
        let shared = Shared {
            gfx,
            config,
            loader: Loader::new(control, MSG_REPLY, ICON_PX),
            status: Status::new(control, MSG_AUDIO, MSG_NETWORK),
            icons: HashMap::new(),
            wanted: RefCell::default(),
        };
        let launcher = Launcher::new(&shared)?;
        let flyout = Flyout::new(&shared)?;
        let menu = Menu::new(&shared)?;
        shared.loader.request(Request::Apps);
        let mut app = App {
            control,
            shared,
            bars: Vec::new(),
            launcher,
            flyout,
            menu,
            flyout_closed: std::time::Instant::now(),
            menu_on_card: false,
            app_menu: None,
            explorer: 0,
            watcher: None,
            active: HWND::default(),
            windows: Vec::new(),
            zoom: None,
            holder: HWND::default(),
            leaving: false,
            quiet: false,
            start_watch: None,
            clear: 0,
            tries: 0,
            returns: 0,
            launcher_left: std::time::Instant::now(),
            covered: None,
        };

        // The guard must exist before anything in Windows changes.
        let target = control.0 as isize;
        let ask = move |r| {
            let msg = if r == guard::Request::Quit { WM_CLOSE } else { MSG_RELOAD };
            let _ = PostMessageW(Some(HWND(target as *mut _)), msg, WPARAM(0), LPARAM(0));
        };
        if !guard::supervise(ask) {
            log::write("guard could not start; leaving Windows untouched");
            return Err(windows::core::Error::from_thread());
        }
        app.take_over();
        app.build_bars();
        // Before the first hook is installed.
        if let Some(name) = games::running(&app.shared.config.games.list) {
            app.game_open(&name);
        }
        APP.set(Some(app));

        tray::start(control, MSG_TRAY);
        let _ = RegisterShellHookWindow(control);
        // Virtual desktop switches cloak and uncloak windows.
        let _ = SetWinEventHook(
            EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, None, Some(on_cloak), 0, 0, WINEVENT_OUTOFCONTEXT,
        );
        keyboard::start(control, MSG_LAUNCHER);
        mouse::start(control, MSG_MENU);
        SetTimer(Some(control), TIMER_GAMES, 4000, None);
        log::write("ready");

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

impl App {
    fn take_over(&mut self) {
        self.explorer = taskbar::explorer_pid();
        match taskbar::hide() {
            Ok(()) => self.watcher = taskbar::Watcher::new(),
            Err(e) => log::write(&format!("native taskbar not hidden: {e}")),
        }
    }

    fn build_bars(&mut self) {
        self.bars.clear();
        for m in monitors::all() {
            let rule = self.shared.config.rule(&m.device_path, m.primary).clone();
            log::write(&format!("bar on {} {:?} scale {}", m.device_path, m.rect, m.scale));
            self.add_bar(m, rule);
        }
        self.preview();
        self.refresh();
        self.tick();
    }

    fn add_bar(&mut self, m: monitors::Monitor, rule: shell_core::config::BarRule) {
        if rule.enabled {
            match Bar::new(&self.shared, m, rule, MSG_APPBAR) {
                Ok(b) => self.bars.push(b),
                Err(e) => log::write(&format!("bar failed: {e}")),
            }
        }
    }

    fn refresh(&mut self) {
        let list = apps::all();
        for w in &list {
            let mut sources = Vec::new();
            if let Some(id) = &w.app_id {
                sources.push(format!("{APPS_FOLDER}{id}"));
            }
            sources.push(w.exe.clone());
            self.shared.want_icon(w.group(), sources);
        }
        for p in &self.shared.config.pin {
            self.shared.want_icon(&p.key, vec![p.target.clone(), p.key.clone()]);
        }
        let front = apps::foreground();
        if self.zoom.as_ref().map(|z| z.window()) != Some(front) {
            // The old one goes first: they share the window being watched.
            self.zoom = None;
            self.zoom = apps::ZoomWatch::new(front, self.control, MSG_WINDOWS);
        }
        if list.iter().any(|w| w.hwnd == front) {
            self.active = front;
        } else if !self.is_ours(front) {
            self.active = HWND::default();
        }
        // Opening the launcher or Start over a game does not mean it is gone.
        if !apps::is_passing(front) {
            let now = apps::fullscreen();
            if std::mem::replace(&mut self.covered, now) != now {
                log::write(match now {
                    None => "full screen: no",
                    Some(f) if f.video => "full screen: video",
                    Some(_) => "full screen: maybe a game, not listening",
                });
            }
        }
        let free = !self.quiet && self.covered.is_none_or(|f| f.video);
        keyboard::set_enabled(free && self.shared.config.launcher.win_key);
        mouse::set_enabled(free && self.shared.config.menu.enabled);
        let covered = self.covered.map(|f| f.monitor);
        for b in &mut self.bars {
            b.set_fullscreen(covered == Some(b.monitor.handle));
            report(b.update(&self.shared, &list, self.active));
        }
        self.windows = list;
        if let Some(name) = games::among(&self.windows, &self.shared.config.games.list) {
            self.game_open(&name);
        }
    }

    /// Stops listening at once, or turns off, as the settings say.
    fn game_open(&mut self, game: &str) {
        self.clear = 0;
        if self.leaving {
            return;
        }
        keyboard::set_enabled(false);
        mouse::set_enabled(false);
        if self.shared.config.games.mode == GameMode::Quiet {
            if !self.quiet {
                log::write(&format!("{game} is open, staying without listening"));
                keyboard::allow_injection(false);
                self.quiet = true;
            }
            // The setting can change while playing.
            if !self.shared.config.launcher.win_key {
                self.start_watch = None;
            } else if self.start_watch.is_none() {
                self.start_watch = apps::StartWatch::new(self.control, MSG_START);
            }
            return;
        }
        self.quiet = false;
        self.start_watch = None;
        if guard::pause() {
            self.leaving = true;
            log::write(&format!("{game} is open, turning off until it closes"));
            self.command(Command::Restore);
        } else {
            log::write("could not start the process that waits for games");
        }
    }

    /// Games close and open windows while they load: wait for a steady "no".
    fn game_closed(&mut self) {
        if self.quiet {
            self.clear += 1;
            if self.clear >= 2 {
                log::write("the game is closed, listening again");
                self.quiet = false;
                self.start_watch = None;
                keyboard::allow_injection(true);
                self.refresh();
            }
        }
    }

    fn is_ours(&self, h: HWND) -> bool {
        h == self.launcher.hwnd || h == self.flyout.hwnd || self.menu.owns(h) || self.bars.iter().any(|b| b.hwnd == h)
    }

    fn tick(&mut self) {
        let (_, _, wait) = win::clock();
        unsafe { SetTimer(Some(self.control), TIMER_CLOCK, wait, None) };
        self.shared.status.poll_network();
        for b in &mut self.bars {
            report(b.tick(&self.shared));
        }
    }

    fn status_changed(&mut self) {
        for b in &mut self.bars {
            report(b.update_status(&self.shared));
        }
        report(self.flyout.paint(&self.shared));
    }

    fn close_card(&mut self) {
        if self.flyout.open.is_some() {
            self.flyout_closed = std::time::Instant::now();
        }
        if std::mem::take(&mut self.menu_on_card) {
            report(self.menu.hide(&self.shared));
        }
        self.app_menu = None;
        report(self.flyout.hide(&self.shared));
    }

    /// The menu in front of the card is gone: the card is in use again.
    fn back_to_card(&mut self) {
        self.menu_on_card = false;
        if self.shared.status.overflow().is_empty() {
            return self.close_card();
        }
        win::set_topmost(self.flyout.hwnd, true);
        apps::activate(self.flyout.hwnd);
    }

    fn check_app_menu(&mut self) {
        let card = self.flyout.hwnd;
        if self.app_menu.as_mut().is_some_and(|m| m.is_open(card)) {
            return;
        }
        let _ = unsafe { KillTimer(Some(card), flyout::TIMER_APP_MENU) };
        if self.app_menu.take().is_some() {
            // Clicking on the card closes that menu and keeps the card.
            if apps::foreground() == card {
                win::set_topmost(card, true);
            } else {
                self.close_card();
            }
        }
    }

    fn open_card(&mut self, card: Card, x: i32, bar: HWND) {
        let just_closed = self.flyout_closed.elapsed().as_millis() < 250;
        if self.flyout.open.is_some() || just_closed {
            return self.close_card();
        }
        if card == Card::Tray {
            tray::reload_promoted();
        }
        if let Some(b) = self.bars.iter().find(|b| b.hwnd == bar) {
            self.holder = bar;
            report(self.flyout.show(&self.shared, card, x, b.top(), b.monitor.rect, b.monitor.scale));
            if card == Card::Network {
                unsafe { SetTimer(Some(self.flyout.hwnd), flyout::TIMER_REFRESH, 2500, None) };
            }
        }
    }

    /// Reads the sound of every app again, or unfolds the mixer.
    fn fill_mixer(&mut self) {
        let Some(audio) = &self.shared.status.audio else { return };
        let mut rows = Vec::new();
        for sound in audio.apps() {
            let name = if sound.exe.is_empty() {
                win::tr("Sonidos de Windows", "Windows sounds").to_string()
            } else {
                self.shared.want_icon(&sound.exe, vec![sound.exe.clone()]);
                self.launcher.describe(None, &sound.exe).0
            };
            rows.push(MixerRow { name, sound });
        }
        report(self.flyout.set_mixer(&self.shared, Some(rows)));
        unsafe { SetTimer(Some(self.flyout.hwnd), flyout::TIMER_REFRESH, 1000, None) };
    }

    fn toggle_mixer(&mut self) {
        if self.flyout.mixer_open() {
            report(self.flyout.set_mixer(&self.shared, None));
        } else {
            self.fill_mixer();
        }
    }

    /// Our own menu for a background program.
    fn tray_menu(&mut self, id: u64, bar: Option<(HWND, i32)>) {
        let Some(t) = self.shared.status.tray.iter().find(|t| t.id == id) else { return };
        let owner = tray::owner(id);
        let system = owner.as_ref().is_none_or(|(_, exe)| in_windows_folder(exe));
        let tip = t.tip.lines().next().unwrap_or_default().trim();
        let name = match &owner {
            Some((_, exe)) if !system => self.launcher.describe(None, exe).0,
            _ if !tip.is_empty() => tip.chars().take(32).collect(),
            _ => win::tr("esta app", "this app").to_string(),
        };
        let info = TrayInfo {
            id,
            name,
            exe: t.exe.clone(),
            on_bar: t.promoted,
            process: owner.filter(|_| !system).map(|o| o.0),
        };
        self.holder = bar.map_or(self.holder, |b| b.0);
        if bar.is_some() {
            self.close_card();
        }
        self.menu_on_card = bar.is_none();
        self.app_menu = None;
        report(self.menu.show_tray(&self.shared, win::cursor(), bar.map(|b| b.1), info));
    }

    /// One wheel notch is 120 units and changes the volume by 2 points.
    fn scroll_volume(&self, delta: i32) {
        if let (Some(a), Some(v)) = (&self.shared.status.audio, self.shared.status.volume) {
            a.set_level(v.level + delta as f32 / 120.0 * 0.02);
        }
    }

    fn replies(&mut self) {
        let mut icons = false;
        while let Ok(r) = self.shared.loader.rx.try_recv() {
            match r {
                Reply::Icon { key, size, pixels } => {
                    let bmp = (!pixels.is_empty()).then(|| self.shared.gfx.bitmap(&pixels, size, size).ok()).flatten();
                    self.shared.icons.insert(key, bmp);
                    icons = true;
                }
                Reply::Apps(list) => {
                    report(self.launcher.set_apps(&self.shared, list));
                    if let Some(pins) = self.launcher.steady_pins(&self.shared.config.pin) {
                        log::write("pinned apps no longer depend on their version");
                        self.change_config(|c| c.pin = pins);
                    }
                }
            }
        }
        if icons {
            for b in &mut self.bars {
                report(b.draw_icons(&self.shared));
            }
            if self.launcher.open {
                report(self.launcher.paint(&self.shared));
            }
            if self.flyout.mixer_open() {
                report(self.flyout.paint(&self.shared));
            }
        }
    }

    /// Without this, closing the launcher over a full-screen game can leave no
    /// window with the focus: the game goes silent and ignores clicks.
    fn back_to_game(&mut self) {
        if self.quiet && !self.launcher.chose {
            self.returns = 25;
            if !apps::give_back_focus() {
                unsafe { SetTimer(Some(self.control), TIMER_BACK, 40, None) };
            }
        }
    }

    fn toggle_launcher(&mut self) {
        let in_front = apps::foreground() == self.launcher.hwnd;
        report(if self.launcher.open && in_front {
            self.launcher.hide(&self.shared)
        } else {
            self.launcher.show(&self.shared)
        });
    }

    fn click(&mut self, c: Click, bar: HWND) {
        // Choosing an app on the bar also ends the search.
        if matches!(c, Click::App { .. }) && self.launcher.open {
            self.launcher.chose = true;
            report(self.launcher.hide(&self.shared));
        }
        match c {
            Click::Status { zone, x } => match zone {
                Zone::Volume => self.open_card(Card::Volume, x, bar),
                Zone::More => self.open_card(Card::Tray, x, bar),
                Zone::Network => {
                    self.shared.status.network_monitor.look_around(true);
                    self.flyout.set_network(network::state());
                    self.open_card(Card::Network, x, bar);
                }
                Zone::Tray(_) => {}
            },
            Click::Launcher => self.toggle_launcher(),
            Click::Reordered(keys) => {
                let place = |p: &Pin| keys.iter().position(|k| *k == p.key).unwrap_or(usize::MAX);
                let mut pins = self.shared.config.pin.clone();
                pins.sort_by_key(place);
                if pins != self.shared.config.pin {
                    self.change_config(|c| c.pin = pins);
                }
            }
            Click::App { key, windows } if windows.is_empty() => self.launch(&key),
            Click::App { windows: list, .. } => {
                let list: Vec<HWND> = list.into_iter().filter(|h| apps::exists(*h)).collect();
                let front = apps::foreground();
                match list.iter().position(|h| *h == front) {
                    Some(_) if list.len() == 1 => apps::minimize(front),
                    // Windows are listed most recent first, so the last one is
                    // the one that has waited longest.
                    Some(_) => apps::activate(list[list.len() - 1]),
                    None => {
                        if let Some(h) = list.first() {
                            apps::activate(*h);
                        }
                    }
                }
            }
        }
    }

    /// What the bar knows about one of its apps.
    fn app_info(&self, key: &str, windows: Vec<HWND>) -> AppInfo {
        let pinned = self.shared.config.pin.iter().find(|p| p.key == key);
        let pin = pinned.cloned().unwrap_or_else(|| {
            let w = self.windows.iter().find(|w| w.group() == key);
            let (id, exe) = w.map_or((None, key), |w| (w.app_id.as_deref(), w.exe.as_str()));
            let (name, target) = self.launcher.describe(id, exe);
            Pin { name, key: key.to_string(), target }
        });
        AppInfo { pin, pinned: pinned.is_some(), windows }
    }

    fn launch(&self, key: &str) {
        launcher::open(self.app_info(key, Vec::new()).pin.target);
    }

    /// Applies the settings file. Only bars whose own rule changed are built
    /// again, so dragging a slider in the studio stays smooth.
    fn reload(&mut self) {
        let config = load_config();
        self.shared.gfx.time_scale = config.motion.speed.duration();
        let theme_changed = lang::choose(config.language) || config.theme != self.shared.config.theme;
        self.shared.config = config;
        if theme_changed {
            self.launcher.invalidate();
        }

        let mut bars = std::mem::take(&mut self.bars);
        for m in monitors::all() {
            let rule = self.shared.config.rule(&m.device_path, m.primary).clone();
            let old = bars.iter().position(|b| b.monitor.handle == m.handle).map(|i| bars.remove(i));
            match old {
                Some(mut b) if b.accepts(&rule) => {
                    b.set_stretch(rule.stretch);
                    if theme_changed {
                        report(b.repaint(&self.shared));
                    }
                    self.bars.push(b);
                }
                old => {
                    // Its reserved space has to be free before the new one asks.
                    drop(old);
                    self.add_bar(m, rule);
                }
            }
        }
        drop(bars);
        self.preview();
        self.refresh();
    }

    /// While the studio is open every bar stays in view.
    fn preview(&mut self) {
        let on = win_hooks::signal::studio_running();
        for b in &mut self.bars {
            report(b.set_preview(&self.shared, on));
        }
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::Restore => {
                let _ = unsafe { PostMessageW(Some(self.control), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
            Command::Reload => self.reload(),
            Command::Speed(speed) => {
                self.change_config(|c| c.motion.speed = speed);
            }
            Command::Config => {
                let target = launcher::studio().unwrap_or_else(config_path);
                launcher::open(target.to_string_lossy().into_owned());
            }
            Command::Lock => {
                let _ = unsafe { LockWorkStation() };
            }
            Command::Sleep => win::sleep(),
            // Without forcing: programs with unsaved work can still ask.
            Command::Restart => win::shutdown(&["/r", "/t", "0"]),
            Command::Shutdown => win::shutdown(&["/s", "/hybrid", "/t", "0"]),
            Command::SignOut => win::shutdown(&["/l"]),
        }
    }

    fn control_message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) {
        match msg {
            MSG_LAUNCHER => self.toggle_launcher(),
            WM_HOTKEY if self.start_watch.is_some() => {
                apps::unlock_front();
                // Windows may have made new windows for it since the last time.
                apps::hide_start(true);
                // Long enough to open the launcher, or to give the focus back.
                unsafe { SetTimer(Some(self.control), TIMER_LOCK, 1200, None) };
            }
            // Start is closing: the launcher takes its place.
            MSG_START if self.start_watch.is_some() => {
                // The key pressed again with the launcher open only closes it.
                if self.launcher.open || self.launcher_left.elapsed().as_millis() < 400 {
                    report(self.launcher.hide(&self.shared));
                    self.back_to_game();
                } else {
                    let _ = unsafe { KillTimer(Some(self.control), TIMER_BACK) };
                    report(self.launcher.show(&self.shared));
                    self.tries = 12;
                    unsafe { SetTimer(Some(self.control), TIMER_FRONT, 40, None) };
                }
            }
            MSG_REPLY => self.replies(),
            MSG_DEACTIVATED if wp.0 as isize == self.launcher.hwnd.0 as isize => {
                if self.launcher.open {
                    self.launcher_left = std::time::Instant::now();
                }
                report(self.launcher.hide(&self.shared))
            }
            MSG_DEACTIVATED if wp.0 as isize == self.menu.main_window().0 as isize => {
                // Already closed if an entry was chosen.
                if self.menu.open {
                    report(self.menu.hide(&self.shared));
                    if std::mem::take(&mut self.menu_on_card) && apps::foreground() != self.flyout.hwnd {
                        self.close_card();
                    }
                }
            }
            // It stays behind the menu of one of its icons.
            MSG_DEACTIVATED if self.menu_on_card || self.app_menu.is_some() => {}
            MSG_DEACTIVATED => self.close_card(),
            MSG_MENU => {
                self.close_card();
                report(self.menu.show_desktop(&self.shared, mouse::unpack(lp)))
            }
            MSG_AUDIO => {
                if self.shared.status.update_volume(wp.0 == 1) {
                    self.status_changed();
                }
            }
            MSG_NETWORK => {
                self.flyout.set_network(network::state());
                if self.shared.status.update_network() {
                    self.status_changed();
                } else if self.flyout.open == Some(Card::Network) {
                    report(self.flyout.paint(&self.shared));
                }
            }
            MSG_RELOAD => self.reload(),
            MSG_TRAY => unsafe {
                SetTimer(Some(self.control), TIMER_TRAY, 80, None);
            },
            MSG_WINDOWS => unsafe {
                SetTimer(Some(self.control), TIMER_WINDOWS, 60, None);
            },
            WM_DISPLAYCHANGE => unsafe {
                // Displays settle one by one; wait for the last change.
                SetTimer(Some(self.control), TIMER_REBUILD, 700, None);
            },
            WM_TIMER => {
                if wp.0 == TIMER_GAMES {
                    // An anti-cheat may start before the game has a window.
                    match games::running(&self.shared.config.games.list) {
                        Some(name) => self.game_open(&name),
                        None => self.game_closed(),
                    }
                    return;
                }
                let _ = unsafe { KillTimer(Some(self.control), wp.0) };
                match wp.0 {
                    TIMER_CLOCK => {
                        self.tick();
                        keyboard::renew();
                        mouse::renew();
                        // In case the studio closed without saying so.
                        self.preview();
                    }
                    TIMER_LOCK => apps::lock_front(),
                    TIMER_BACK if !self.launcher.open && self.returns > 0 => {
                        self.returns -= 1;
                        if !apps::give_back_focus() {
                            unsafe { SetTimer(Some(self.control), TIMER_BACK, 40, None) };
                        }
                    }
                    TIMER_FRONT if self.launcher.open => {
                        if apps::foreground() == self.launcher.hwnd {
                            // From now on it closes if it ever loses the focus.
                            self.tries = 1;
                            unsafe { SetTimer(Some(self.control), TIMER_FRONT, 200, None) };
                        } else if self.tries > 0 {
                            self.tries -= 1;
                            apps::activate(self.launcher.hwnd);
                            unsafe { SetTimer(Some(self.control), TIMER_FRONT, 40, None) };
                        } else {
                            // Better closed than open and deaf to the keyboard.
                            report(self.launcher.hide(&self.shared));
                            self.back_to_game();
                        }
                    }
                    TIMER_WINDOWS => self.refresh(),
                    TIMER_TRAY => {
                        self.shared.status.update_tray(&self.shared.gfx, &self.shared.config.tray);
                        self.status_changed();
                    }
                    TIMER_REBUILD => {
                        self.watcher = None;
                        self.take_over();
                        self.build_bars();
                    }
                    _ => {}
                }
            }
            // We send this message too, to make programs add their icons.
            m if m == TASKBAR_CREATED.get() && taskbar::explorer_pid() != self.explorer => {
                log::write("Explorer restarted");
                unsafe { SetTimer(Some(self.control), TIMER_REBUILD, 300, None) };
            }
            _ => {}
        }
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
        self.dispatch(hwnd, msg, wp, lp);
        let held = self.flyout.open.is_some() || self.menu.open;
        let mut ended = false;
        for b in &mut self.bars {
            b.pinned = held && b.hwnd == self.holder;
            // With a game or a video on top the mouse cannot bring the bar out.
            let wanted = b.pinned || (self.launcher.open && self.launcher.monitor == b.monitor.handle);
            let peek = b.is_covered() && wanted;
            ended |= b.peeking() && !peek;
            report(b.set_peek(&self.shared, peek));
        }
        if ended {
            self.back_to_game();
        }
    }

    fn dispatch(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
        let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
        if hwnd == self.control {
            return self.control_message(msg, wp, lp);
        }
        if hwnd == self.launcher.hwnd {
            let was_open = self.launcher.open;
            let l = &mut self.launcher;
            let s = &self.shared;
            let chosen = match msg {
                WM_KEYDOWN => l.key(s, wp.0 as u16),
                WM_CHAR => l.char(s, wp.0 as u16).map(|_| None),
                WM_MOUSEMOVE => l.mouse(s, x, y).map(|_| None),
                WM_LBUTTONUP => l.click(s, x, y),
                WM_CLOSE => l.hide(s).map(|_| None),
                WM_TIMER => {
                    let _ = unsafe { KillTimer(Some(hwnd), wp.0) };
                    if !l.open {
                        win::show(hwnd, false);
                    }
                    Ok(None)
                }
                _ => Ok(None),
            };
            match chosen {
                Ok(Some(c)) => self.command(c),
                Ok(None) => {}
                Err(e) => report(Err(e)),
            }
            // Closed with Esc.
            if was_open && !self.launcher.open {
                self.back_to_game();
            }
            return;
        }
        if self.menu.owns(hwnd) {
            return self.menu_message(hwnd, msg, wp, x, y);
        }
        if hwnd == self.flyout.hwnd {
            return self.card_message(msg, wp, lp, x, y);
        }
        if let Some(b) = self.bars.iter().find(|b| b.sensor == Some(hwnd)) {
            if msg == WM_MOUSEMOVE {
                b.sensor_touched();
            }
            return;
        }
        let Some(b) = self.bars.iter_mut().find(|b| b.hwnd == hwnd) else { return };
        let s = &self.shared;
        match msg {
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                // 1 is the left button: released where we could not see it.
                if wp.0 & 1 == 0 {
                    report(b.cancel_drag(s));
                }
                report(b.mouse(s, Some((x, y))));
            }
            WM_MOUSELEAVE => report(b.mouse(s, None)),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP => {
                if let Some(Zone::Tray(id)) = b.zone_at(x, y) {
                    match msg {
                        WM_RBUTTONDOWN => {}
                        WM_RBUTTONUP => {
                            let top = b.top();
                            self.tray_menu(id, Some((hwnd, top)));
                        }
                        _ => tray_click(id, msg),
                    }
                    return;
                }
                match msg {
                    WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => b.press(x, y),
                    WM_LBUTTONUP => {
                        if let Some(c) = b.release(s, x, y) {
                            self.click(c, hwnd);
                        }
                    }
                    WM_RBUTTONUP if b.zone_at(x, y).is_none() => {
                        let (top, app) = (b.top(), b.app_at(x, y));
                        self.close_card();
                        self.holder = hwnd;
                        let (at, app) = match app {
                            Some((key, windows, at)) => (at, Some(self.app_info(&key, windows))),
                            None => (win::cursor().x, None),
                        };
                        report(self.menu.show_bar(&self.shared, at, top, app));
                    }
                    _ => {}
                }
            }
            // Middle click opens another window, as in Windows.
            WM_MBUTTONUP => {
                if let Some((key, ..)) = b.app_at(x, y) {
                    self.launch(&key);
                }
            }
            WM_MOUSEWHEEL => {
                // Wheel positions are in screen pixels.
                let mut p = windows::Win32::Foundation::POINT { x, y };
                let _ = unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p) };
                if b.zone_at(p.x, p.y) == Some(Zone::Volume) {
                    self.scroll_volume((wp.0 >> 16) as i16 as i32);
                }
            }
            WM_TIMER => report(b.timer(s, wp.0)),
            MSG_APPBAR if wp.0 as u32 == ABN_FULLSCREENAPP => unsafe {
                SetTimer(Some(self.control), TIMER_WINDOWS, 60, None);
            },
            _ => {}
        }
    }
}

impl App {
    fn menu_message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, x: i32, y: i32) {
        let (m, s) = (&mut self.menu, &self.shared);
        let chosen = match msg {
            WM_MOUSEMOVE => m.mouse(s, hwnd, x, y).map(|_| None),
            // Either button works, as in any Windows menu.
            WM_LBUTTONUP | WM_RBUTTONUP => Ok(m.click(s, hwnd, x, y)),
            WM_KEYDOWN => m.key(s, wp.0 as u16),
            WM_CLOSE => m.hide(s).map(|_| None),
            WM_TIMER => {
                let _ = unsafe { KillTimer(Some(hwnd), wp.0) };
                m.timer(hwnd);
                Ok(None)
            }
            _ => Ok(None),
        };
        match chosen {
            Ok(Some(action)) if self.menu_on_card => {
                match action {
                    Action::TrayOptions(id) => {
                        self.back_to_card();
                        self.app_menu = tray::AppMenu::expect(id);
                        let timer = flyout::TIMER_APP_MENU;
                        unsafe { SetTimer(Some(self.flyout.hwnd), timer, tray::AppMenu::CHECK_MS, None) };
                    }
                    Action::TrayShow(..) => {}
                    _ => self.close_card(),
                }
                let stays = matches!(action, Action::TrayShow(..));
                self.menu_action(action);
                if stays {
                    self.back_to_card();
                }
            }
            Ok(Some(action)) => self.menu_action(action),
            // Closed with Esc.
            Ok(None) if self.menu_on_card && !self.menu.open => self.back_to_card(),
            Ok(None) => {}
            Err(e) => report(Err(e)),
        }
    }

    fn menu_action(&mut self, action: Action) {
        let at = self.menu.at;
        // These bring something else to the front; after the rest, a game that
        // was in full screen gets the focus back.
        self.launcher.chose = !matches!(
            action,
            Action::Close(_)
                | Action::End(_)
                | Action::EndProcess(_)
                | Action::Pin(_)
                | Action::Unpin(_)
                | Action::TrayShow(..)
        );
        match action {
            Action::NewFolder => create_item(|dir| desktop::new_folder(dir, win::tr("Nueva carpeta", "New folder"))),
            Action::NewText => {
                create_item(|dir| desktop::new_text_file(dir, win::tr("Nuevo documento de texto", "New text document")))
            }
            Action::Paste => {
                std::thread::spawn(|| report(desktop::paste()));
            }
            Action::Terminal => {
                // Windows Terminal, or plain PowerShell where it is missing.
                let local = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_default();
                let wt = local.join("Microsoft\\WindowsApps\\wt.exe");
                let folder = desktop::folder();
                if wt.symlink_metadata().is_ok() {
                    launcher::open_with(wt.to_string_lossy().into_owned(), "-d .".into(), folder);
                } else {
                    launcher::open_with("powershell.exe".into(), String::new(), folder);
                }
            }
            Action::Refresh => desktop::refresh(),
            Action::ToggleIcons => desktop::toggle_icons(),
            Action::Display => launcher::open("ms-settings:display".into()),
            Action::Wallpaper => launcher::open("ms-settings:personalization-background".into()),
            Action::ToggleAutoHide => {
                if let Some(m) = monitors::at(at) {
                    let mut rule = self.shared.config.rule(&m.device_path, m.primary).clone();
                    rule.auto_hide = !rule.auto_hide;
                    let id = monitors::rule_id(&m.device_path, &monitors::all());
                    self.change_config(|c| c.set_rule(&m.device_path, m.primary, &id, rule));
                }
            }
            Action::ToggleGlass => self.change_config(|c| c.theme.glass = !c.theme.glass),
            Action::Studio => self.command(Command::Config),
            Action::Run(c) => launcher::open_with(c.run, c.args, desktop::folder()),
            Action::NativeMenu => desktop::native_menu(at),
            Action::Focus(h) => apps::activate(h),
            Action::Launch(target) => launcher::open(target),
            Action::Close(list) => list.into_iter().for_each(apps::close),
            Action::End(list) => {
                if !apps::end(&list) {
                    log::write("could not end a task, it may be running as administrator");
                }
            }
            Action::Pin(pin) => self.change_config(|c| {
                c.pin.retain(|p| p.key != pin.key);
                c.pin.push(pin);
            }),
            Action::Unpin(key) => self.change_config(|c| c.pin.retain(|p| p.key != key)),
            Action::TaskManager => launcher::open("taskmgr.exe".into()),
            Action::RestoreWindows => self.command(Command::Restore),
            Action::Power(c) => self.command(c),
            Action::TrayOpen(id) => match tray::owner(id) {
                // Opening a program again brings its window forward.
                Some((_, exe)) if !in_windows_folder(&exe) => {
                    let listed = self.launcher.find(&exe);
                    launcher::open(listed.unwrap_or(exe));
                }
                _ => {
                    for b in [tray::Button::LeftDown, tray::Button::LeftUp, tray::Button::LeftDouble, tray::Button::LeftUp] {
                        tray::click(id, b, at);
                    }
                }
            },
            Action::TrayShow(exe, on_bar) => {
                self.change_config(|c| c.tray.set(&exe, on_bar));
                self.shared.status.update_tray(&self.shared.gfx, &self.shared.config.tray);
                self.status_changed();
            }
            Action::TrayOptions(id) => {
                tray::click(id, tray::Button::RightDown, at);
                tray::click(id, tray::Button::RightUp, at);
            }
            Action::EndProcess(pid) => {
                if !apps::end_process(pid) {
                    log::write("could not end a background program, it may be running as administrator");
                }
            }
        }
    }

    fn change_config(&mut self, change: impl FnOnce(&mut Config)) {
        let mut config = self.shared.config.clone();
        change(&mut config);
        match config.save(&config_path()) {
            Ok(()) => self.reload(),
            Err(e) => log::write(&format!("could not save the settings: {e}")),
        }
    }

    fn card_message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM, x: i32, y: i32) {
        let (f, s) = (&mut self.flyout, &self.shared);
        match msg {
            WM_MOUSEMOVE => {
                track_leave(f.hwnd);
                report(f.mouse(s, Some((x, y))));
            }
            WM_MOUSELEAVE => report(f.mouse(s, None)),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP => {
                if let Some(id) = f.icon_at(s, x, y) {
                    match msg {
                        WM_RBUTTONDOWN => {}
                        WM_RBUTTONUP => self.tray_menu(id, None),
                        _ => tray_click(id, msg),
                    }
                    if msg == WM_LBUTTONUP {
                        self.close_card();
                    }
                    return;
                }
                match msg {
                    WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => report(f.press(s, x, y)),
                    WM_LBUTTONUP => {
                        let page = match f.click(s, x, y) {
                            Some(Hit::Mixer) => return self.toggle_mixer(),
                            Some(Hit::Connect(profile)) => return s.status.network_monitor.connect(profile),
                            Some(Hit::SoundSettings) => "ms-settings:sound",
                            Some(Hit::NetworkSettings) => "ms-settings:network-status",
                            // Windows asks for the password of new networks.
                            Some(Hit::WindowsNetworks) => "ms-availablenetworks:",
                            Some(Hit::Icon(_)) | None => return,
                        };
                        self.close_card();
                        launcher::open(page.into());
                    }
                    _ => {}
                }
            }
            WM_MOUSEWHEEL => {
                let delta = (wp.0 >> 16) as i16 as i32;
                match f.wheel(s, delta) {
                    Wheel::Volume => self.scroll_volume(delta),
                    Wheel::Mixer => self.toggle_mixer(),
                    Wheel::Nothing => {}
                }
            }
            // Escape
            WM_KEYDOWN if wp.0 == 0x1B => self.close_card(),
            WM_CLOSE => self.close_card(),
            WM_TIMER if wp.0 == flyout::TIMER_APP_MENU => self.check_app_menu(),
            WM_TIMER if wp.0 == flyout::TIMER_REFRESH => match f.open {
                Some(Card::Network) => s.status.network_monitor.look_around(false),
                Some(Card::Volume) if f.mixer_open() => self.fill_mixer(),
                _ => {
                    let _ = unsafe { KillTimer(Some(f.hwnd), wp.0) };
                }
            },
            WM_TIMER => {
                let _ = unsafe { KillTimer(Some(f.hwnd), wp.0) };
                if f.open.is_none() {
                    win::show(f.hwnd, false);
                }
            }
            _ => {}
        }
        let _ = lp;
    }
}

/// Parts of Windows itself, which are neither opened nor ended like the rest.
fn in_windows_folder(exe: &str) -> bool {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()).to_lowercase();
    exe.to_lowercase().starts_with(&format!("{windows}\\"))
}

/// Off the main thread: a desktop on OneDrive or a network can be slow.
fn create_item(make: impl FnOnce(&std::path::Path) -> std::io::Result<std::path::PathBuf> + Send + 'static) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let Some(dir) = desktop::folder() else { return };
        match make(&dir) {
            Ok(path) => report(desktop::rename(&path)),
            Err(e) => log::write(&format!("could not create an item on the desktop: {e}")),
        }
    });
}

fn track_leave(hwnd: HWND) {
    let mut t = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    let _ = unsafe { TrackMouseEvent(&mut t) };
}

fn tray_click(id: u64, msg: u32) {
    let button = match msg {
        WM_LBUTTONDOWN => tray::Button::LeftDown,
        WM_LBUTTONDBLCLK => tray::Button::LeftDouble,
        WM_LBUTTONUP => tray::Button::LeftUp,
        WM_RBUTTONDOWN => tray::Button::RightDown,
        _ => tray::Button::RightUp,
    };
    tray::click(id, button, win::cursor());
}

/// A failed frame is logged, never fatal.
fn report(r: Result<()>) {
    if let Err(e) = r {
        log::write(&format!("ui: {e}"));
    }
}

unsafe extern "system" fn on_cloak(_: HWINEVENTHOOK, _: u32, _: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 {
        let _ = unsafe { PostMessageW(Some(CONTROL.get()), MSG_WINDOWS, WPARAM(0), LPARAM(0)) };
    }
}

fn shut_down() {
    // Take the app out first: destroying windows sends messages back to us.
    let app = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.take()));
    if let Some(mut app) = app {
        tray::stop();
        app.watcher = None;
        app.start_watch = None;
        app.bars.clear();
        let restored = taskbar::restore();
        log::write(&format!("quit, restored: {restored}"));
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let control = CONTROL.get();
    match msg {
        WM_CLOSE if hwnd == control => {
            shut_down();
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        WM_ENDSESSION if hwnd == control && wp.0 != 0 => {
            shut_down();
            return LRESULT(0);
        }
        // Sent while we are inside another handler, so it has to wait.
        WM_ACTIVATE if wp.0 as u32 & 0xFFFF == WA_INACTIVE => {
            let _ = unsafe { PostMessageW(Some(control), MSG_DEACTIVATED, WPARAM(hwnd.0 as usize), LPARAM(0)) };
        }
        WM_MOUSEACTIVATE if hwnd != control => {
            let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
            if ex & WS_EX_NOACTIVATE.0 != 0 {
                return LRESULT(MA_NOACTIVATE as isize);
            }
        }
        m if hwnd == control && m != 0 && m == SHELL_HOOK.get() => {
            let _ = unsafe { PostMessageW(Some(control), MSG_WINDOWS, WPARAM(0), LPARAM(0)) };
            return LRESULT(0);
        }
        _ => {}
    }

    let ours = matches!(
        msg,
        WM_KEYDOWN | WM_CHAR | WM_HOTKEY | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_CLOSE | WM_TIMER
            | WM_DISPLAYCHANGE | MSG_LAUNCHER | MSG_REPLY | MSG_APPBAR | MSG_DEACTIVATED | MSG_WINDOWS
            | MSG_AUDIO | MSG_NETWORK | MSG_TRAY | MSG_RELOAD | MSG_MENU | MSG_START | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONUP | WM_MOUSEWHEEL
    ) || (msg != 0 && msg == TASKBAR_CREATED.get());
    if ours {
        let busy = APP.with(|a| match a.try_borrow_mut() {
            Ok(mut a) => {
                if let Some(app) = a.as_mut() {
                    app.message(hwnd, msg, wp, lp);
                }
                false
            }
            Err(_) => true,
        });
        // Arrived while another handler was running: try again afterwards.
        if busy {
            let _ = unsafe { PostMessageW(Some(hwnd), msg, wp, lp) };
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
