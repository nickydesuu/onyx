#![windows_subsystem = "windows"]

//! Visual editor for `config.toml`. Every change is saved and shown by the real
//! bar at once; nothing of this program stays running after it closes.

mod system;
mod update;

use shell_core::{
    board::{self, Card as BoardCard, Widget},
    config::{BarRule, Clock, Config, Extra, GameMode, Home, Motion, Panel, Player, Previews, Source, Speed, StartIcon, StatusArea, Style, Theme, AUTO},
    files,
    lang::{self, tr, Language},
    presets::PRESETS,
};
use slint::{Color, ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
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
    clock, monitors,
    signal::{daemon_running, paused, request_reload, Presence},
    tray, weather,
};

slint::include_modules!();

const LANGUAGES: [Language; 3] = [Language::Auto, Language::Es, Language::En];
/// In the order of the buttons on the Behavior page.
const SPEEDS: [Speed; 5] = [Speed::Slow, Speed::Normal, Speed::Fast, Speed::VeryFast, Speed::Off];

const HOMES: [Home; 5] = [Home::Used, Home::Pinned, Home::All, Home::List, Home::Search];
const STYLES: [Style; 3] = [Style::Dock, Style::Capsule, Style::Edge];

/// In the order of the drawings in widgets.slint.
const START_ICONS: [StartIcon; 8] = [
    StartIcon::Dots,
    StartIcon::Windows,
    StartIcon::Grid,
    StartIcon::Ring,
    StartIcon::Home,
    StartIcon::Search,
    StartIcon::Onyx,
    StartIcon::Image,
];
/// The first is the usual one; the last, no date.
const DATES: [&str; 8] =
    ["ddd d MMM", "dddd d", "dddd, d MMMM", "d MMM yyyy", "dd/MM/yyyy", "MM/dd/yyyy", "yyyy-MM-dd", ""];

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
    /// Programs of the list of background apps.
    tray: Vec<String>,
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
    let state = Rc::new(RefCell::new(State { original: config.clone(), config, monitors: displays, current, tray: Vec::new() }));
    cfg.on_hex_of(|c| format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue()).into());
    cfg.on_color_of(|t| parse_hex(&t).unwrap_or_default());
    cfg.on_is_hex(|t| parse_hex(&t).is_some());
    let fonts: Vec<slint::SharedString> = system::fonts().into_iter().map(Into::into).collect();
    cfg.set_fonts(ModelRc::new(VecModel::from(fonts)));
    cfg.set_date_patterns(ModelRc::new(VecModel::from(DATES.map(slint::SharedString::from).to_vec())));
    list_tray(&window, &mut state.borrow_mut());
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
            show_board(&window, &state.config.launcher.cards);
            samples(&window, &state.config.clock);
            show_picture(&window, &state.config.launcher.image);
            window.global::<Cfg>().set_dirty(state.config != state.original);
            save_soon();
        }
    });
    cfg.on_choose_start_image({
        let window = window.as_weak();
        move || {
            let Some(path) = system::choose_picture(tr("Elige una imagen", "Choose a picture")) else { return };
            let Some(window) = window.upgrade() else { return };
            let cfg = window.global::<Cfg>();
            cfg.set_start_image(path.into());
            cfg.set_start_icon(START_ICONS.len() as i32 - 1);
            cfg.invoke_edited();
        }
    });
    cfg.on_panel_theme_clicked({
        let (window, state, save_soon) = (window.as_weak(), state.clone(), save_soon.clone());
        move |i| {
            let Some(window) = window.upgrade() else { return };
            let mut state = state.borrow_mut();
            let Some(preset) = PRESETS.get(i as usize) else { return };
            let chosen = &mut state.config.panel.themes;
            if chosen.iter().any(|n| n == preset.name) {
                chosen.retain(|n| n != preset.name);
            } else {
                // The one that has been there the longest leaves.
                if chosen.len() >= Panel::THEMES {
                    chosen.remove(0);
                }
                chosen.push(preset.name.into());
            }
            show_panel_themes(&window, &state.config.panel);
            window.global::<Cfg>().set_dirty(state.config != state.original);
            save_soon();
        }
    });
    cfg.on_start_size_reset({
        let (window, state, save_soon) = (window.as_weak(), state.clone(), save_soon.clone());
        move || {
            let Some(window) = window.upgrade() else { return };
            let mut state = state.borrow_mut();
            state.config.launcher.size = None;
            window.global::<Cfg>().set_start_size(state.config.launcher.button_size());
            window.global::<Cfg>().set_dirty(state.config != state.original);
            save_soon();
        }
    });
    connect_board(&window, &state, save_soon.clone());
    cfg.on_choose_photo({
        let window = window.as_weak();
        move || {
            let Some(path) = system::choose_picture(tr("Elige una foto", "Choose a photo")) else { return };
            let Some(window) = window.upgrade() else { return };
            window.global::<Cfg>().set_photo(path.into());
            window.global::<Cfg>().invoke_edited();
        }
    });
    // Found on another thread; the answer waits here for the window.
    let (found_place, places) = std::sync::mpsc::channel();
    cfg.on_find_city({
        let window = window.as_weak();
        move || {
            let Some(w) = window.upgrade() else { return };
            let cfg = w.global::<Cfg>();
            cfg.set_place_state(1);
            let (name, found, window) = (cfg.get_city().to_string(), found_place.clone(), window.clone());
            let spanish = lang::spanish();
            std::thread::spawn(move || {
                let _ = found.send(weather::find(&name, spanish));
                let _ = window.upgrade_in_event_loop(|w| w.global::<Cfg>().invoke_city_found());
            });
        }
    });
    cfg.on_city_found({
        let (window, state, save_soon) = (window.as_weak(), state.clone(), save_soon.clone());
        move || {
            let (Some(window), Ok(answer)) = (window.upgrade(), places.try_recv()) else { return };
            let mut state = state.borrow_mut();
            match answer {
                Ok(Some(place)) => {
                    state.config.launcher.place = Some(place);
                    show_place(&window, &state.config);
                    window.global::<Cfg>().set_dirty(state.config != state.original);
                    save_soon();
                }
                Ok(None) => window.global::<Cfg>().set_place_state(2),
                Err(_) => window.global::<Cfg>().set_place_state(3),
            }
        }
    });
    cfg.on_tray_changed({
        let (window, state, save_soon) = (window.as_weak(), state.clone(), save_soon.clone());
        move |i, on| {
            let Some(window) = window.upgrade() else { return };
            let mut state = state.borrow_mut();
            let Some(exe) = state.tray.get(i as usize).cloned() else { return };
            state.config.tray.set(&exe, on);
            list_tray(&window, &mut state);
            window.global::<Cfg>().set_dirty(state.config != state.original);
            save_soon();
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
            list_tray(&window, &mut state);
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

    // The clock of the sample bar.
    let seconds = Timer::default();
    seconds.start(TimerMode::Repeated, Duration::from_secs(1), {
        let (window, state) = (window.as_weak(), state.clone());
        move || {
            if let Some(window) = window.upgrade() {
                samples(&window, &state.borrow().config.clock);
            }
        }
    });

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
        // Its names are written here.
        cfg.set_cards(ModelRc::default());
        cfg.set_monitors(ModelRc::new(VecModel::from(displays().1)));
    }
}

/// How the clock looks now, and each way to write the date.
fn samples(window: &Studio, c: &Clock) {
    let cfg = window.global::<Cfg>();
    let (time, date) = clock::read(c);
    cfg.set_time_now(time.into());
    cfg.set_date_now(date.into());
    let all = DATES.map(|d| match d {
        "" => tr("Sin fecha", "No date").into(),
        d => slint::SharedString::from(clock::sample(d)),
    });
    // Unchanged almost always, and a new list draws everything again.
    if !cfg.get_date_samples().iter().eq(all.iter().cloned()) {
        cfg.set_date_samples(ModelRc::new(VecModel::from(all.to_vec())));
    }
}

/// Dragging, stretching, adding and removing the cards of the launcher.
fn connect_board(window: &Studio, state: &Rc<RefCell<State>>, save_soon: impl Fn() + Clone + 'static) {
    let cfg = window.global::<Cfg>();
    // As it was when the drag began: what is pushed comes back afterwards.
    let before: Rc<RefCell<Vec<BoardCard>>> = Rc::default();
    cfg.on_card_grab({
        let (state, before) = (state.clone(), before.clone());
        move || *before.borrow_mut() = state.borrow().config.launcher.cards.clone()
    });
    let change_card = {
        let (window, state, before) = (window.as_weak(), state.clone(), before.clone());
        Rc::new(move |i: i32, change: &dyn Fn(&mut BoardCard)| {
            let Some(window) = window.upgrade() else { return };
            let mut cards = before.borrow().clone();
            let Some(card) = cards.get_mut(i as usize) else { return };
            change(card);
            board::settle(&mut cards, Some(i as usize));
            show_board(&window, &cards);
            state.borrow_mut().config.launcher.cards = cards;
        })
    };
    cfg.on_card_move({
        let change_card = change_card.clone();
        move |i, x, y| change_card(i, &|c| (c.x, c.y) = (x.max(0) as u32, y.max(0) as u32))
    });
    cfg.on_card_size(move |i, w, h| {
        change_card(i, &|c| {
            let room = board::COLUMNS - c.x;
            (c.w, c.h) = ((w.max(1) as u32).min(room), h.max(1) as u32);
        })
    });
    cfg.on_card_drop({
        let (window, state, save_soon) = (window.as_weak(), state.clone(), save_soon.clone());
        move || {
            let Some(window) = window.upgrade() else { return };
            let state = state.borrow();
            window.global::<Cfg>().set_dirty(state.config != state.original);
            save_soon();
        }
    });
    cfg.on_card_toggled({
        let (window, state, save_soon) = (window.as_weak(), state.clone(), save_soon.clone());
        move |kind| {
            let (Some(window), Some(kind)) = (window.upgrade(), Widget::ALL.get(kind as usize)) else { return };
            let mut state = state.borrow_mut();
            let cards = &mut state.config.launcher.cards;
            if cards.iter().any(|c| c.kind == *kind) {
                cards.retain(|c| c.kind != *kind);
            } else {
                board::add(cards, *kind);
            }
            board::settle(cards, None);
            show_board(&window, cards);
            window.global::<Cfg>().set_dirty(state.config != state.original);
            save_soon();
        }
    });
}

/// The cards of the launcher and which ones can be added. The rows of the list
/// are changed in place, so the one being dragged keeps the pointer.
fn show_board(window: &Studio, cards: &[BoardCard]) {
    let cfg = window.global::<Cfg>();
    let rows: Vec<CardInfo> = cards
        .iter()
        .map(|c| {
            let [min, _, max] = c.kind.sizes();
            CardInfo {
                kind: Widget::ALL.iter().position(|k| *k == c.kind).unwrap_or(0) as i32,
                name: c.kind.name().into(),
                icon: c.kind.icon().to_string().into(),
                x: c.x as i32,
                y: c.y as i32,
                w: c.w as i32,
                h: c.h as i32,
                stretches: min != max,
            }
        })
        .collect();
    let now = cfg.get_cards();
    if now.row_count() == rows.len() {
        for (i, r) in rows.into_iter().enumerate() {
            if now.row_data(i).as_ref() != Some(&r) {
                now.set_row_data(i, r);
            }
        }
    } else {
        cfg.set_cards(ModelRc::new(VecModel::from(rows)));
    }
    cfg.set_board_rows(board::rows(cards) as i32);
    let has = |w: Widget| cards.iter().any(|c| c.kind == w);
    let kinds: Vec<KindInfo> =
        Widget::ALL.map(|w| KindInfo { name: w.name().into(), icon: w.icon().to_string().into(), on: has(w) }).to_vec();
    if !cfg.get_kinds().iter().eq(kinds.iter().cloned()) {
        cfg.set_kinds(ModelRc::new(VecModel::from(kinds)));
    }
    cfg.set_needs_city(cards.iter().any(|c| c.kind.is_weather()));
    cfg.set_needs_note(has(Widget::Note));
    cfg.set_needs_date(has(Widget::Countdown));
    cfg.set_needs_photo(has(Widget::Photo));
}

fn show_place(window: &Studio, c: &Config) {
    let name = c.launcher.place.as_ref().map(|p| p.name.as_str()).unwrap_or_default();
    let cfg = window.global::<Cfg>();
    cfg.set_place_name(name.into());
    cfg.set_city(name.split(',').next().unwrap_or_default().into());
    cfg.set_place_state(0);
}

fn show_picture(window: &Studio, path: &str) {
    thread_local!(static LAST: RefCell<String> = const { RefCell::new(String::new()) });
    if LAST.with(|l| l.replace(path.to_string()) != path) {
        let picture = slint::Image::load_from_path(std::path::Path::new(path)).unwrap_or_default();
        window.global::<Cfg>().set_start_picture(picture);
    }
}

fn show_panel_themes(window: &Studio, p: &Panel) {
    let on: Vec<bool> = PRESETS.iter().map(|t| p.themes.iter().any(|n| n == t.name)).collect();
    window.global::<Cfg>().set_panel_themes(ModelRc::new(VecModel::from(on)));
}

/// Background programs that are running, and whether they are on the bar.
fn list_tray(window: &Studio, s: &mut State) {
    let found = tray::programs();
    let rows: Vec<TrayApp> = found
        .iter()
        .map(|(exe, windows)| {
            let stem = exe.strip_suffix(".exe").unwrap_or(exe);
            let mut letters = stem.chars();
            let name: String = letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default();
            TrayApp { name: name.into(), on: s.config.tray.on_bar(exe, *windows) }
        })
        .collect();
    window.global::<Cfg>().set_tray_apps(ModelRc::new(VecModel::from(rows)));
    s.tray = found.into_iter().map(|p| p.0).collect();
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
    let color = |(r, g, b): (f32, f32, f32)| Color::from_rgb_f32(r, g, b);
    cfg.set_paper_hex(theme.background.as_str().into());
    cfg.set_paper(color(theme.background_rgb()));
    cfg.set_ink_auto(parse_hex(&theme.text).is_none());
    cfg.set_ink_hex(if theme.text == AUTO { "#ffffff" } else { theme.text.as_str() }.into());
    cfg.set_ink_chosen(parse_hex(&theme.text).unwrap_or(Color::from_rgb_u8(255, 255, 255)));
    cfg.set_border(theme.border);
    cfg.set_font(theme.font.as_str().into());

    let launcher = &s.config.launcher;
    cfg.set_start_icon(START_ICONS.iter().position(|i| *i == launcher.icon).unwrap_or(0) as i32);
    cfg.set_start_image(launcher.image.as_str().into());
    show_picture(window, &launcher.image);
    cfg.set_start_size(launcher.button_size());
    cfg.set_launcher_home(HOMES.iter().position(|h| *h == launcher.home).unwrap_or(0) as i32);
    cfg.set_fahrenheit(launcher.fahrenheit);
    show_place(window, &s.config);
    cfg.set_note(launcher.note.as_str().into());
    cfg.set_countdown_name(launcher.countdown_name.as_str().into());
    cfg.set_countdown_date(launcher.countdown_date.as_str().into());
    cfg.set_photo(launcher.photo.as_str().into());
    show_board(window, &launcher.cards);

    let c = &s.config.clock;
    cfg.set_clock_time(c.time);
    cfg.set_clock_seconds(c.seconds);
    cfg.set_clock_12(c.hour12);
    cfg.set_clock_date(c.date.as_str().into());
    cfg.set_clock_line(c.one_line);
    cfg.set_clock_size(c.size);
    cfg.set_clock_accent(c.accent);
    samples(window, c);

    let area = &s.config.status;
    cfg.set_show_network(area.network);
    cfg.set_show_volume(area.volume);
    let has = |e| area.extra.contains(&e);
    cfg.set_show_screenshot(has(Extra::Screenshot));
    cfg.set_show_settings(has(Extra::Settings));
    cfg.set_show_tasks(has(Extra::Tasks));
    cfg.set_show_power(has(Extra::Power));
    cfg.set_show_battery(has(Extra::Battery));
    cfg.set_show_bluetooth(has(Extra::Bluetooth));
    cfg.set_show_control(has(Extra::Control));
    cfg.set_show_desktop(has(Extra::Desktop));

    let player = &s.config.player;
    cfg.set_player_on(player.enabled);
    cfg.set_player_any(player.source == Source::Any);
    cfg.set_player_hides_clock(player.hide_clock);
    cfg.set_player_cover(player.cover);
    cfg.set_player_width(player.width);
    cfg.set_previews(s.config.previews.enabled);
    cfg.set_preview_music(s.config.previews.music);
    let panel = &s.config.panel;
    cfg.set_panel_connections(panel.connections);
    cfg.set_panel_volume(panel.volume);
    cfg.set_panel_brightness(panel.brightness);
    cfg.set_panel_music(panel.music);
    show_panel_themes(window, panel);

    let motion = &s.config.motion;
    let button = SPEEDS.iter().position(|v| *v == motion.speed).unwrap_or(1) as i32;
    // -1 is a speed of their own.
    cfg.set_speed(if motion.custom.is_some() { -1 } else { button });
    if motion.duration() > 0.0 {
        cfg.set_speed_percent(100.0 / motion.duration());
    }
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
        cfg.set_bar_style(STYLES.iter().position(|v| *v == rule.style).unwrap_or(0) as i32);
        cfg.set_auto_hide(rule.auto_hide);
        cfg.set_stretch(rule.stretch);
        cfg.set_height(rule.height);
        cfg.set_icon(rule.icon_size);
        cfg.set_spacing(rule.spacing);
        cfg.set_all_windows(rule.all_windows);
        cfg.set_reveal(rule.reveal_delay_ms as f32);
        cfg.set_hide(rule.hide_delay_ms as f32);
    }
}

