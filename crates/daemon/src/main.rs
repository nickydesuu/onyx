#![windows_subsystem = "windows"]

mod app;
mod bar;
mod flyout;
mod guard;
mod launcher;
mod log;
mod menu;
mod peek;
mod status;
mod studio;
mod widgets;
mod win;

use win_hooks::{autostart, logon_task, signal::Presence, start_menu, taskbar};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

fn main() {
    std::panic::set_hook(Box::new(|p| log::write(&format!("PANIC {p}"))));
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    shell_core::files::adopt_old_home();
    shell_core::lang::set_system(win::system_spanish());
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--guard", pid] => guard::run(pid.parse().unwrap_or(0)),
        ["--after-game"] => guard::wait_for_game(),
        // Works with or without a running daemon, even a frozen one.
        ["--restore"] | ["--quit"] => guard::stop_everything(),
        [] => run(),
        [logon_task::ARGUMENT] if autostart::is_wanted() => {
            wait_for_taskbar();
            run();
        }
        // Turned off in Task Manager.
        [logon_task::ARGUMENT] => {}
        _ => std::process::exit(2),
    }
}

/// Signing in, this can be running before Explorer has its taskbar ready, and
/// what it says about it before then is not to be trusted.
fn wait_for_taskbar() {
    for _ in 0..600 {
        if taskbar::any_visible() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
}

fn run() {
    let Some(_presence) = Presence::daemon() else { return };
    log::start();
    if let Ok(exe) = std::env::current_exe() {
        autostart::on_start(&exe, &app::config_path());
    }
    studio::install();
    if let Ok(exe) = std::env::current_exe() {
        let seen = shell_core::files::home().join("icons.txt");
        start_menu::refresh_icons(&exe, env!("CARGO_PKG_VERSION"), &seen);
    }
    // A leftover journal means the last run was cut short: start from a clean
    // Windows so the original state is never lost.
    if shell_core::journal::Journal::read().is_some() {
        log::write("previous run did not finish cleanly, restoring first");
        taskbar::restore();
    }
    let games = app::load_config().games;
    if games.mode == shell_core::config::GameMode::Off {
        if let Some(name) = win_hooks::games::running(&games.list) {
            log::write(&format!("{name} is open, waiting for it to close"));
            drop(_presence);
            return guard::wait_for_game();
        }
    }
    if let Err(e) = app::run() {
        log::write(&format!("fatal: {e}"));
        taskbar::restore();
        std::process::exit(1);
    }
}
