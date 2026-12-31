#![windows_subsystem = "windows"]

//! Visual editor for `config.toml`. Every change is saved and shown by the real
//! bar at once; nothing of this program stays running after it closes.

mod system;
mod update;

use shell_core::{
    config::{BarRule, Config, GameMode, Speed, Style, Theme},
    files,
    lang::{self, tr, Language},
};
use slint::{Color, ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex,
    },
    time::Duration,
};
use win_hooks::{
    monitors,
    signal::{daemon_running, paused, request_reload, Presence},
};

slint::include_modules!();

const LANGUAGES: [Language; 3] = [Language::Auto, Language::Es, Language::En];
const SPEEDS: [Speed; 4] = [Speed::Slow, Speed::Normal, Speed::Fast, Speed::Off];

const UPDATES_PAGE: i32 = 5;
// Values of `update-state` in widgets.slint
const UP_TO_DATE: i32 = 2;
const PROBLEM: i32 = 5;

fn show_update(window: &Studio, state: i32, text: &str) {
    let cfg = window.global::<Cfg>();
    cfg.set_update_state(state);
    cfg.set_update_text(text.into());
}

fn explain(p: &update::Problem) -> &'static str {
    use update::Problem::*;
    match p {
        NothingPublished => tr("Todavía no hay ninguna versión publicada.", "No version has been published yet."),
        Offline => tr("No se ha podido conectar. Comprueba tu conexión.", "Could not connect. Check your connection."),
        TooManyChecks => tr(
            "GitHub ha recibido demasiadas consultas desde tu conexión. Prueba dentro de una hora.",
            "GitHub received too many checks from your connection. Try again in an hour.",
        ),
        Tampered => tr(
            "El archivo descargado no coincide con el publicado. No se ha instalado nada.",
            "The downloaded file does not match the published one. Nothing was installed.",
        ),
        Incomplete => tr(
            "La versión publicada está incompleta. No se ha instalado nada.",
            "The published version is incomplete. Nothing was installed.",
        ),
        CannotWrite => tr(
            "No se puede escribir en la carpeta del programa. Sigues con tu versión.",
            "Cannot write to the program folder. You still have your version.",
        ),
        RolledBack => tr(
            "La versión nueva no arrancó, así que se ha recuperado la anterior.",
            "The new version did not start, so the previous one is back.",
        ),
    }
}

struct State {
    config: Config,
    /// As it was when the window opened, for "undo".
    original: Config,
    monitors: Vec<Display>,
    current: usize,
}

struct Display {
    /// How `[[monitor]]` rules refer to it.
    id: String,
    device_path: String,
    primary: bool,
}

fn config_path() -> PathBuf {
    files::home().join("config.toml")
}

