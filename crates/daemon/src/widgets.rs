//! Cards at the top of the launcher: clock, weather, calendar, music and how
//! busy the PC is. The user chooses which.

use crate::{app::Shared, bar::song_button, launcher::Command, status::glyph, win::tr};
use shell_core::config::{Clock, Widget};
use shell_ui::{Align, Canvas, Font, Rect, Rgba};
use win_hooks::{clock, media, system, weather};
use windows::core::Result;

pub const CARD_H: f32 = 128.0;
const GAP: f32 = 10.0;
const EDGE: f32 = 16.0;
const TEXT: Rgba = (1.0, 1.0, 1.0, 0.95);
const DIM: Rgba = (1.0, 1.0, 1.0, 0.55);
const LIGHT: Rgba = (0.99, 0.99, 0.99, 1.0);

/// Cards in each row: never more than three, and no lonely one if possible.
fn rows(n: usize) -> Vec<usize> {
    match n {
        0 => vec![],
        1..=3 => vec![n],
        4 => vec![2, 2],
        _ => vec![3, n - 3],
    }
}

/// Height of all of them, with the space around.
pub fn height(n: usize) -> f32 {
    let rows = rows(n).len() as f32;
    if n == 0 { 0.0 } else { rows * (CARD_H + GAP) + GAP }
}

/// Where each one goes, from the top left of the area.
fn places(n: usize, width: f32) -> Vec<Rect> {
    let mut out = Vec::new();
    for (row, count) in rows(n).into_iter().enumerate() {
        let w = (width - EDGE * 2.0 - GAP * (count - 1) as f32) / count as f32;
        for i in 0..count {
            out.push(Rect::new(EDGE + i as f32 * (w + GAP), GAP + row as f32 * (CARD_H + GAP), w, CARD_H));
        }
    }
    out
}

pub fn paint(s: &Shared, c: &Canvas, width: f32, load: system::Load, hover: Option<(f32, f32)>) -> Result<()> {
    let list = &s.config.launcher.widgets;
    for (w, r) in list.iter().zip(places(list.len(), width)) {
        c.fill(r, 14.0, (1.0, 1.0, 1.0, 0.06))?;
        c.stroke(r, 14.0, (1.0, 1.0, 1.0, 0.09))?;
        let inner = Rect::new(r.x + 14.0, r.y + 10.0, r.w - 28.0, r.h - 20.0);
        match w {
            Widget::Clock => clock_card(s, c, inner)?,
            Widget::Weather => weather_card(s, c, inner)?,
            Widget::Calendar => calendar_card(s, c, inner)?,
            Widget::Music => music_card(s, c, r, hover)?,
            Widget::System => system_card(s, c, inner, load)?,
        }
    }
    Ok(())
}

/// What a click does, if anything.
pub fn click(s: &Shared, width: f32, x: f32, y: f32) -> Option<Command> {
    let list = &s.config.launcher.widgets;
    let (w, r) = list.iter().zip(places(list.len(), width)).find(|(_, r)| r.contains(x, y))?;
    match w {
        Widget::Music if s.status.song().is_some() => {
            Some(song_part(r, x, y).map_or(Command::Player, Command::Song))
        }
        Widget::Weather if s.config.launcher.place.is_none() => Some(Command::Config),
        _ => None,
    }
}

fn font(size: f32, semibold: bool, align: Align) -> Font {
    Font { size, semibold, align }
}

fn clock_card(s: &Shared, c: &Canvas, r: Rect) -> Result<()> {
    // As on the bar, but always with both and on two lines.
    let how = Clock { time: true, seconds: false, date: "dddd, d MMMM".into(), ..s.config.clock.clone() };
    let (time, date) = clock::read(&how);
    let size = if how.hour12 { 33.0 } else { 43.0 };
    c.text(&time, Rect::new(r.x, r.y + 14.0, r.w, 52.0), font(size, true, Align::Center), TEXT)?;
    c.text(&date, Rect::new(r.x, r.y + 70.0, r.w, 20.0), font(13.0, false, Align::Center), DIM)
}

