//! Owns every window and routes messages between them.

use crate::{
    bar::{Bar, Click},
    flyout::{self, Card, Flyout, Hit, MixerRow, Wheel},
    guard,
    launcher::{self, Command, Launcher},
    log,
    menu::{Action, AppInfo, Menu},
    peek::{self, Peek},
    status::{Part, Status, Zone},
    studio,
    win,
};
use shell_core::{
    config::{Config, Extra, GameMode, Motion, Pin, StartIcon},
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
use win_hooks::{apps, bluetooth, clock, desktop, games, keyboard, media, monitors, mouse, network, taskbar, tray};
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
            Shell::{ABN_FULLSCREENAPP, ABN_POSCHANGED},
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
const MSG_BLUETOOTH: u32 = WM_APP + 21;
const MSG_MEDIA: u32 = WM_APP + 22;
const MSG_BRIGHTNESS: u32 = WM_APP + 23;

/// What Status::configure answers with.
const STATUS_MESSAGES: [u32; 3] = [MSG_BLUETOOTH, MSG_MEDIA, MSG_BRIGHTNESS];

const TIMER_CLOCK: usize = 1;
const TIMER_WINDOWS: usize = 2;
const TIMER_REBUILD: usize = 3;
const TIMER_TRAY: usize = 4;
const TIMER_GAMES: usize = 5;
const TIMER_FRONT: usize = 6;
const TIMER_BACK: usize = 7;
const TIMER_LOCK: usize = 8;
const TIMER_SPACE: usize = 9;

const ICON_PX: u32 = 64;

/// What bars and the launcher need but do not own.
pub struct Shared {
    pub gfx: Gfx,
    pub config: Config,
    pub loader: Loader,
    pub status: Status,
    /// `None` means the shell had no icon for that key.
    pub icons: HashMap<String, Option<Bitmap>>,
    /// Picture of the song, and which one it is.
    pub cover: Option<Bitmap>,
    cover_id: u64,
    wanted: RefCell<HashSet<String>>,
}

impl Shared {
    pub fn accent(&self) -> Rgba {
        let (r, g, b) = self.config.theme.accent_rgb();
        (r, g, b, 1.0)
    }

    /// Colors, font and speed of everything that is drawn.
    fn dress(&mut self) {
        let theme = &self.config.theme;
        self.gfx.time_scale = self.config.motion.duration();
        self.gfx.font = theme.font.as_str().into();
        self.gfx.ink = theme.text_rgb();
        self.gfx.paper = theme.background_rgb();
    }

    /// Picture of `size` pixels for the button that opens the launcher: `None` if it is drawn,
    /// `Some(None)` while it loads.
    pub fn start_picture(&self, size: u32) -> Option<Option<Bitmap>> {
        let launcher = &self.config.launcher;
        let ink = self.config.theme.text_rgb();
        let (key, request) = match launcher.icon {
            StartIcon::Onyx => {
                let key = format!("start:logo:{size}:{ink:?}");
                (key.clone(), Request::Logo { key, ink, size })
            }
            StartIcon::Image if !launcher.image.is_empty() => {
                let key = format!("start:{size}:{}", launcher.image);
                (key.clone(), Request::Picture { key, path: launcher.image.clone(), size })
            }
            _ => return None,
        };
        if self.wanted.borrow_mut().insert(key.clone()) {
            self.loader.request(request);
        }
        match self.icons.get(&key) {
            None => Some(None),
            Some(None) => None,
            Some(Some(bmp)) => Some(Some(bmp.clone())),
        }
    }

    /// The user's photo for the launcher, once it is loaded.
    pub fn photo(&self) -> Option<Bitmap> {
        let path = &self.config.launcher.photo;
        if path.is_empty() {
            return None;
        }
        let key = format!("photo:{path}");
        if self.wanted.borrow_mut().insert(key.clone()) {
            self.loader.request(Request::Photo { key: key.clone(), path: path.clone() });
        }
        self.icons.get(&key).cloned().flatten()
    }

    /// Asks for the picture of the song if it is another one.
    fn want_cover(&mut self) {
        let song = self.status.song().unwrap_or_default();
        if song.cover == self.cover_id {
            return;
        }
        self.cover_id = song.cover;
        match media::cover().filter(|_| song.cover != 0) {
            // The old one stays until the new one is ready.
            Some(file) => self.loader.request(Request::Cover { key: cover_key(song.cover), file, spotify: song.is_spotify() }),
            None => self.cover = None,
        }
    }

    /// Asks for an icon once; it arrives later as a message.
    pub fn want_icon(&self, key: &str, sources: Vec<String>) {
        if self.wanted.borrow_mut().insert(key.to_string()) {
            let sources = sources.iter().map(|s| shell_core::versions::current(s)).collect();
            self.loader.request(Request::Icon { key: key.to_string(), sources });
        }
    }
}

fn cover_key(id: u64) -> String {
    format!("cover:{id}")
}

struct App {
    control: HWND,
    shared: Shared,
    bars: Vec<Bar>,
    launcher: Launcher,
    flyout: Flyout,
    menu: Menu,
    peek: Peek,
    /// When the card last closed. Clicking its button closes it first, by
    /// taking the focus away, and must not open it again.
    flyout_closed: std::time::Instant,
    /// Menu that a program opened for its icon of the card, which waits behind.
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
    /// The next tick of the clock starts a minute.
    next_minute: bool,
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
        lang::choose(config.language);
        let mut shared = Shared {
            gfx: Gfx::new()?,
            config,
            loader: Loader::new(control, MSG_REPLY, ICON_PX),
            status: Status::new(control, MSG_AUDIO, MSG_NETWORK),
            icons: HashMap::new(),
            cover: None,
            cover_id: 0,
            wanted: RefCell::default(),
        };
        shared.dress();
        shared.status.configure(&shared.config, control, STATUS_MESSAGES);
        let launcher = Launcher::new(&shared)?;
        let flyout = Flyout::new(&shared)?;
        let menu = Menu::new(&shared)?;
        let peek = Peek::new(&shared)?;
        shared.loader.request(Request::Apps);
        let mut app = App {
            control,
            shared,
            bars: Vec::new(),
            launcher,
            flyout,
            menu,
            peek,
            flyout_closed: std::time::Instant::now(),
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
            next_minute: true,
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
        // The glass of the bars has to notice these at once.
        for (first, last) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND)] {
            let _ = SetWinEventHook(first, last, None, Some(on_cloak), 0, 0, WINEVENT_OUTOFCONTEXT);
        }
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
        self.tick(true);
        self.check_space_soon();
    }

    /// Once Explorer has finished moving things around.
    fn check_space_soon(&self) {
        unsafe { SetTimer(Some(self.control), TIMER_SPACE, 1200, None) };
    }

    /// The mouse is over an app of a bar, or over none.
    fn rest_on(&mut self, bar: HWND, app: Option<(String, Vec<HWND>, i32)>) {
        if !self.shared.config.previews.enabled || self.flyout.open.is_some() || self.menu.open {
            return;
        }
        let target = app.map(|(key, windows, x)| peek::Target { key, windows, x, bar });
        if target.is_some() && self.peek.open.is_none() {
            if let Some(m) = self.shared.status.media.as_ref().filter(|_| self.shared.config.previews.music) {
                m.look();
            }
        }
        if self.peek.over(target) {
            self.open_peek();
        }
    }

    fn open_peek(&mut self) {
        let Some(t) = self.peek.waiting() else { return };
        let Some(b) = self.bars.iter().find(|b| b.hwnd == t.bar) else { return };
        let (top, rect, scale) = (b.top(), b.monitor.rect, b.monitor.scale);
        let song = self.song_of(&t.key);
        report(self.peek.show(&self.shared, t, song, top, rect, scale));
    }

    /// What an app of the bar is playing, if the user wants to see it.
    fn song_of(&self, key: &str) -> Option<media::Player> {
        if !self.shared.config.previews.music || self.shared.status.media.is_none() {
            return None;
        }
        let w = self.windows.iter().find(|w| w.group() == key);
        let (id, exe) = w.map_or((Some(key), key), |w| (w.app_id.as_deref(), w.exe.as_str()));
        media::players().into_iter().find(|p| p.is_from(id, exe) || p.is_from(Some(key), key))
    }

    fn peek_message(&mut self, msg: u32, wp: WPARAM, x: i32, y: i32) {
        let s = &self.shared;
        match msg {
            WM_MOUSEMOVE => {
                track_leave(self.peek.hwnd);
                report(self.peek.mouse(s, Some((x, y))));
            }
            WM_MOUSELEAVE => report(self.peek.mouse(s, None)),
            WM_LBUTTONUP | WM_MBUTTONUP => match self.peek.click(x, y) {
                Some(peek::Hit::Song(c)) => {
                    if let (Some(m), Some(app)) = (&s.status.media, self.peek.player()) {
                        m.order_to(app, c);
                    }
                }
                Some(peek::Hit::Close(h)) => {
                    apps::close(h);
                    report(self.peek.hide(s));
                }
                // The middle button closes, as on the taskbar of Windows.
                Some(peek::Hit::Focus(h)) => {
                    if msg == WM_MBUTTONUP { apps::close(h) } else { apps::activate(h) }
                    report(self.peek.hide(s));
                }
                None => {}
            },
            WM_TIMER => {
                let _ = unsafe { KillTimer(Some(self.peek.hwnd), wp.0) };
                match wp.0 {
                    peek::TIMER_OPEN => self.open_peek(),
                    peek::TIMER_CLOSE => report(self.peek.hide(s)),
                    _ if self.peek.open.is_none() => win::show(self.peek.hwnd, false),
                    _ => {}
                }
            }
            _ => {}
        }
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
            b.keep_space();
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
        h == self.launcher.hwnd || h == self.flyout.hwnd || h == self.peek.hwnd || self.menu.owns(h) || self.bars.iter().any(|b| b.hwnd == h)
    }

    fn tick(&mut self, minute: bool) {
        let (wait, next_minute) = clock::next(&self.shared.config.clock);
        // The timer that is due then knows what it was set for.
        self.next_minute = next_minute;
        unsafe { SetTimer(Some(self.control), TIMER_CLOCK, wait, None) };
        if minute {
            self.shared.status.poll();
        }
        for b in &mut self.bars {
            if minute {
                report(b.update_status(&self.shared));
            }
            report(b.tick(&self.shared, minute));
        }
    }

    fn status_changed(&mut self) {
        for b in &mut self.bars {
            report(b.update_status(&self.shared));
        }
        report(self.flyout.paint(&self.shared));
        if self.launcher.open {
            report(self.launcher.paint_board(&self.shared));
        }
    }

    fn song_changed(&mut self) {
        for b in &mut self.bars {
            report(b.update_song(&self.shared));
        }
        if matches!(self.flyout.open, Some(Card::Control | Card::Song)) {
            report(self.flyout.paint(&self.shared));
        }
        if self.launcher.open {
            report(self.launcher.paint_board(&self.shared));
        }
    }

    fn song_order(&self, c: media::Command) {
        if let Some(m) = &self.shared.status.media {
            m.order(c);
        }
    }

    /// Brings the program that is playing to the front, or opens it again if it
    /// is hidden next to the clock.
    fn open_player(&self) {
        let app = media::state().app;
        let is_it = |w: &&apps::AppWindow| {
            let program = w.exe.rsplit('\\').next().unwrap_or_default();
            w.app_id.as_deref() == Some(app.as_str()) || program.eq_ignore_ascii_case(&app)
        };
        if let Some(w) = self.windows.iter().find(is_it) {
            apps::activate(w.hwnd);
        } else if app.to_lowercase().contains("spotify") {
            launcher::open("spotify:".into());
        } else if app.contains('!') {
            launcher::open(format!("{APPS_FOLDER}{app}"));
        }
    }

    /// What the control panel shows, for the display of `bar`.
    fn fill_panel(&mut self, bar: HWND) {
        let Some(screen) = self.bars.iter().find(|b| b.hwnd == bar).map(|b| b.monitor.handle) else { return };
        self.flyout.screen = screen;
        self.flyout.read_light();
        self.flyout.set_network(network::state());
        self.flyout.set_bluetooth(bluetooth::state());
        if let Some(b) = &self.shared.status.brightness {
            b.refresh(screen);
        }
        if let Some(b) = &self.shared.status.bluetooth {
            b.refresh();
        }
    }

    /// From the control panel to the whole card of one of its parts.
    fn turn_card(&mut self, card: Card) {
        if card == Card::Network {
            self.shared.status.network_monitor.look_around(true);
        }
        report(self.flyout.turn_to(&self.shared, card));
        if matches!(card, Card::Network | Card::Bluetooth) {
            unsafe { SetTimer(Some(self.flyout.hwnd), flyout::TIMER_REFRESH, 2500, None) };
        }
    }

    fn close_card(&mut self) {
        if self.flyout.open.is_some() {
            self.flyout_closed = std::time::Instant::now();
        }
        self.app_menu = None;
        report(self.flyout.hide(&self.shared));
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
            let wait = match card {
                Card::Network | Card::Bluetooth => 2500,
                Card::Song => 1000,
                _ => return,
            };
            unsafe { SetTimer(Some(self.flyout.hwnd), flyout::TIMER_REFRESH, wait, None) };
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

    /// The menu of a background program is its own, as in Windows. The card
    /// stays behind it if the icon was there.
    fn tray_menu(&mut self, id: u64, on_card: bool) {
        if on_card {
            self.app_menu = tray::AppMenu::expect(id);
            unsafe { SetTimer(Some(self.flyout.hwnd), flyout::TIMER_APP_MENU, tray::AppMenu::CHECK_MS, None) };
        } else {
            self.close_card();
        }
        tray_click(id, WM_RBUTTONDOWN);
        tray_click(id, WM_RBUTTONUP);
    }

    /// A button the user added next to the clock.
    fn extra(&mut self, e: Extra, x: i32, bar: HWND) {
        let page = match e {
            Extra::Bluetooth => {
                if let Some(b) = &self.shared.status.bluetooth {
                    b.refresh();
                }
                self.flyout.set_bluetooth(bluetooth::state());
                return self.open_card(Card::Bluetooth, x, bar);
            }
            Extra::Power => {
                let Some(top) = self.bars.iter().find(|b| b.hwnd == bar).map(|b| b.top()) else { return };
                self.close_card();
                self.holder = bar;
                return report(self.menu.show_power(&self.shared, x, top));
            }
            Extra::Control => {
                self.fill_panel(bar);
                return self.open_card(Card::Control, x, bar);
            }
            Extra::Desktop => return desktop::show_desktop(),
            Extra::Screenshot => "ms-screenclip:",
            Extra::Settings => "ms-settings:",
            Extra::Tasks => "taskmgr.exe",
            Extra::Battery => "ms-settings:powersleep",
        };
        launcher::open(page.into());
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
                    if key.starts_with("cover:") {
                        // Skipped songs can still be arriving.
                        if key == cover_key(self.shared.cover_id) {
                            self.shared.cover = bmp;
                            self.song_changed();
                        }
                        continue;
                    }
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
                Zone::Extra(e) => self.extra(e, x, bar),
                Zone::Player(Part::Body) => {
                    self.flyout.read_sound(&self.shared);
                    self.open_card(Card::Song, x, bar);
                }
                Zone::Player(Part::Button(c)) => self.song_order(c),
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
        let old = std::mem::replace(&mut self.shared.config, config);
        let new = &self.shared.config;
        let clock_changed = new.clock != old.clock;
        let theme_changed = new.theme != old.theme;
        let looks_changed = lang::choose(new.language)
            || theme_changed
            || clock_changed
            || new.status != old.status
            || new.player != old.player
            || new.launcher != old.launcher;
        self.shared.dress();
        self.shared.status.configure(&self.shared.config, self.control, STATUS_MESSAGES);
        self.shared.want_cover();
        report(self.peek.hide(&self.shared));
        if looks_changed {
            report(self.launcher.refresh(&self.shared));
        }
        if theme_changed && self.flyout.open.is_some() {
            report(self.flyout.redress(&self.shared));
        }
        if self.shared.config.tray != old.tray {
            self.shared.status.update_tray(&self.shared.gfx, &self.shared.config.tray);
            self.status_changed();
        }

        let mut bars = std::mem::take(&mut self.bars);
        for m in monitors::all() {
            let rule = self.shared.config.rule(&m.device_path, m.primary).clone();
            let old = bars.iter().position(|b| b.monitor.handle == m.handle).map(|i| bars.remove(i));
            match old {
                Some(mut b) if b.accepts(&rule) => {
                    b.set_stretch(rule.stretch);
                    if looks_changed {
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
        self.check_space_soon();
        if clock_changed {
            // Seconds need the clock to run faster, or no longer.
            self.tick(false);
        }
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
                self.change_config(|c| c.motion = Motion { speed, custom: None });
            }
            Command::Config => studio::open(),
            Command::Lock => {
                let _ = unsafe { LockWorkStation() };
            }
            Command::Sleep => win::sleep(),
            // Without forcing: programs with unsaved work can still ask.
            Command::Restart => win::shutdown(&["/r", "/t", "0"]),
            Command::Shutdown => win::shutdown(&["/s", "/hybrid", "/t", "0"]),
            Command::SignOut => win::shutdown(&["/l"]),
            Command::Song(c) => self.song_order(c),
            Command::Player => self.open_player(),
            Command::Open(what) => launcher::open(what.target().into()),
            Command::Theme(p) => self.change_config(|c| p.apply(&mut c.theme)),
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
                }
            }
            // It stays behind the menu of one of its icons.
            MSG_DEACTIVATED if self.app_menu.is_some() => {}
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
                } else if matches!(self.flyout.open, Some(Card::Network | Card::Control)) {
                    report(self.flyout.paint(&self.shared));
                }
            }
            MSG_BLUETOOTH => {
                self.flyout.set_bluetooth(bluetooth::state());
                self.status_changed();
            }
            MSG_MEDIA => {
                self.shared.want_cover();
                self.song_changed();
                if let Some(key) = self.peek.open.as_ref().map(|t| t.key.clone()) {
                    let song = self.song_of(&key);
                    report(self.peek.set_song(&self.shared, song));
                    if let Some(m) = &self.shared.status.media {
                        m.look();
                    }
                }
            }
            MSG_BRIGHTNESS => {
                self.flyout.read_light();
                if self.flyout.open == Some(Card::Control) {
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
                        let minute = self.next_minute;
                        self.tick(minute);
                        if minute {
                            keyboard::renew();
                            mouse::renew();
                            // In case the studio closed without saying so.
                            self.preview();
                        }
                    }
                    TIMER_LOCK => apps::lock_front(),
                    TIMER_SPACE => self.bars.iter_mut().for_each(Bar::keep_space),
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
                    TIMER_WINDOWS => {
                        self.refresh();
                        for b in &self.bars {
                            report(b.stir(&self.shared));
                        }
                    }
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
        let previewed = self.peek.open.as_ref().map(|t| t.bar);
        let mut ended = false;
        for b in &mut self.bars {
            b.pinned = (held && b.hwnd == self.holder) || previewed == Some(b.hwnd);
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
                WM_MOUSEWHEEL => l.wheel(s, (wp.0 >> 16) as i16 as i32).map(|_| None),
                WM_TIMER if wp.0 == launcher::TIMER_WIDGETS && l.open => l.tick(s).map(|_| None),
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
        if hwnd == self.peek.hwnd {
            return self.peek_message(msg, wp, x, y);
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
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONUP) {
            let key = self.bars.iter().find(|b| b.hwnd == hwnd).and_then(|b| b.app_at(x, y)).map(|a| a.0);
            report(self.peek.dismiss(&self.shared, key));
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
                let app = b.app_at(x, y).filter(|_| wp.0 & 1 == 0);
                self.rest_on(hwnd, app);
            }
            WM_MOUSELEAVE => {
                report(b.mouse(s, None));
                self.rest_on(hwnd, None);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP => {
                if let Some(Zone::Tray(id)) = b.zone_at(x, y) {
                    match msg {
                        WM_RBUTTONDOWN => {}
                        WM_RBUTTONUP => self.tray_menu(id, false),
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
                if matches!(b.zone_at(p.x, p.y), Some(Zone::Volume | Zone::Extra(Extra::Control))) {
                    self.scroll_volume((wp.0 >> 16) as i16 as i32);
                }
            }
            WM_TIMER => report(b.timer(s, wp.0)),
            MSG_APPBAR if wp.0 as u32 == ABN_FULLSCREENAPP => unsafe {
                SetTimer(Some(self.control), TIMER_WINDOWS, 60, None);
            },
            MSG_APPBAR if wp.0 as u32 == ABN_POSCHANGED => self.check_space_soon(),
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
            Ok(Some(action)) => self.menu_action(action),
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
                | Action::Pin(_)
                | Action::Unpin(_)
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
                        WM_RBUTTONUP => self.tray_menu(id, true),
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
                            Some(Hit::Open(card)) => return self.turn_card(card),
                            Some(Hit::Song(c)) => return self.song_order(c),
                            Some(Hit::Theme(p)) => return self.change_config(|c| p.apply(&mut c.theme)),
                            Some(Hit::Player) => {
                                self.close_card();
                                return self.open_player();
                            }
                            Some(Hit::Studio) => {
                                self.close_card();
                                return self.command(Command::Config);
                            }
                            Some(Hit::Bluetooth(on)) => {
                                if let Some(b) = &s.status.bluetooth {
                                    b.turn(on);
                                }
                                return;
                            }
                            Some(Hit::BluetoothSettings) => "ms-settings:bluetooth",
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
                Some(Card::Bluetooth) => {
                    if let Some(b) = &s.status.bluetooth {
                        b.refresh();
                    }
                }
                Some(Card::Volume) if f.mixer_open() => self.fill_mixer(),
                Some(Card::Song) => {
                    f.read_sound(s);
                    report(f.paint(s));
                }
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
        // Miniatures: the card below is what has to react.
        WM_NCHITTEST if win::is_let_through(hwnd) => return LRESULT(HTTRANSPARENT as isize),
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
            | MSG_AUDIO | MSG_NETWORK | MSG_TRAY | MSG_RELOAD | MSG_MENU | MSG_START | MSG_BLUETOOTH | MSG_MEDIA | MSG_BRIGHTNESS | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONUP | WM_MOUSEWHEEL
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

#[cfg(test)]
mod tests {
    use super::*;

    const START_ICONS: [StartIcon; 7] = [
        StartIcon::Onyx,
        StartIcon::Dots,
        StartIcon::Windows,
        StartIcon::Grid,
        StartIcon::Ring,
        StartIcon::Home,
        StartIcon::Search,
    ];

    /// Draws the bar in each style and the control panel to raw files in the
    /// folder `ONYX_SHOTS`, with the settings in `ONYX_LOOKS`. Nothing shows up
    /// on any display.
    #[test]
    #[ignore]
    fn draws_to_files() {
        unsafe extern "system" fn plain(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let text = std::fs::read_to_string(std::env::var("ONYX_LOOKS").unwrap()).unwrap();
        let dir = std::path::PathBuf::from(std::env::var("ONYX_SHOTS").unwrap());
        let config = Config::parse(&text).unwrap();
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            win::register(Some(plain)).unwrap();
            let control = win::create(w!("Onyx shots"), WS_EX_TOOLWINDOW, RECT::default()).unwrap();
            lang::choose(config.language);
            let mut s = Shared {
                gfx: Gfx::new().unwrap(),
                config,
                loader: Loader::new(control, MSG_REPLY, ICON_PX),
                status: Status::new(control, MSG_AUDIO, MSG_NETWORK),
                icons: HashMap::new(),
                cover: None,
                cover_id: 0,
                wanted: RefCell::default(),
            };
            s.dress();
            s.status.configure(&s.config, control, STATUS_MESSAGES);
            for p in &s.config.pin {
                s.want_icon(&p.key, vec![p.target.clone(), p.key.clone()]);
            }
            [42, 48].into_iter().for_each(|size| drop(s.start_picture(size)));
            let start = std::time::Instant::now();
            while start.elapsed().as_millis() < 2500 {
                s.want_cover();
                while let Ok(Reply::Icon { key, size, pixels }) = s.loader.rx.try_recv() {
                    let bmp = (!pixels.is_empty()).then(|| s.gfx.bitmap(&pixels, size, size).unwrap());
                    if key.starts_with("cover:") { s.cover = bmp } else { drop(s.icons.insert(key, bmp)) }
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let save = |name: &str, (w, h, pixels): (u32, u32, Vec<u8>)| {
                std::fs::write(dir.join(format!("{name}_{w}x{h}.raw")), pixels).unwrap();
            };
            use shell_core::config::{BarRule, Style};
            // Far away from every display.
            let rect = RECT { left: -30_000, top: -30_000, right: -27_600, bottom: -28_650 };
            for (name, style, h) in [("dock", Style::Dock, 56.0), ("capsule", Style::Capsule, 56.0), ("edge", Style::Edge, 44.0)] {
                for player in [false, true] {
                    s.config.player.enabled = player;
                    let m = monitors::Monitor { handle: Default::default(), device_path: String::new(), rect, primary: false, scale: 1.5 };
                    let rule = BarRule { style, height: h, icon_size: h - 24.0, auto_hide: true, ..Default::default() };
                    let mut bar = Bar::new(&s, m, rule, MSG_APPBAR).unwrap();
                    bar.update(&s, &[], HWND::default()).unwrap();
                    let (w, h) = bar.size();
                    save(&format!("{name}{}", player as u8), s.gfx.snapshot(w, h, 1.5, |c| bar.picture(&s, c)).unwrap());
                }
            }
            s.config.player.enabled = false;
            for (i, icon) in START_ICONS.into_iter().enumerate() {
                s.config.launcher.icon = icon;
                for (name, scale, style, h, n) in [("main", 1.0, Style::Dock, 56.0, 32.0), ("side", 1.0, Style::Edge, 44.0, 26.0), ("big", 1.5, Style::Dock, 56.0, 32.0)] {
                    let m = monitors::Monitor { handle: Default::default(), device_path: String::new(), rect, primary: false, scale };
                    let rule = BarRule { style, height: h, icon_size: n, auto_hide: true, ..Default::default() };
                    let mut bar = Bar::new(&s, m, rule, MSG_APPBAR).unwrap();
                    bar.update(&s, &[], HWND::default()).unwrap();
                    let (w, h) = bar.size();
                    let _ = s.gfx.snapshot(w, h, scale, |c| bar.picture(&s, c)).unwrap();
                    while let Ok(Reply::Icon { key, size, pixels }) = s.loader.rx.recv_timeout(std::time::Duration::from_millis(250)) {
                        s.icons.insert(key, s.gfx.bitmap(&pixels, size, size).ok());
                    }
                    save(&format!("start-{name}-{i}"), s.gfx.snapshot(w, h, scale, |c| bar.picture(&s, c)).unwrap());
                }
            }
            let mut l = Launcher::new(&s).unwrap();
            s.loader.request(Request::Apps);
            use shell_core::{
                board::{self, Card, Widget},
                config::Home,
            };
            let wait = |s: &mut Shared, l: &mut Launcher, ms: u128| {
                let start = std::time::Instant::now();
                while start.elapsed().as_millis() < ms {
                    match s.loader.rx.recv_timeout(std::time::Duration::from_millis(30)) {
                        Ok(Reply::Apps(list)) => l.set_apps(s, list).unwrap(),
                        Ok(Reply::Icon { key, size, pixels }) => {
                            let bmp = (!pixels.is_empty()).then(|| s.gfx.bitmap(&pixels, size, size).unwrap());
                            s.icons.insert(key, bmp);
                        }
                        Err(_) => {}
                    }
                }
            };
            wait(&mut s, &mut l, 1500);
            let place = shell_core::config::Place { name: "Madrid, España".into(), latitude: 40.42, longitude: -3.7 };
            win_hooks::weather::refresh(&place, control, MSG_REPLY, 0);
            let all = Widget::ALL.to_vec();
            let looks = [
                ("used0", Home::Used, vec![], 900.0, "", 0.0),
                ("used3", Home::Used, vec![Widget::Clock, Widget::Weather, Widget::Music], 900.0, "", 0.0),
                ("list5", Home::List, all.clone(), 1300.0, "", 300.0),
                ("list0", Home::List, vec![], 900.0, "", 0.0),
                ("all1", Home::All, vec![Widget::Clock], 900.0, "", 200.0),
                ("pins2", Home::Pinned, vec![Widget::Calendar, Widget::System], 560.0, "", 0.0),
                ("search0", Home::Search, vec![], 900.0, "", 0.0),
                ("search4", Home::Search, all[..4].to_vec(), 900.0, "", 0.0),
                ("typed", Home::Search, all, 900.0, "c", 0.0),
            ];
            for (name, home, widgets, room, typed, scroll) in looks {
                let mut cards: Vec<Card> = Vec::new();
                widgets.into_iter().for_each(|k| board::add(&mut cards, k));
                (s.config.launcher.home, s.config.launcher.cards) = (home, cards);
                s.config.launcher.note = "Comprar pan\nLlamar al dentista el martes por la tarde".into();
                s.config.launcher.countdown_name = "Verano".into();
                s.config.launcher.countdown_date = "2027-06-21".into();
                s.config.launcher.photo = std::env::var("ONYX_PHOTO").unwrap_or_default();
                s.config.launcher.place = Some(place.clone());
                l.pretend(&s, room, typed, scroll).unwrap();
                // Changing the settings must not leave old cards behind.
                let layers = l.layers();
                for _ in 0..3 {
                    l.refresh(&s).unwrap();
                    l.pretend(&s, room, typed, scroll).unwrap();
                    assert_eq!(l.layers(), layers, "{name}");
                }
                s.gfx.snapshot(640.0, 10.0, 1.0, |c| l.picture(&s, c)).unwrap();
                wait(&mut s, &mut l, 900);
                let h = l.pretend(&s, room, typed, scroll).unwrap();
                save(&format!("launcher-{name}"), s.gfx.snapshot(640.0, h, 1.0, |c| l.picture(&s, c)).unwrap());
            }
            let mut card = Flyout::new(&s).unwrap();
            card.set_network(network::state());
            card.set_bluetooth(bluetooth::state());
            let mut peek = Peek::new(&s).unwrap();
            let playing = media::Player { app: "Brave".into(), title: "Una canción".into(), artist: "Alguien".into(), playing: true };
            let key = s.config.pin[0].key.clone();
            save("peek", s.gfx.snapshot(440.0, 230.0, 1.5, |c| peek.picture(&s, c, &key, &["Una web - Brave", "Otra ventana con un título muy largo - Brave"], Some(playing))).unwrap());
            save("song", s.gfx.snapshot(300.0, 512.0, 1.5, |c| card.song_picture(&s, c)).unwrap());
            save("panel", s.gfx.snapshot(340.0, 420.0, 1.5, |c| card.picture(&s, c)).unwrap());
        }
    }

    /// Shows the preview of a few open windows on the last display for a moment,
    /// without the mouse or the focus.
    #[test]
    #[ignore]
    fn shows_a_preview() {
        unsafe extern "system" fn plain(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        unsafe {
            use windows::Win32::UI::HiDpi::*;
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            win::register(Some(plain)).unwrap();
            let control = win::create(w!("Onyx looks"), WS_EX_TOOLWINDOW, RECT::default()).unwrap();
            let mut s = Shared {
                gfx: Gfx::new().unwrap(),
                config: Config::default(),
                loader: Loader::new(control, MSG_REPLY, ICON_PX),
                status: Status::new(control, MSG_AUDIO, MSG_NETWORK),
                icons: HashMap::new(),
                cover: None,
                cover_id: 0,
                wanted: RefCell::default(),
            };
            s.dress();
            let m = monitors::all().into_iter().min_by_key(|m| m.primary).unwrap();
            let windows: Vec<HWND> = apps::all().into_iter().map(|w| w.hwnd).take(3).collect();
            let mut peek = Peek::new(&s).unwrap();
            let x = (m.rect.left + m.rect.right) / 2;
            let t = peek::Target { key: "k".into(), windows: windows.clone(), x, bar: control };
            peek.show(&s, t, None, m.rect.bottom - 44, m.rect, m.scale).unwrap();
            let start = std::time::Instant::now();
            while start.elapsed().as_millis() < 2200 {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            // Below the title, the first window; at the end of it, its cross.
            assert_eq!(peek.click(60, 90), Some(peek::Hit::Focus(windows[0])));
            assert_eq!(peek.click(205, 22), Some(peek::Hit::Close(windows[0])));
        }
    }

    /// Shows a bar and the Bluetooth card for some seconds on the last display,
    /// without taking the focus, with the settings file in `ONYX_LOOKS`:
    /// `cargo test -- --ignored shows_the_looks`
    #[test]
    #[ignore]
    fn shows_the_looks() {
        unsafe extern "system" fn plain(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let text = std::fs::read_to_string(std::env::var("ONYX_LOOKS").unwrap()).unwrap();
        let config = Config::parse(&text).unwrap();
        unsafe {
            use windows::Win32::UI::HiDpi::*;
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            win::register(Some(plain)).unwrap();
            let control = win::create(w!("Onyx looks"), WS_EX_TOOLWINDOW, RECT::default()).unwrap();
            lang::choose(config.language);
            let mut s = Shared {
                gfx: Gfx::new().unwrap(),
                config,
                loader: Loader::new(control, MSG_REPLY, ICON_PX),
                status: Status::new(control, MSG_AUDIO, MSG_NETWORK),
                icons: HashMap::new(),
                cover: None,
                cover_id: 0,
                wanted: RefCell::default(),
            };
            s.dress();
            s.status.configure(&s.config, control, STATUS_MESSAGES);
            let m = monitors::all().into_iter().min_by_key(|m| m.primary).unwrap();
            // Nothing else on that display has to move.
            let rule = shell_core::config::BarRule { auto_hide: true, ..s.config.secondary.clone() };
            let (rect, scale) = (m.rect, m.scale);
            for p in &s.config.pin {
                s.want_icon(&p.key, vec![p.target.clone(), p.key.clone()]);
            }
            let mut bar = Bar::new(&s, m, rule, MSG_APPBAR).unwrap();
            bar.update(&s, &apps::all(), HWND::default()).unwrap();
            bar.set_preview(&s, true).unwrap();
            let mut card = Flyout::new(&s).unwrap();
            let start = std::time::Instant::now();
            let mut last = u64::MAX;
            while start.elapsed().as_secs() < 5 {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                while let Ok(Reply::Icon { key, size, pixels }) = s.loader.rx.try_recv() {
                    let bmp = (!pixels.is_empty()).then(|| s.gfx.bitmap(&pixels, size, size).unwrap());
                    s.icons.insert(key, bmp);
                    bar.draw_icons(&s).unwrap();
                }
                let second = start.elapsed().as_secs();
                if second != last {
                    last = second;
                    bar.update_status(&s).unwrap();
                    bar.tick(&s, false).unwrap();
                    card.set_bluetooth(bluetooth::state());
                    let x = rect.right - (190.0 * scale) as i32;
                    card.show_quietly(&s, Card::Bluetooth, x, bar.top(), rect, scale).unwrap();
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}