fn main() -> Result<(), slint::PlatformError> {
    if update::take_new_names() {
        return Ok(());
    }
    files::adopt_old_home();
    system::prepare_autostart(&config_path());
    lang::set_system(system::spanish());
    // After an update the old window is still closing when the new one starts.
    let updated = std::env::args().any(|a| a == update::UPDATED);
    let mut presence = Presence::studio();
    for _ in 0..50 {
        if presence.is_some() || !updated {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        presence = Presence::studio();
    }
    let Some(presence) = presence else { return Ok(()) };
    update::clean_up();
    let window = Studio::new()?;
    let cfg = window.global::<Cfg>();
    cfg.set_presets(ModelRc::new(VecModel::from(presets())));

    let (config, problem) = Config::load(&config_path());
    lang::choose(config.language);
    cfg.set_es(lang::spanish());
    if problem.is_some() {
        let text = tr(
            "config.toml tenía errores. Al guardar quedará una copia en config.broken.toml.",
            "config.toml had mistakes. Saving keeps a copy in config.broken.toml.",
        );
        cfg.set_message(text.into());
    }
    let (displays, infos) = displays();
    cfg.set_monitors(ModelRc::new(VecModel::from(infos)));
    let current = displays.iter().position(|d| d.primary).unwrap_or(0);
    let state = Rc::new(RefCell::new(State { original: config.clone(), config, monitors: displays, current }));
    show(&window, &state.borrow());
    cfg.set_autostart(win_hooks::autostart::is_on());

    let saver = Rc::new(Timer::default());
    let save_soon = {
        let (window, state, saver) = (window.as_weak(), state.clone(), saver.clone());
        move || {
            // Follows a dragged slider at a pace the real bar can keep up with.
            if saver.running() {
                return;
            }
            let (window, state) = (window.clone(), state.clone());
            saver.start(TimerMode::SingleShot, Duration::from_millis(70), move || {
                let Some(window) = window.upgrade() else { return };
                save(&window, &state.borrow());
            });
        }
    };

    cfg.on_edited({
        let (window, state, save_soon) = (window.as_weak(), state.clone(), save_soon.clone());
        move || {
            let Some(window) = window.upgrade() else { return };
            let mut state = state.borrow_mut();
            read(&window, &mut state);
            speak(&window, state.config.language);
            window.global::<Cfg>().set_dirty(state.config != state.original);
            save_soon();
        }
    });
    cfg.on_hex_typed({
        let window = window.as_weak();
        move |text| {
            let Some(window) = window.upgrade() else { return };
            if let Some(c) = parse_hex(&text) {
                let cfg = window.global::<Cfg>();
                cfg.set_accent(c);
                cfg.invoke_edited();
            }
        }
    });
    cfg.on_monitor_picked({
        let (window, state) = (window.as_weak(), state.clone());
        move |i| {
            let Some(window) = window.upgrade() else { return };
            let mut state = state.borrow_mut();
            state.current = i as usize;
            show(&window, &state);
        }
    });
    cfg.on_undo({
        let (window, state, save_soon) = (window.as_weak(), state.clone(), save_soon.clone());
        move || {
            let Some(window) = window.upgrade() else { return };
            let mut state = state.borrow_mut();
            state.config = state.original.clone();
            speak(&window, state.config.language);
            show(&window, &state);
            window.global::<Cfg>().set_dirty(false);
            save_soon();
        }
    });
    // Adds or removes a game, given what to do with the list.
    let change_games = {
        let (window, state, save_soon) = (window.as_weak(), state.clone(), save_soon.clone());
        Rc::new(move |change: &dyn Fn(&mut Vec<String>)| {
            let Some(window) = window.upgrade() else { return };
            let mut state = state.borrow_mut();
            change(&mut state.config.games.list);
            show(&window, &state);
            window.global::<Cfg>().set_dirty(state.config != state.original);
            save_soon();
        })
    };
    cfg.on_remove_game({
        let change_games = change_games.clone();
        move |i| {
            change_games(&|list| {
                if (i as usize) < list.len() {
                    list.remove(i as usize);
                }
            })
        }
    });
    cfg.on_add_game(move || {
        let Some(program) = system::choose_program(tr("Elige el programa del juego", "Choose the program of the game")) else {
            return;
        };
        let name = win_hooks::games::file_name(&program);
        change_games(&|list| {
            if !list.iter().any(|g| win_hooks::games::file_name(g) == name) {
                list.push(name.clone());
            }
        });
    });
    cfg.on_autostart_changed({
        let window = window.as_weak();
        move |on| {
            let Some(window) = window.upgrade() else { return };
            if !system::set_autostart(on) {
                window.global::<Cfg>().set_autostart(!on);
            }
        }
    });
    // Turning on or off takes a moment; the state on screen waits for it.
    let switching = Arc::new(AtomicBool::new(false));
    cfg.on_power({
        let (window, switching) = (window.as_weak(), switching.clone());
        move |on| {
            if switching.swap(true, Relaxed) {
                return;
            }
            let Some(w) = window.upgrade() else { return };
            w.global::<Cfg>().set_running(on);
            let (window, switching) = (window.clone(), switching.clone());
            std::thread::spawn(move || {
                let mut missing = false;
                if on {
                    missing = !system::bring_daemon();
                    system::run_daemon(&[]);
                    for _ in 0..if missing { 0 } else { 30 } {
                        std::thread::sleep(Duration::from_millis(100));
                        if daemon_running() || paused() {
                            break;
                        }
                    }
                } else {
                    system::run_daemon_and_wait(&["--quit"]);
                }
                switching.store(false, Relaxed);
                let _ = window.upgrade_in_event_loop(move |w| {
                    w.global::<Cfg>().set_paused(paused());
                    w.global::<Cfg>().set_running(daemon_running() || paused());
                    w.global::<Cfg>().set_autostart(win_hooks::autostart::is_on());
                    w.global::<Cfg>().set_in_start_menu(win_hooks::start_menu::is_there());
                    if missing {
                        let text = tr(
                            "Falta onyx.exe y no se ha podido descargar. Ponlo en la misma carpeta que este programa.",
                            "onyx.exe is missing and could not be downloaded. Put it in the same folder as this program.",
                        );
                        w.global::<Cfg>().set_message(text.into());
                    }
                });
            });
        }
    });
    cfg.set_in_start_menu(win_hooks::start_menu::is_there());
    cfg.on_start_menu_changed({
        let window = window.as_weak();
        move |on| {
            let Some(window) = window.upgrade() else { return };
            if !system::set_in_start_menu(on) {
                window.global::<Cfg>().set_in_start_menu(!on);
            }
        }
    });
    cfg.on_open_folder(|| system::open_folder(&files::home()));

    cfg.set_version(update::current().into());
    if updated {
        window.set_page(UPDATES_PAGE);
        show_update(&window, UP_TO_DATE, tr("Actualizado. Ya tienes la versión nueva.", "Updated. You have the new version."));
    }
    let found: Arc<Mutex<Option<update::Release>>> = Arc::default();
    cfg.on_check_updates({
        let (window, found) = (window.as_weak(), found.clone());
        move || {
            let Some(w) = window.upgrade() else { return };
            show_update(&w, 1, "");
            let (window, found) = (window.clone(), found.clone());
            std::thread::spawn(move || {
                let result = update::check();
                let _ = window.upgrade_in_event_loop(move |w| match result {
                    Ok(Some(r)) => {
                        let es = tr("Hay una versión nueva: ", "A new version is available: ");
                        show_update(&w, 3, &format!("{es}{}", r.version));
                        w.global::<Cfg>().set_update_notes(r.notes.as_str().into());
                        if let Ok(mut f) = found.lock() {
                            *f = Some(r);
                        }
                    }
                    Ok(None) => show_update(&w, UP_TO_DATE, tr("Tienes la última versión.", "You have the latest version.")),
                    Err(p) => show_update(&w, PROBLEM, explain(&p)),
                });
            });
        }
    });
    cfg.on_install_update({
        let window = window.as_weak();
        move || {
            let Some(release) = found.lock().ok().and_then(|f| f.clone()) else { return };
            let Some(w) = window.upgrade() else { return };
            w.global::<Cfg>().set_update_progress(0.0);
            show_update(&w, 4, tr("Descargando e instalando…", "Downloading and installing…"));
            let window = window.clone();
            std::thread::spawn(move || {
                let result = update::install(&release, |p| {
                    let _ = window.upgrade_in_event_loop(move |w| w.global::<Cfg>().set_update_progress(p));
                });
                let _ = window.upgrade_in_event_loop(move |w| match result {
                    Ok(()) => {
                        if let Ok(exe) = std::env::current_exe() {
                            let _ = std::process::Command::new(update::installed(&exe)).arg(update::UPDATED).spawn();
                        }
                        let _ = slint::quit_event_loop();
                    }
                    Err(p) => show_update(&w, PROBLEM, explain(&p)),
                });
            });
        }
    });

    let status = {
        let window = window.as_weak();
        move || {
            let Some(window) = window.upgrade() else { return };
            let cfg = window.global::<Cfg>();
            if !switching.load(Relaxed) {
                cfg.set_paused(paused());
                cfg.set_running(daemon_running() || paused());
            }
            if let Some(mb) = system::daemon_memory() {
                let word = tr("de memoria", "of memory");
                cfg.set_usage(format!("{mb:.0} MB {word}").into());
            }
        }
    };
    status();
    let status_timer = Timer::default();
    status_timer.start(TimerMode::Repeated, Duration::from_secs(2), status);

    // Keeps the bars in view while this window is open.
    request_reload();
    window.run()?;

    if saver.running() {
        save(&window, &state.borrow());
    }
    drop(presence);
    request_reload();
    Ok(())
}

fn save(window: &Studio, state: &State) {
    let cfg = window.global::<Cfg>();
    match state.config.save(&config_path()) {
        Ok(()) => {
            cfg.set_message("".into());
            request_reload();
        }
        Err(e) => cfg.set_message(e.into()),
    }
}

/// Changes the language of the whole window.
fn speak(window: &Studio, l: Language) {
    if lang::choose(l) {
        let cfg = window.global::<Cfg>();
        cfg.set_es(lang::spanish());
        cfg.set_monitors(ModelRc::new(VecModel::from(displays().1)));
    }
}

/// Copies the settings into the window.
fn show(window: &Studio, s: &State) {
    let cfg = window.global::<Cfg>();
    let theme = &s.config.theme;
    cfg.set_glass(theme.glass);
    cfg.set_tint(theme.tint);
    cfg.set_radius(theme.radius);
    cfg.set_hex(theme.accent.as_str().into());
    let (r, g, b) = theme.accent_rgb();
    cfg.set_accent(Color::from_rgb_f32(r, g, b));
    cfg.set_speed(SPEEDS.iter().position(|v| *v == s.config.motion.speed).unwrap_or(1) as i32);
    cfg.set_win_key(s.config.launcher.win_key);
    cfg.set_menu(s.config.menu.enabled);
    cfg.set_game_mode((s.config.games.mode == GameMode::Off) as i32);
    let games: Vec<slint::SharedString> = s.config.games.list.iter().map(|g| g.as_str().into()).collect();
    cfg.set_games(ModelRc::new(VecModel::from(games)));
    cfg.set_language(LANGUAGES.iter().position(|l| *l == s.config.language).unwrap_or(0) as i32);
    cfg.set_monitor(s.current as i32);
    if let Some(d) = s.monitors.get(s.current) {
        let rule = s.config.rule(&d.device_path, d.primary);
        cfg.set_enabled(rule.enabled);
        cfg.set_dock(rule.style == Style::Dock);
        cfg.set_auto_hide(rule.auto_hide);
        cfg.set_stretch(rule.stretch);
        cfg.set_height(rule.height);
        cfg.set_icon(rule.icon_size);
        cfg.set_all_windows(rule.all_windows);
        cfg.set_reveal(rule.reveal_delay_ms as f32);
        cfg.set_hide(rule.hide_delay_ms as f32);
    }
}

/// Copies the window into the settings.
fn read(window: &Studio, s: &mut State) {
    let cfg = window.global::<Cfg>();
    let mut theme = Theme { glass: cfg.get_glass(), tint: cfg.get_tint(), radius: cfg.get_radius(), ..s.config.theme.clone() };
    if parse_hex(&cfg.get_hex()).is_some() {
        theme.accent = cfg.get_hex().to_string();
    }
    s.config.theme = theme;
    s.config.motion.speed = SPEEDS[(cfg.get_speed().max(0) as usize).min(3)];
    s.config.launcher.win_key = cfg.get_win_key();
    s.config.menu.enabled = cfg.get_menu();
    s.config.games.mode = if cfg.get_game_mode() == 1 { GameMode::Off } else { GameMode::Quiet };
    s.config.language = LANGUAGES[(cfg.get_language().max(0) as usize).min(2)];
    let Some(d) = s.monitors.get(s.current) else { return };
    let rule = BarRule {
        enabled: cfg.get_enabled(),
        style: if cfg.get_dock() { Style::Dock } else { Style::Edge },
        auto_hide: cfg.get_auto_hide(),
        stretch: cfg.get_stretch(),
        height: cfg.get_height(),
        icon_size: cfg.get_icon(),
        all_windows: cfg.get_all_windows(),
        reveal_delay_ms: cfg.get_reveal() as u32,
        hide_delay_ms: cfg.get_hide() as u32,
    };
    s.config.set_rule(&d.device_path, d.primary, &d.id, rule);
}

fn displays() -> (Vec<Display>, Vec<MonitorInfo>) {
    let all = monitors::all();
    all.iter()
        .map(|m| {
            let id = monitors::rule_id(&m.device_path, &all);
            let (w, h) = (m.rect.right - m.rect.left, m.rect.bottom - m.rect.top);
            let main = if m.primary { tr(" · Principal", " · Primary") } else { "" };
            let info = MonitorInfo {
                name: monitors::friendly_name(&m.device_path).unwrap_or_else(|| id.clone()).into(),
                detail: format!("{w} × {h}{main}").into(),
            };
            (Display { id, device_path: m.device_path.clone(), primary: m.primary }, info)
        })
        .unzip()
}

fn presets() -> Vec<Preset> {
    [
        ("Midnight Glass", true, 0.62, 18.0, "#a78bfa"),
        ("OLED Pure Black", false, 1.0, 18.0, "#f5f5f5"),
        ("Cupertino Frost", true, 0.34, 20.0, "#0a84ff"),
        ("Minimal Pill", true, 0.78, 40.0, "#34d399"),
        ("Compact Pro", false, 1.0, 8.0, "#fb923c"),
        ("Rosé", true, 0.5, 24.0, "#fb7185"),
    ]
    .into_iter()
    .map(|(name, glass, tint, radius, hex)| Preset {
        name: name.into(),
        glass,
        tint,
        radius,
        accent: parse_hex(hex).unwrap_or_default(),
        hex: hex.into(),
    })
    .collect()
}

fn parse_hex(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let v = u32::from_str_radix(digits, 16).ok()?;
    Some(Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_colors() {
        assert_eq!(parse_hex("#0a84ff"), Some(Color::from_rgb_u8(10, 132, 255)));
        for bad in ["", "0a84ff", "#0a84f", "#0a84fg", "#ñññ", "#+a84ff0"] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
        assert!(presets().iter().all(|p| parse_hex(&p.hex).is_some()));
    }
}