/// Picture and words for each code of the World Meteorological Organization.
fn sky(code: u32, day: bool) -> (&'static str, &'static str) {
    match code {
        0 if day => ("☀️", tr("Despejado", "Clear")),
        0 => ("🌙", tr("Despejado", "Clear")),
        1 | 2 if day => ("⛅", tr("Algo nuboso", "Partly cloudy")),
        1..=3 => ("☁️", tr("Nublado", "Cloudy")),
        45 | 48 => ("🌫️", tr("Niebla", "Fog")),
        51..=57 => ("🌦️", tr("Llovizna", "Drizzle")),
        61..=67 | 80..=82 => ("🌧️", tr("Lluvia", "Rain")),
        71..=77 | 85 | 86 => ("🌨️", tr("Nieve", "Snow")),
        95.. => ("⛈️", tr("Tormenta", "Storm")),
        _ => ("☁️", tr("Nublado", "Cloudy")),
    }
}

fn degrees(celsius: f32, fahrenheit: bool) -> String {
    let v = if fahrenheit { celsius * 1.8 + 32.0 } else { celsius };
    // Never "-0".
    format!("{}°", v.round() as i32)
}

fn weather_card(s: &Shared, c: &Canvas, r: Rect) -> Result<()> {
    let l = &s.config.launcher;
    let note = |text: &str| {
        c.text("⛅", Rect::new(r.x, r.y + 14.0, r.w, 44.0), font(32.0, false, Align::Center), DIM)?;
        c.text(text, Rect::new(r.x, r.y + 66.0, r.w, 20.0), font(12.0, false, Align::Center), DIM)
    };
    let Some(place) = &l.place else { return note(tr("Elige tu ciudad", "Choose your city")) };
    let Some(w) = weather::report(place) else { return note(tr("Sin datos del tiempo", "No weather yet")) };
    let (picture, words) = sky(w.code, w.day);
    let city = place.name.split(',').next().unwrap_or_default();
    c.text(city, Rect::new(r.x, r.y, r.w, 18.0), font(12.5, true, Align::Left), TEXT)?;
    c.text(picture, Rect::new(r.x + r.w - 52.0, r.y + 18.0, 52.0, 48.0), font(36.0, false, Align::Right), TEXT)?;
    let f = l.fahrenheit;
    c.text(&degrees(w.now, f), Rect::new(r.x, r.y + 20.0, r.w - 54.0, 46.0), font(37.0, true, Align::Left), TEXT)?;
    c.text(words, Rect::new(r.x, r.y + 70.0, r.w, 18.0), font(12.5, false, Align::Left), TEXT)?;
    let range = format!("↑ {}   ↓ {}", degrees(w.high, f), degrees(w.low, f));
    c.text(&range, Rect::new(r.x, r.y + 88.0, r.w, 18.0), font(12.0, false, Align::Left), DIM)
}

fn calendar_card(s: &Shared, c: &Canvas, r: Rect) -> Result<()> {
    let m = clock::month();
    // Narrow enough to stay readable in a wide card.
    let w = r.w.min(210.0);
    let (x, cell) = (r.x + (r.w - w) / 2.0, w / 7.0);
    c.text(&m.title, Rect::new(x, r.y - 3.0, w, 16.0), font(11.5, true, Align::Center), TEXT)?;
    let row = 15.0;
    for (i, head) in m.heads.iter().enumerate() {
        c.text(head, Rect::new(x + i as f32 * cell, r.y + 13.0, cell, row), font(9.5, false, Align::Center), DIM)?;
    }
    for day in 1..=m.days {
        let at = m.first + day - 1;
        let r = Rect::new(x + (at % 7) as f32 * cell, r.y + 28.0 + (at / 7) as f32 * (row - 1.0), cell, row);
        let today = day == m.today;
        if today {
            let d = 15.0;
            c.fill(Rect::new(r.x + (r.w - d) / 2.0, r.y + (r.h - d) / 2.0, d, d), d / 2.0, s.accent())?;
        }
        let dark = today && shell_ui::is_bright(s.accent());
        let ink = if dark { (0.05, 0.05, 0.06, 1.0) } else if today { LIGHT } else { TEXT };
        c.text(&day.to_string(), r, font(10.0, today, Align::Center), ink)?;
    }
    Ok(())
}

