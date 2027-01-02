<p align="center"><img src="assets/banner.jpg" alt="Onyx" width="760"></p>

[Español](README.es.md)

# Onyx

A minimalist taskbar, launcher and desktop menu for Windows 11, written in Rust. It replaces the native ones from the outside: no code is injected into other programs and no administrator rights are needed.

> **In development.** The right-click menu inside folders is still the one from Windows.

## Features

- **A bar on every display**, each with its own settings: floating dock, glass capsule or edge to edge, always visible or hidden until needed.
- **A dock that adapts.** When it is always visible, it stretches into a full-width strip while a window is maximized.
- **Launcher your way:** most used apps, a list from A to Z or only a search box, with optional cards for the time, weather, calendar, music and PC status.
- **Launcher on the Windows key.** `Win+E`, `Win+D` and the rest keep working. Over a full-screen game or video, the bar comes out with it.
- **Window previews** when the mouse rests on an app, with the music buttons if it is playing.
- **Drag apps** to put them in the order you like. Pinned ones stay first.
- **Right-click an app** to open a new window, pin it, close it or end its task. Middle-click opens another window.
- **Lock, sleep, restart or shut down** from the launcher or by right-clicking an empty part of the bar.
- **Status area** with other programs' icons, network and volume. Scroll over the speaker to change the volume.
- **Mixer** with the volume of each app, and a card with your connection and the Wi-Fi networks nearby.
- **Control panel** (optional) with network, Bluetooth, volume, brightness, music and themes in one card.
- **Spotify on the bar** (optional): cover, title, progress and buttons, without signing in. Other players work too.
- **Yours to customize:** colors, themes, font, space between apps, start icon (or your own picture), clock format, and optional icons such as Bluetooth or screenshots.
- **Its own desktop menu**, with room for your own commands.
- **Onyx Studio**, a visual editor that applies every change to the real bar at once. Nothing stays running when you close it.
- **English and Spanish.**
- About 30 MB of memory in Task Manager and no measurable CPU use while idle.

## Install

Download `onyx.exe` from [Releases](https://github.com/nickydesuu/onyx/releases/latest), put it in a folder of yours and open it. The first time, it downloads Onyx Studio (`onyx-studio.exe`) into the same folder; keep them together. The programs are not signed, so Windows may show a warning the first time. From then on Onyx opens with Windows; you can turn that off on the Behavior page of Onyx Studio.

To customize it, press the Windows key and type "onyx". To update, open **Updates** in Onyx Studio.

**Games with anti-cheat:** Onyx finds them by itself. While they are open it stays on screen, but it stops listening to the keyboard and the mouse and never simulates a key. The Windows key still opens the launcher: Windows announces it, and Onyx takes the place of Start. If you prefer the safest choice, the Games page can turn Onyx off completely until the game closes. No detection is perfect: if a game is missed, add it on the Games page of Onyx Studio. With any other full-screen program that is not a known browser or video player, it stops listening to the keyboard and the mouse.

## Back to Windows

The switch at the bottom left of Onyx Studio turns everything off and on again. Any of these also brings the original taskbar back:

1. `Ctrl+Shift+Alt+R`, which works even if Onyx hangs
2. Type "Restore Windows" in the launcher
3. `onyx.exe --restore`

A second, tiny process watches the first one and restores Windows if it crashes.

## Settings file

Everything lives in `%USERPROFILE%\.onyx\config.toml`, and the studio keeps your comments there. Your own desktop menu entries go like this:

```toml
[[menu.command]]
name = "My projects"
run = 'C:\Users\me\Projects'
```

## Known limits

- With an administrator program in front, the Windows key may open the usual Start menu.
- `Win+T`, `Win+B` and `Win+1…9` still point to the hidden native taskbar.
- Tray icons of administrator programs may not react to clicks.
- The clock does not open the calendar.
- The launcher does not support input methods such as Japanese or Chinese.

## Build

You need [Rust](https://rustup.rs) and the Visual Studio Build Tools with C++ and the Windows SDK.

```powershell
cargo test --workspace
cargo build --release
```

Pushing to `main` with a new `version` in `Cargo.toml` and its section in `CHANGELOG.md` publishes a release. The design notes are in [docs/DISENO.md](docs/DISENO.md), in Spanish.

## License

[MIT](LICENSE). Onyx Studio uses [Slint](https://slint.dev) under its royalty-free license.
