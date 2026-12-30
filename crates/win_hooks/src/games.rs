//! Finds games protected by an anti-cheat, so that Onyx can turn itself off
//! while they are open. Looks at the names of programs and at the files next to
//! them, never inside a game.

use crate::apps::{self, AppWindow};
use std::{collections::HashMap, fs, path::Path, sync::Mutex};
use windows::Win32::{
    Foundation::CloseHandle,
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    },
};

/// Anti-cheats that only run together with a game. The ones that start with
/// Windows, such as Vanguard, would keep Onyx off for ever.
const ANTI_CHEATS: [&str; 5] =
    ["easyanticheat.exe", "easyanticheat_eos.exe", "beservice.exe", "beservice_x64.exe", "start_protected_game.exe"];

/// These count while they have a window: some, like Roblox, stay in the
/// background from the moment Windows starts.
const GAMES: [&str; 36] = [
    "fortniteclient-win64-shipping.exe",
    "fortnitelauncher.exe",
    "valorant.exe",
    "valorant-win64-shipping.exe",
    "league of legends.exe",
    "robloxplayerbeta.exe",
    "r5apex.exe",
    "r5apex_dx12.exe",
    "cs2.exe",
    "cod.exe",
    "tslgame.exe",
    "rustclient.exe",
    "rainbowsix.exe",
    "rainbowsix_vulkan.exe",
    "rainbowsix_dx11.exe",
    "escapefromtarkov.exe",
    "destiny2.exe",
    "deadbydaylight-win64-shipping.exe",
    "gta5.exe",
    "gta5_enhanced.exe",
    "fc25.exe",
    "fc26.exe",
    "fc27.exe",
    "bf2042.exe",
    "bf6.exe",
    "overwatch.exe",
    "eldenring.exe",
    "genshinimpact.exe",
    "starrail.exe",
    "zenlesszonezero.exe",
    "marvel-win64-shipping.exe",
    "discovery.exe",
    "pioneergame.exe",
    "huntgame.exe",
    "dayz_x64.exe",
    "seaofthieves.exe",
];

/// "C:\Games\Foo.EXE" and "foo" are the same program.
pub fn file_name(program: &str) -> String {
    let name = program.trim().rsplit(['\\', '/']).next().unwrap_or_default().to_lowercase();
    if name.is_empty() || name.ends_with(".exe") { name } else { format!("{name}.exe") }
}

fn is_game(exe: &str, own: &[String]) -> bool {
    let name = file_name(exe);
    !name.is_empty() && (GAMES.contains(&name.as_str()) || own.iter().any(|o| file_name(o) == name))
}

/// Files and folders that anti-cheats leave inside a game.
fn is_anti_cheat_file(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "battleye"
        || n == "start_protected_game.exe"
        || ["easyanticheat", "eaanticheat", "anticheatexpert", "gameguard", "xigncode", "nprotect"]
            .iter()
            .any(|s| n.starts_with(s))
}

/// Folders shared by many programs: what they hold says nothing about one.
fn is_shared_folder(dir: &Path) -> bool {
    const SHARED: [&str; 18] = [
        "common", "steamapps", "steam", "epic games", "riot games", "xboxgames", "ea games", "gog games", "games",
        "program files", "program files (x86)", "windowsapps", "programdata", "windows", "users", "local", "roaming",
        "programs",
    ];
    match dir.file_name() {
        Some(n) => SHARED.contains(&n.to_string_lossy().to_lowercase().as_str()),
        // The root of a drive.
        None => true,
    }
}

/// Whether the game that `exe` belongs to brings an anti-cheat. The program is
/// often a few folders below the top of the game, so this climbs from it.
fn brings_anti_cheat(exe: &Path) -> bool {
    exe.ancestors().skip(1).take(5).take_while(|d| !is_shared_folder(d)).any(|dir| {
        let Ok(items) = fs::read_dir(dir) else { return false };
        items.flatten().take(3000).any(|i| is_anti_cheat_file(&i.file_name().to_string_lossy()))
    })
}

/// Same answer, reading the disk only the first time for each program.
fn is_protected(exe: &str) -> bool {
    static SEEN: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
    if exe.is_empty() {
        return false;
    }
    let known = SEEN.lock().ok().and_then(|s| s.as_ref()?.get(exe).copied());
    known.unwrap_or_else(|| {
        let answer = brings_anti_cheat(Path::new(exe));
        if let Ok(mut s) = SEEN.lock() {
            s.get_or_insert_default().insert(exe.to_string(), answer);
        }
        answer
    })
}

/// Game among the windows already listed.
pub fn among(windows: &[AppWindow], own: &[String]) -> Option<String> {
    windows.iter().find(|w| is_game(&w.exe, own) || is_protected(&w.exe)).map(|w| file_name(&w.exe))
}

/// Name of the game or anti-cheat that is running, if any.
pub fn running(own: &[String]) -> Option<String> {
    anti_cheat().or_else(|| among(&apps::all(), own))
}

fn anti_cheat() -> Option<String> {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = None;
        let mut more = Process32FirstW(snapshot, &mut e).is_ok();
        while more && found.is_none() {
            let end = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            let name = String::from_utf16_lossy(&e.szExeFile[..end]).to_lowercase();
            found = ANTI_CHEATS.contains(&name.as_str()).then_some(name);
            more = Process32NextW(snapshot, &mut e).is_ok();
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_games_are_found_by_their_anti_cheat() {
        let base = std::env::temp_dir().join(format!("onyx-games-{}", std::process::id()));
        let common = base.join("steamapps").join("common");
        let place = |game: &str, inside: &str, extra: Option<&str>| {
            let exe = common.join(game).join(inside).join("game.exe");
            fs::create_dir_all(exe.parent().unwrap()).unwrap();
            fs::write(&exe, "").unwrap();
            if let Some(e) = extra {
                fs::create_dir_all(common.join(game).join(e)).unwrap();
            }
            exe
        };
        // Unreal games keep their program three folders down.
        assert!(brings_anti_cheat(&place("Protected", r"Title\Binaries\Win64", Some("EasyAntiCheat"))));
        assert!(brings_anti_cheat(&place("Other", "", Some("BattlEye"))));
        // A neighbour with an anti-cheat does not count.
        assert!(!brings_anti_cheat(&place("Story", "bin", None)));
        fs::remove_dir_all(&base).unwrap();
    }

    /// Shows what it says about the programs open now: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn programs_open_now() {
        for w in apps::all() {
            println!("open {} -> {}", file_name(&w.exe), is_game(&w.exe, &[]) || is_protected(&w.exe));
        }
        println!("anti-cheat running: {:?}", anti_cheat());
    }

    #[test]
    fn names_match_however_they_are_written() {
        let own = ["My Game".to_string(), r"D:\Games\Other.EXE".into(), "  ".into()];
        for exe in [r"C:\Epic\FortniteClient-Win64-Shipping.exe", r"C:\x\my game.exe", "OTHER.exe"] {
            assert!(is_game(exe, &own), "{exe}");
        }
        for exe in ["", r"C:\Fortnite\notes.exe", "brave.exe", "game.exe"] {
            assert!(!is_game(exe, &own), "{exe}");
        }
        assert!(GAMES.iter().chain(&ANTI_CHEATS).all(|n| file_name(n) == **n), "lists are in lower case");
    }
}