fn system_card(s: &Shared, c: &Canvas, r: Rect, load: system::Load) -> Result<()> {
    let all = [(tr("Procesador", "Processor"), load.cpu), (tr("Memoria", "Memory"), load.memory), (tr("Disco", "Disk"), load.disk)];
    for (i, (name, v)) in all.into_iter().enumerate() {
        let y = r.y + i as f32 * 36.0;
        c.text(name, Rect::new(r.x, y, r.w - 44.0, 18.0), font(12.0, false, Align::Left), DIM)?;
        let number = format!("{}%", (v * 100.0).round() as u32);
        c.text(&number, Rect::new(r.x + r.w - 44.0, y, 44.0, 18.0), font(12.0, true, Align::Right), TEXT)?;
        let bar = Rect::new(r.x, y + 21.0, r.w, 6.0);
        c.fill(bar, 3.0, (1.0, 1.0, 1.0, 0.13))?;
        // Red when it is about to run out.
        let color = if v > 0.9 { (0.95, 0.36, 0.34, 1.0) } else { s.accent() };
        c.fill(Rect::new(bar.x, bar.y, (bar.w * v).max(6.0), bar.h), 3.0, color)?;
    }
    Ok(())
}

fn song_spots(r: Rect) -> [(media::Command, f32, f32); 3] {
    let (x, y) = (r.x + r.w / 2.0, r.y + r.h - 27.0);
    [(media::Command::Previous, x - 42.0, y), (media::Command::Toggle, x, y), (media::Command::Next, x + 42.0, y)]
}

fn song_part(r: Rect, x: f32, y: f32) -> Option<media::Command> {
    let near = |(_, bx, by): &(media::Command, f32, f32)| (x - bx).abs() <= 19.0 && (y - by).abs() <= 19.0;
    song_spots(r).into_iter().find(near).map(|b| b.0)
}

/// Light over a darkened picture, whatever the colors of the launcher.
fn music_card(s: &Shared, c: &Canvas, r: Rect, hover: Option<(f32, f32)>) -> Result<()> {
    let Some(song) = s.status.song() else {
        let middle = Rect::new(r.x, r.y + 26.0, r.w, 40.0);
        glyph(c, '\u{E8D6}', middle, 28.0, DIM)?;
        let text = tr("No suena nada", "Nothing is playing");
        return c.text(text, Rect::new(r.x, r.y + 76.0, r.w, 20.0), font(12.0, false, Align::Center), DIM);
    };
    if let Some(bmp) = &s.cover {
        c.picture(bmp, r, 14.0, 1.0)?;
    }
    c.fill(r, 14.0, (0.03, 0.03, 0.04, 0.62))?;
    let w = r.w - 24.0;
    let title = if song.artist.is_empty() { 26.0 } else { 16.0 };
    c.text(&song.title, Rect::new(r.x + 12.0, r.y + title, w, 20.0), font(13.5, true, Align::Center), LIGHT)?;
    c.text(&song.artist, Rect::new(r.x + 12.0, r.y + 36.0, w, 18.0), font(12.0, false, Align::Center), (0.99, 0.99, 0.99, 0.8))?;
    if let Some((at, _)) = song.progress() {
        let line = Rect::new(r.x + 16.0, r.y + 66.0, r.w - 32.0, 3.0);
        c.fill(line, 1.5, (0.99, 0.99, 0.99, 0.25))?;
        c.fill(Rect::new(line.x, line.y, (line.w * at).max(3.0), 3.0), 1.5, LIGHT)?;
    }
    let over = hover.and_then(|(x, y)| song_part(r, x, y));
    for (b, x, y) in song_spots(r) {
        song_button(c, b, (x, y), 1.1, song.playing, s.accent(), LIGHT, over == Some(b))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_never_overlap_and_fit() {
        for n in 0..=5 {
            let all = places(n, 640.0);
            assert_eq!(all.len(), n);
            for (i, a) in all.iter().enumerate() {
                assert!(a.x >= 0.0 && a.x + a.w <= 640.0 && a.y + a.h <= height(n));
                let apart = |b: &Rect| a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(all[..i].iter().all(apart), "{i} of {n}");
            }
        }
    }

    #[test]
    fn temperatures() {
        assert_eq!((degrees(-0.3, false), degrees(20.0, true)), ("0°".into(), "68°".into()));
    }
}