/// Copies the window into the settings.
fn read(window: &Studio, s: &mut State) {
    let cfg = window.global::<Cfg>();
    let mut theme = Theme {
        glass: cfg.get_glass(),
        tint: cfg.get_tint(),
        radius: cfg.get_radius(),
        border: cfg.get_border(),
        font: cfg.get_font().into(),
        ..s.config.theme.clone()
    };
    if parse_hex(&cfg.get_paper_hex()).is_some() {
        theme.background = cfg.get_paper_hex().into();
    }
    if cfg.get_ink_auto() {
        theme.text = AUTO.into();
    } else if parse_hex(&cfg.get_ink_hex()).is_some() {
        theme.text = cfg.get_ink_hex().into();
    }
    if parse_hex(&cfg.get_hex()).is_some() {
        theme.accent = cfg.get_hex().to_string();
    }
    s.config.theme = theme;
    s.config.motion = match usize::try_from(cfg.get_speed()) {
        Ok(i) => Motion { speed: SPEEDS[i.min(SPEEDS.len() - 1)], custom: None },
        Err(_) => Motion { custom: Some(cfg.get_speed_percent() / 100.0), ..s.config.motion.clone() },
    };
    s.config.launcher.win_key = cfg.get_win_key();
    // Each icon brings its own size until the user moves the slider.
    let now = cfg.get_start_size();
    if (now - s.config.launcher.button_size()).abs() > 0.004 {
        s.config.launcher.size = Some(now);
    }
    s.config.launcher.icon = START_ICONS[(cfg.get_start_icon().max(0) as usize).min(START_ICONS.len() - 1)];
    s.config.launcher.image = cfg.get_start_image().into();
    cfg.set_start_size(s.config.launcher.button_size());
    s.config.launcher.home = HOMES[(cfg.get_launcher_home().max(0) as usize).min(HOMES.len() - 1)];
    s.config.launcher.fahrenheit = cfg.get_fahrenheit();
    s.config.launcher.note = cfg.get_note().into();
    s.config.launcher.countdown_name = cfg.get_countdown_name().into();
    s.config.launcher.countdown_date = cfg.get_countdown_date().into();
    s.config.launcher.photo = cfg.get_photo().into();
    let date = &s.config.launcher.countdown_date;
    cfg.set_date_wrong(!date.is_empty() && clock::days_until(date).is_none());
    s.config.clock = Clock {
        time: cfg.get_clock_time(),
        seconds: cfg.get_clock_seconds(),
        hour12: cfg.get_clock_12(),
        date: cfg.get_clock_date().into(),
        one_line: cfg.get_clock_line(),
        size: cfg.get_clock_size(),
        accent: cfg.get_clock_accent(),
    };
    let extra = Extra::ALL.into_iter().filter(|e| match e {
        Extra::Screenshot => cfg.get_show_screenshot(),
        Extra::Settings => cfg.get_show_settings(),
        Extra::Tasks => cfg.get_show_tasks(),
        Extra::Power => cfg.get_show_power(),
        Extra::Battery => cfg.get_show_battery(),
        Extra::Bluetooth => cfg.get_show_bluetooth(),
        Extra::Control => cfg.get_show_control(),
        Extra::Desktop => cfg.get_show_desktop(),
    });
    s.config.status =
        StatusArea { network: cfg.get_show_network(), volume: cfg.get_show_volume(), extra: extra.collect() };
    s.config.player = Player {
        enabled: cfg.get_player_on(),
        source: if cfg.get_player_any() { Source::Any } else { Source::Spotify },
        hide_clock: cfg.get_player_hides_clock(),
        cover: cfg.get_player_cover(),
        width: cfg.get_player_width(),
    };
    s.config.previews = Previews { enabled: cfg.get_previews(), music: cfg.get_preview_music() };
    s.config.panel = Panel {
        connections: cfg.get_panel_connections(),
        volume: cfg.get_panel_volume(),
        brightness: cfg.get_panel_brightness(),
        music: cfg.get_panel_music(),
        // Kept up to date by its own callback.
        themes: s.config.panel.themes.clone(),
    };
    s.config.menu.enabled = cfg.get_menu();
    s.config.games.mode = if cfg.get_game_mode() == 1 { GameMode::Off } else { GameMode::Quiet };
    s.config.language = LANGUAGES[(cfg.get_language().max(0) as usize).min(2)];
    let Some(d) = s.monitors.get(s.current) else { return };
    let rule = BarRule {
        enabled: cfg.get_enabled(),
        style: STYLES[(cfg.get_bar_style().max(0) as usize).min(STYLES.len() - 1)],
        auto_hide: cfg.get_auto_hide(),
        stretch: cfg.get_stretch(),
        height: cfg.get_height(),
        icon_size: cfg.get_icon(),
        spacing: cfg.get_spacing(),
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
    let one = |p: &shell_core::presets::Preset| Preset {
        name: p.name.into(),
        glass: p.glass,
        tint: p.tint,
        radius: p.radius,
        accent: parse_hex(p.accent).unwrap_or_default(),
        hex: p.accent.into(),
        background: parse_hex(p.background).unwrap_or_default(),
        background_hex: p.background.into(),
    };
    PRESETS.iter().map(one).collect()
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

    /// Draws every page to raw files in the folder `ONYX_SHOTS`, with the
    /// settings in `ONYX_LOOKS`, without opening any window.
    #[test]
    #[ignore]
    fn draws_to_files() {
        use slint::platform::{
            software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType},
            Platform, PlatformError, WindowAdapter,
        };
        struct Memory(Rc<MinimalSoftwareWindow>);
        impl Platform for Memory {
            fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
                Ok(self.0.clone())
            }
        }
        const SIZE: (u32, u32) = (1000, 1500);
        let screen = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Memory(screen.clone()))).unwrap();
        let config = Config::parse(&std::fs::read_to_string(std::env::var("ONYX_LOOKS").unwrap()).unwrap()).unwrap();
        let dir = PathBuf::from(std::env::var("ONYX_SHOTS").unwrap());
        let window = Studio::new().unwrap();
        let cfg = window.global::<Cfg>();
        cfg.set_presets(ModelRc::new(VecModel::from(presets())));
        cfg.set_date_patterns(ModelRc::new(VecModel::from(DATES.map(slint::SharedString::from).to_vec())));
        let mut config = config;
        for k in [Widget::Clock, Widget::Weather, Widget::Calendar, Widget::Music, Widget::System, Widget::Note, Widget::Countdown, Widget::Photo] {
            board::add(&mut config.launcher.cards, k);
        }
        config.launcher.cards.dedup_by_key(|c| c.kind);
        board::settle(&mut config.launcher.cards, None);
        let state = State { original: config.clone(), config, monitors: Vec::new(), current: 0, tray: Vec::new() };
        let state = Rc::new(RefCell::new(state));
        show(&window, &state.borrow());
        let saves = Rc::new(std::cell::Cell::new(0));
        connect_board(&window, &state, {
            let saves = saves.clone();
            move || saves.set(saves.get() + 1)
        });
        window.show().unwrap();
        screen.set_size(slint::PhysicalSize::new(SIZE.0, SIZE.1));
        // Drags the first card two columns to the right with a real pointer.
        window.set_page(10);
        slint::platform::update_timers_and_animations();
        screen.draw_if_needed(|_| {});
        use slint::platform::{PointerEventButton::Left, WindowEvent};
        let at = |x: f32, y: f32| slint::LogicalPosition::new(x, y);
        let first = |s: &Rc<RefCell<State>>| s.borrow().config.launcher.cards[0];
        let start = first(&state);
        // Somewhere on it, found by trying down the page.
        let mut grabbed = None;
        for y in (300..700).step_by(10) {
            let p = at(330.0, y as f32);
            window.window().dispatch_event(WindowEvent::PointerMoved { position: p });
            window.window().dispatch_event(WindowEvent::PointerPressed { position: p, button: Left });
            for step in 1..=24 {
                let position = at(330.0 + step as f32 * 10.0, y as f32);
                window.window().dispatch_event(WindowEvent::PointerMoved { position });
            }
            let moved = first(&state);
            if moved != start {
                grabbed = Some(moved);
            }
            let position = at(570.0, y as f32);
            window.window().dispatch_event(WindowEvent::PointerReleased { position, button: Left });
            if grabbed.is_some() {
                break;
            }
        }
        assert_eq!(grabbed.map(|c| c.x), Some(start.x + 2), "from {start:?}");
        assert_eq!(saves.get(), 1);
        // The language, from the side menu.
        cfg.on_color_of(|t| parse_hex(&t).unwrap_or_default());
        cfg.on_edited({
            let (window, state) = (window.as_weak(), state.clone());
            move || {
                let window = window.upgrade().unwrap();
                read(&window, &mut state.borrow_mut());
                speak(&window, state.borrow().config.language);
            }
        });
        for (x, language, spanish) in [(60.0, Language::Es, true), (150.0, Language::En, false)] {
            for y in (1300..1358).step_by(6) {
                let position = at(x, y as f32);
                window.window().dispatch_event(WindowEvent::PointerMoved { position });
                window.window().dispatch_event(WindowEvent::PointerPressed { position, button: Left });
                window.window().dispatch_event(WindowEvent::PointerReleased { position, button: Left });
                if state.borrow().config.language == language {
                    break;
                }
            }
            assert_eq!((state.borrow().config.language, lang::spanish(), cfg.get_es()), (language, spanish, spanish));
        }
        for (page, style) in [(0, 0), (1, 1), (2, 0), (2, 1), (2, 2), (7, 1), (8, 1), (9, 0), (9, 1), (10, 0), (3, 0)] {
            window.set_page(page);
            cfg.set_bar_style(style);
            cfg.set_player_on(page == 9);
            screen.request_redraw();
            let mut pixels = vec![PremultipliedRgbaColor::default(); (SIZE.0 * SIZE.1) as usize];
            // Once more, after the lists have made their rows.
            for _ in 0..2 {
                slint::platform::update_timers_and_animations();
                screen.request_redraw();
                screen.draw_if_needed(|r| {
                    r.render(&mut pixels, SIZE.0 as usize);
                });
                std::thread::sleep(Duration::from_millis(350));
            }
            let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.blue, p.green, p.red, 255]).collect();
            std::fs::write(dir.join(format!("studio{page}{style}_{}x{}.raw", SIZE.0, SIZE.1)), bytes).unwrap();
        }
        // The smallest window.
        screen.set_size(slint::PhysicalSize::new(860, 610));
        let mut pixels = vec![PremultipliedRgbaColor::default(); 860 * 610];
        slint::platform::update_timers_and_animations();
        screen.request_redraw();
        screen.draw_if_needed(|r| {
            r.render(&mut pixels, 860);
        });
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.blue, p.green, p.red, 255]).collect();
        std::fs::write(dir.join("studio-small_860x610.raw"), bytes).unwrap();
    }

    #[test]
    fn hex_colors() {
        assert_eq!(parse_hex("#0a84ff"), Some(Color::from_rgb_u8(10, 132, 255)));
        for bad in ["", "0a84ff", "#0a84f", "#0a84fg", "#ñññ", "#+a84ff0"] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
        assert!(presets().iter().all(|p| parse_hex(&p.hex).is_some() && parse_hex(&p.background_hex).is_some()));
    }
}
