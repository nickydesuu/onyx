//! Cards at the top of the launcher. The user chooses which, where and how big.

use crate::{app::Shared, bar::song_button, launcher::Command, status, status::glyph, win::tr};
use shell_core::{
    board::{self, Card, Widget, COLUMNS},
    config::Clock,
    presets,
};
use shell_ui::{Align, Canvas, Font, Rect, Rgba};
use win_hooks::{clock, media, system, weather};
use windows::core::Result;

const GAP: f32 = 10.0;
const EDGE: f32 = 16.0;
const ROW_H: f32 = 59.0;
const TEXT: Rgba = (1.0, 1.0, 1.0, 0.95);
const DIM: Rgba = (1.0, 1.0, 1.0, 0.55);
const HOVER: Rgba = (1.0, 1.0, 1.0, 0.12);
const LIGHT: Rgba = (0.99, 0.99, 0.99, 1.0);
const RED: Rgba = (0.95, 0.36, 0.34, 1.0);

/// Rows that fit in some height.
pub fn rows_in(height: f32) -> u32 {
    ((height - GAP) / (ROW_H + GAP)).max(0.0) as u32
}

/// The ones that can be seen, with a limit of rows.
pub fn shown(cards: &[Card], rows: u32) -> impl Iterator<Item = &Card> {
    cards.iter().filter(move |c| c.y + c.h <= rows)
}

/// Height of those, with the space around.
pub fn height(cards: &[Card], rows: u32) -> f32 {
    let seen: Vec<Card> = shown(cards, rows).copied().collect();
    match board::rows(&seen) {
        0 => 0.0,
        n => GAP + n as f32 * (ROW_H + GAP),
    }
}

fn place(c: &Card, width: f32) -> Rect {
    let cell = (width - EDGE * 2.0 - GAP * (COLUMNS - 1) as f32) / COLUMNS as f32;
    let along = |n: u32, size: f32| n as f32 * (size + GAP);
    Rect::new(
        EDGE + along(c.x, cell),
        GAP + along(c.y, ROW_H),
        along(c.w, cell) - GAP,
        along(c.h, ROW_H) - GAP,
    )
}

/// What the cards show that has to be measured.
pub struct View<'a> {
    pub s: &'a Shared,
    pub width: f32,
    pub rows: u32,
    pub load: system::Load,
    pub hover: Option<(f32, f32)>,
}

impl View<'_> {
    pub fn paint(&self, c: &Canvas) -> Result<()> {
        for card in shown(&self.s.config.launcher.cards, self.rows) {
            let r = place(card, self.width);
            c.fill(r, 14.0, (1.0, 1.0, 1.0, 0.06))?;
            c.stroke(r, 14.0, (1.0, 1.0, 1.0, 0.09))?;
            c.clipped(r, |c| self.card(c, card.kind, r))?;
        }
        Ok(())
    }

    fn card(&self, c: &Canvas, kind: Widget, r: Rect) -> Result<()> {
        let l = &self.s.config.launcher;
        let load = self.load;
        match kind {
            Widget::Clock => self.clock(c, r),
            Widget::Analog => self.analog(c, r),
            Widget::Date => self.date(c, r),
            Widget::Calendar => self.calendar(c, r),
            Widget::Countdown => self.countdown(c, r),
            Widget::Weather => self.weather(c, r),
            Widget::Forecast => self.forecast(c, r),
            Widget::Sun => match self.report() {
                Some(w) => {
                    let text = format!("{} – {}", w.sunrise, w.sunset);
                    self.line(c, r, '\u{E706}', &text, tr("Sale y se pone el sol", "Sunrise and sunset"))
                }
                None => self.line(c, r, '\u{E706}', kind.name(), self.no_weather()),
            },
            Widget::Music => self.music(c, r),
            Widget::Volume => self.volume(c, r),
            Widget::System => self.system(c, r),
            Widget::Cpu => self.gauge(c, r, kind, load.cpu),
            Widget::Memory => self.gauge(c, r, kind, load.memory),
            Widget::Disk => self.gauge(c, r, kind, load.disk),
            Widget::Network => self.network(c, r),
            Widget::Battery => match self.s.status.battery() {
                Some((percent, plugged)) => {
                    let note = if plugged { tr("Enchufado", "Plugged in") } else { tr("Con batería", "On battery") };
                    self.line(c, r, self.s.status.battery_glyph(), &format!("{percent}%"), note)
                }
                None => self.line(c, r, '\u{E83F}', kind.name(), tr("Este PC no tiene", "This PC has none")),
            },
            Widget::Uptime => self.line(c, r, '\u{E7E8}', &uptime(system::minutes_on()), kind.name()),
            Widget::Folders | Widget::Tools | Widget::Themes => self.buttons(c, kind, r),
            Widget::Note => {
                let text = if l.note.is_empty() { tr("Escribe tu nota en el estudio", "Write your note in the studio") } else { &l.note };
                let color = if l.note.is_empty() { DIM } else { TEXT };
                c.paragraph(text, Rect::new(r.x + 14.0, r.y + 10.0, r.w - 28.0, r.h - 20.0), font(13.0, false, Align::Left), color)
            }
            Widget::Photo => match self.s.photo() {
                Some(bmp) => c.picture(&bmp, r, 14.0, 1.0),
                None => self.notice(c, r, '\u{E91B}', tr("Elige una foto", "Choose a photo")),
            },
        }
    }

    fn over(&self, r: Rect) -> bool {
        self.hover.is_some_and(|(x, y)| r.contains(x, y))
    }

    /// An empty card that says why.
    fn notice(&self, c: &Canvas, r: Rect, icon: char, text: &str) -> Result<()> {
        if r.h < 90.0 {
            return glyph(c, icon, r, 22.0, DIM);
        }
        let mid = r.y + r.h / 2.0;
        glyph(c, icon, Rect::new(r.x, mid - 36.0, r.w, 36.0), 26.0, DIM)?;
        c.text(text, Rect::new(r.x + 6.0, mid + 6.0, r.w - 12.0, 20.0), font(12.0, false, Align::Center), DIM)
    }

    /// Symbol, something important and what it is, in one row or more.
    fn line(&self, c: &Canvas, r: Rect, icon: char, title: &str, note: &str) -> Result<()> {
        let mid = r.y + r.h / 2.0;
        glyph(c, icon, Rect::new(r.x + 12.0, mid - 16.0, 32.0, 32.0), 20.0, self.s.accent())?;
        let w = r.w - 66.0;
        c.text(title, Rect::new(r.x + 54.0, mid - 20.0, w, 21.0), font(15.0, true, Align::Left), TEXT)?;
        c.text(note, Rect::new(r.x + 54.0, mid + 1.0, w, 17.0), font(11.5, false, Align::Left), DIM)
    }

    fn clock(&self, c: &Canvas, r: Rect) -> Result<()> {
        // As on the bar, but always with both.
        let how = Clock { time: true, date: "dddd, d MMMM".into(), ..self.s.config.clock.clone() };
        let (time, date) = clock::read(&how);
        // As big as the card allows, leaving room for the date.
        let dated = r.h > 90.0;
        let tall = r.h * if dated { 0.5 } else { 0.72 };
        let one = self.s.gfx.text_width(clock::widest(&how), font(10.0, true, Align::Center)) / 10.0;
        let size = (tall * 0.75).min((r.w - 24.0) / one.max(1.0));
        let block = if dated { size * 1.25 + 22.0 } else { size * 1.25 };
        let top = r.y + (r.h - block) / 2.0;
        c.text(&time, Rect::new(r.x, top, r.w, size * 1.25), font(size, true, Align::Center), TEXT)?;
        if dated {
            let at = Rect::new(r.x + 6.0, top + size * 1.25 + 2.0, r.w - 12.0, 20.0);
            c.text(&date, at, font(13.0, false, Align::Center), DIM)?;
        }
        Ok(())
    }

    fn analog(&self, c: &Canvas, r: Rect) -> Result<()> {
        let (h, m, s) = clock::hands();
        let radius = r.w.min(r.h) / 2.0 - 10.0;
        let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        c.ring(Rect::new(x - radius, y - radius, radius * 2.0, radius * 2.0), 1.5, (1.0, 1.0, 1.0, 0.22))?;
        // `turn` goes from 0 to 1, clockwise from the top.
        let point = |turn: f32, length: f32| {
            let a = turn * std::f32::consts::TAU;
            (x + a.sin() * length * radius, y - a.cos() * length * radius)
        };
        for i in 0..12 {
            let turn = i as f32 / 12.0;
            let (from, strong) = if i % 3 == 0 { (0.80, 0.8) } else { (0.88, 0.35) };
            c.line(point(turn, from), point(turn, 0.95), 1.6, (1.0, 1.0, 1.0, strong))?;
        }
        let minute = (m as f32 + s as f32 / 60.0) / 60.0;
        c.line((x, y), point(((h % 12) as f32 + minute) / 12.0, 0.5), 3.6, TEXT)?;
        c.line((x, y), point(minute, 0.74), 2.6, TEXT)?;
        c.line((x, y), point(s as f32 / 60.0, 0.82), 1.3, self.s.accent())?;
        c.fill(Rect::new(x - 3.0, y - 3.0, 6.0, 6.0), 3.0, self.s.accent())
    }

    fn date(&self, c: &Canvas, r: Rect) -> Result<()> {
        let mid = r.y + r.h / 2.0;
        let small = font(12.5, true, Align::Center);
        c.text(&clock::sample("dddd"), Rect::new(r.x + 4.0, mid - 48.0, r.w - 8.0, 18.0), small, self.s.accent())?;
        c.text(&clock::sample("d "), Rect::new(r.x, mid - 32.0, r.w, 58.0), font(46.0, true, Align::Center), TEXT)?;
        c.text(&clock::sample("MMMM"), Rect::new(r.x + 4.0, mid + 28.0, r.w - 8.0, 18.0), font(12.5, false, Align::Center), DIM)
    }

    fn calendar(&self, c: &Canvas, r: Rect) -> Result<()> {
        let m = clock::month();
        // The usual card is 128 units high.
        let k = (r.h / 128.0).min(1.45);
        let w = (r.w - 24.0).min(210.0 * k);
        let (x, top, cell) = (r.x + (r.w - w) / 2.0, r.y + (r.h - 128.0 * k) / 2.0, w / 7.0);
        let size = |n: f32| n * k;
        c.text(&m.title, Rect::new(x, top + 7.0 * k, w, 16.0 * k), font(size(11.5), true, Align::Center), TEXT)?;
        for (i, head) in m.heads.iter().enumerate() {
            let at = Rect::new(x + i as f32 * cell, top + 23.0 * k, cell, 15.0 * k);
            c.text(head, at, font(size(9.5), false, Align::Center), DIM)?;
        }
        for day in 1..=m.days {
            let at = m.first + day - 1;
            let (col, row) = ((at % 7) as f32, (at / 7) as f32);
            let r = Rect::new(x + col * cell, top + (38.0 + row * 14.0) * k, cell, 15.0 * k);
            let today = day == m.today;
            if today {
                let d = 15.0 * k;
                c.fill(Rect::new(r.x + (r.w - d) / 2.0, r.y, d, d), d / 2.0, self.s.accent())?;
            }
            let dark = today && shell_ui::is_bright(self.s.accent());
            let ink = if dark { (0.05, 0.05, 0.06, 1.0) } else if today { LIGHT } else { TEXT };
            c.text(&day.to_string(), r, font(size(10.0), today, Align::Center), ink)?;
        }
        Ok(())
    }

    fn countdown(&self, c: &Canvas, r: Rect) -> Result<()> {
        let l = &self.s.config.launcher;
        let Some(days) = clock::days_until(&l.countdown_date) else {
            return self.notice(c, r, '\u{E916}', tr("Elige una fecha", "Choose a date"));
        };
        let name = if l.countdown_name.is_empty() { Widget::Countdown.name() } else { &l.countdown_name };
        let (number, note) = match days {
            0 => (tr("¡Hoy!", "Today!").to_string(), String::new()),
            1 => ("1".into(), tr("día para", "day until").into()),
            d if d > 0 => (d.to_string(), tr("días para", "days until").into()),
            d => ((-d).to_string(), tr("días desde", "days since").into()),
        };
        if r.h < 90.0 {
            return self.line(c, r, '\u{E916}', &format!("{number} {}", note.split(' ').next().unwrap_or_default()), name);
        }
        let mid = r.y + r.h / 2.0;
        c.text(&number, Rect::new(r.x, mid - 52.0, r.w, 54.0), font(42.0, true, Align::Center), self.s.accent())?;
        c.text(&note, Rect::new(r.x, mid + 2.0, r.w, 17.0), font(12.0, false, Align::Center), DIM)?;
        c.text(name, Rect::new(r.x + 8.0, mid + 19.0, r.w - 16.0, 20.0), font(13.5, true, Align::Center), TEXT)
    }

    fn report(&self) -> Option<weather::Report> {
        weather::report(self.s.config.launcher.place.as_ref()?)
    }

    fn no_weather(&self) -> &'static str {
        match self.s.config.launcher.place {
            None => tr("Elige tu ciudad", "Choose your city"),
            Some(_) => tr("Sin datos del tiempo", "No weather yet"),
        }
    }

    fn weather(&self, c: &Canvas, r: Rect) -> Result<()> {
        let l = &self.s.config.launcher;
        let (Some(place), Some(w)) = (&l.place, self.report()) else {
            return self.notice(c, r, '\u{E753}', self.no_weather());
        };
        let (picture, words) = sky(w.code, w.day);
        let r = Rect::new(r.x + 14.0, r.y + 10.0, r.w - 28.0, r.h - 20.0);
        let city = place.name.split(',').next().unwrap_or_default();
        c.text(city, Rect::new(r.x, r.y, r.w, 18.0), font(12.5, true, Align::Left), TEXT)?;
        c.text(picture, Rect::new(r.x + r.w - 52.0, r.y + 18.0, 52.0, 48.0), font(36.0, false, Align::Right), TEXT)?;
        let f = l.fahrenheit;
        c.text(&degrees(w.now, f), Rect::new(r.x, r.y + 20.0, r.w - 54.0, 46.0), font(37.0, true, Align::Left), TEXT)?;
        c.text(words, Rect::new(r.x, r.y + 70.0, r.w, 18.0), font(12.5, false, Align::Left), TEXT)?;
        if let Some(d) = w.days.first() {
            let range = format!("↑ {}   ↓ {}", degrees(d.high, f), degrees(d.low, f));
            c.text(&range, Rect::new(r.x, r.y + 88.0, r.w, 18.0), font(12.0, false, Align::Left), DIM)?;
        }
        Ok(())
    }

    fn forecast(&self, c: &Canvas, r: Rect) -> Result<()> {
        let Some(w) = self.report() else { return self.notice(c, r, '\u{E753}', self.no_weather()) };
        let f = self.s.config.launcher.fahrenheit;
        // Today has its own card.
        let n = (((r.w - 16.0) / 72.0) as usize).clamp(1, 6);
        let days: Vec<_> = w.days.iter().skip(1).take(n).collect();
        let cell = (r.w - 16.0) / days.len().max(1) as f32;
        for (i, d) in days.into_iter().enumerate() {
            let x = r.x + 8.0 + i as f32 * cell;
            let mid = r.y + r.h / 2.0;
            let row = |y: f32, h: f32| Rect::new(x, mid + y, cell, h);
            c.text(&d.name, row(-54.0, 18.0), font(12.0, true, Align::Center), TEXT)?;
            c.text(sky(d.code, true).0, row(-36.0, 40.0), font(28.0, false, Align::Center), TEXT)?;
            c.text(&degrees(d.high, f), row(8.0, 20.0), font(14.0, true, Align::Center), TEXT)?;
            c.text(&degrees(d.low, f), row(27.0, 18.0), font(12.0, false, Align::Center), DIM)?;
        }
        Ok(())
    }

    /// Light over a darkened picture, whatever the colors of the launcher.
    fn music(&self, c: &Canvas, r: Rect) -> Result<()> {
        let Some(song) = self.s.status.song() else {
            return self.notice(c, r, '\u{E8D6}', tr("No suena nada", "Nothing is playing"));
        };
        if let Some(bmp) = &self.s.cover {
            c.picture(bmp, r, 14.0, 1.0)?;
        }
        c.fill(r, 14.0, (0.03, 0.03, 0.04, 0.62))?;
        let w = r.w - 24.0;
        let mid = r.y + r.h / 2.0;
        let title = if song.artist.is_empty() { -38.0 } else { -48.0 };
        c.text(&song.title, Rect::new(r.x + 12.0, mid + title, w, 20.0), font(13.5, true, Align::Center), LIGHT)?;
        let artist = Rect::new(r.x + 12.0, mid - 28.0, w, 18.0);
        c.text(&song.artist, artist, font(12.0, false, Align::Center), (0.99, 0.99, 0.99, 0.8))?;
        if let Some((at, _)) = song.progress() {
            let line = Rect::new(r.x + 16.0, mid + 2.0, r.w - 32.0, 3.0);
            c.fill(line, 1.5, (0.99, 0.99, 0.99, 0.25))?;
            c.fill(Rect::new(line.x, line.y, (line.w * at).max(3.0), 3.0), 1.5, LIGHT)?;
        }
        let over = self.hover.and_then(|(x, y)| song_part(r, x, y));
        for (b, x, y) in song_spots(r) {
            song_button(c, b, (x, y), 1.1, song.playing, self.s.accent(), LIGHT, over == Some(b))?;
        }
        Ok(())
    }

    fn volume(&self, c: &Canvas, r: Rect) -> Result<()> {
        let v = self.s.status.volume.unwrap_or_default();
        let button = speaker(r);
        if self.over(button) {
            c.fill(button, 10.0, HOVER)?;
        }
        glyph(c, status::volume_glyph(self.s.status.volume), button, 18.0, TEXT)?;
        let t = track(r);
        let color = if v.muted { (1.0, 1.0, 1.0, 0.3) } else { self.s.accent() };
        let filled = t.h + (t.w - t.h) * v.level.clamp(0.0, 1.0);
        c.fill(t, t.h / 2.0, (1.0, 1.0, 1.0, 0.13))?;
        c.fill(Rect::new(t.x, t.y, filled, t.h), t.h / 2.0, color)?;
        c.fill(Rect::new(t.x + filled - t.h, t.y, t.h, t.h), t.h / 2.0, LIGHT)?;
        let number = format!("{}%", (v.level * 100.0).round() as u32);
        c.text(&number, Rect::new(t.x + t.w, r.y, r.x + r.w - t.x - t.w - 12.0, r.h), font(12.5, true, Align::Right), TEXT)
    }

    fn system(&self, c: &Canvas, r: Rect) -> Result<()> {
        let l = self.load;
        let r = Rect::new(r.x + 14.0, r.y + (r.h - 108.0) / 2.0, r.w - 28.0, 108.0);
        for (i, (kind, v)) in [(Widget::Cpu, l.cpu), (Widget::Memory, l.memory), (Widget::Disk, l.disk)].into_iter().enumerate() {
            let y = r.y + i as f32 * 36.0;
            c.text(kind.name(), Rect::new(r.x, y, r.w - 44.0, 18.0), font(12.0, false, Align::Left), DIM)?;
            let at = Rect::new(r.x + r.w - 44.0, y, 44.0, 18.0);
            c.text(&percent(v), at, font(12.0, true, Align::Right), TEXT)?;
            let bar = Rect::new(r.x, y + 21.0, r.w, 6.0);
            c.fill(bar, 3.0, (1.0, 1.0, 1.0, 0.13))?;
            c.fill(Rect::new(bar.x, bar.y, (bar.w * v).max(6.0), bar.h), 3.0, self.level(v))?;
        }
        Ok(())
    }

    /// Red when it is about to run out.
    fn level(&self, v: f32) -> Rgba {
        if v > 0.9 { RED } else { self.s.accent() }
    }

    fn gauge(&self, c: &Canvas, r: Rect, kind: Widget, v: f32) -> Result<()> {
        let d = (r.w - 20.0).min(r.h - 44.0);
        let ring = Rect::new(r.x + (r.w - d) / 2.0, r.y + (r.h - d - 24.0) / 2.0, d, d);
        c.ring(ring, 7.0, (1.0, 1.0, 1.0, 0.13))?;
        c.arc(ring, 7.0, v, self.level(v))?;
        c.text(&percent(v), ring, font(15.0, true, Align::Center), TEXT)?;
        let name = Rect::new(r.x + 2.0, ring.y + d + 5.0, r.w - 4.0, 18.0);
        c.text(kind.name(), name, font(11.5, false, Align::Center), DIM)
    }

    fn network(&self, c: &Canvas, r: Rect) -> Result<()> {
        let mid = r.y + r.h / 2.0;
        for (i, (icon, v)) in [('\u{E74B}', self.load.down), ('\u{E74A}', self.load.up)].into_iter().enumerate() {
            let y = mid - 23.0 + i as f32 * 23.0;
            glyph(c, icon, Rect::new(r.x + 12.0, y, 24.0, 23.0), 12.0, self.s.accent())?;
            c.text(&speed(v), Rect::new(r.x + 42.0, y, r.w - 54.0, 23.0), font(13.5, true, Align::Left), TEXT)?;
        }
        Ok(())
    }

    fn buttons(&self, c: &Canvas, kind: Widget, r: Rect) -> Result<()> {
        for (b, at) in buttons(self.s, kind, r) {
            let over = self.over(at);
            if over {
                c.fill(at, 10.0, HOVER)?;
            }
            match b {
                Command::Theme(p) => {
                    let (r, g, b) = shell_core::config::rgb(p.accent).unwrap_or_default();
                    let on = p.is_on(&self.s.config.theme);
                    let dot = Rect::new(at.x + at.w / 2.0 - 7.0, at.y + 5.0, 14.0, 14.0);
                    c.fill(dot, 7.0, (r, g, b, 1.0))?;
                    let label = Rect::new(at.x + 2.0, at.y + 22.0, at.w - 4.0, 16.0);
                    c.text(p.name, label, font(11.0, on, Align::Center), if on { TEXT } else { DIM })?;
                }
                Command::Open(what) => {
                    let (icon, name) = what.look();
                    glyph(c, icon, Rect::new(at.x, at.y + 2.0, at.w, 22.0), 16.0, self.s.accent())?;
                    let label = Rect::new(at.x + 1.0, at.y + 23.0, at.w - 2.0, 16.0);
                    c.text(name, label, font(11.0, false, Align::Center), if over { TEXT } else { DIM })?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// What a click does, if anything.
    pub fn click(&self, x: f32, y: f32) -> Option<Command> {
        let l = &self.s.config.launcher;
        let card = shown(&l.cards, self.rows).find(|c| place(c, self.width).contains(x, y))?;
        let r = place(card, self.width);
        match card.kind {
            Widget::Music if self.s.status.song().is_some() => {
                Some(song_part(r, x, y).map_or(Command::Player, Command::Song))
            }
            Widget::Volume => {
                let (audio, v) = (self.s.status.audio.as_ref()?, self.s.status.volume?);
                let t = track(r);
                if speaker(r).contains(x, y) {
                    audio.set_muted(!v.muted);
                } else if x >= t.x - 6.0 && x <= t.x + t.w + 6.0 {
                    audio.set_level(((x - t.x - t.h / 2.0) / (t.w - t.h)).clamp(0.0, 1.0));
                }
                None
            }
            Widget::Folders | Widget::Tools | Widget::Themes => {
                buttons(self.s, card.kind, r).into_iter().find(|(_, at)| at.contains(x, y)).map(|b| b.0)
            }
            // What is missing is chosen there.
            k if k.is_weather() && l.place.is_none() => Some(Command::Config),
            Widget::Note if l.note.is_empty() => Some(Command::Config),
            Widget::Photo if l.photo.is_empty() => Some(Command::Config),
            Widget::Countdown if clock::days_until(&l.countdown_date).is_none() => Some(Command::Config),
            _ => None,
        }
    }
}

/// Places and tools that a card can open.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shortcut {
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Screenshot,
    Settings,
    Tasks,
    Calculator,
}

impl Shortcut {
    fn look(self) -> (char, &'static str) {
        match self {
            Self::Desktop => ('\u{E7F4}', tr("Escritorio", "Desktop")),
            Self::Downloads => ('\u{E896}', tr("Descargas", "Downloads")),
            Self::Documents => ('\u{E8A5}', tr("Documentos", "Documents")),
            Self::Pictures => ('\u{E8B9}', tr("Imágenes", "Pictures")),
            Self::Screenshot => ('\u{F406}', tr("Recortar", "Snip")),
            Self::Settings => ('\u{E713}', tr("Ajustes", "Settings")),
            Self::Tasks => ('\u{E9D9}', tr("Tareas", "Tasks")),
            Self::Calculator => ('\u{E8EF}', tr("Calcular", "Calculator")),
        }
    }

    pub fn target(self) -> &'static str {
        match self {
            Self::Desktop => "shell:Desktop",
            Self::Downloads => "shell:Downloads",
            Self::Documents => "shell:Personal",
            Self::Pictures => "shell:My Pictures",
            Self::Screenshot => "ms-screenclip:",
            Self::Settings => "ms-settings:",
            Self::Tasks => "taskmgr.exe",
            Self::Calculator => "calc.exe",
        }
    }
}

fn buttons(s: &Shared, kind: Widget, r: Rect) -> Vec<(Command, Rect)> {
    use Shortcut::*;
    let all: Vec<Command> = match kind {
        Widget::Folders => [Desktop, Downloads, Documents, Pictures].map(Command::Open).to_vec(),
        Widget::Tools => [Screenshot, Settings, Tasks, Calculator].map(Command::Open).to_vec(),
        _ => s.config.panel.themes.iter().filter_map(|n| presets::named(n)).map(Command::Theme).collect(),
    };
    // Fewer rather than squeezed.
    let n = all.len().min(((r.w - 12.0) / 62.0) as usize).max(1);
    let w = (r.w - 12.0) / n as f32;
    let top = r.y + (r.h - 45.0) / 2.0;
    all.into_iter().take(n).enumerate().map(|(i, b)| (b, Rect::new(r.x + 6.0 + i as f32 * w, top, w, 45.0))).collect()
}

fn font(size: f32, semibold: bool, align: Align) -> Font {
    Font { size, semibold, align }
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

fn percent(v: f32) -> String {
    format!("{}%", (v * 100.0).round() as u32)
}

fn uptime(minutes: u64) -> String {
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}

/// From bytes per second.
fn speed(bytes: f32) -> String {
    match bytes / 1024.0 {
        k if k < 1000.0 => format!("{k:.0} KB/s"),
        k => format!("{:.1} MB/s", k / 1024.0),
    }
}

fn speaker(r: Rect) -> Rect {
    Rect::new(r.x + 8.0, r.y + r.h / 2.0 - 17.0, 34.0, 34.0)
}

fn track(r: Rect) -> Rect {
    Rect::new(r.x + 48.0, r.y + r.h / 2.0 - 9.0, r.w - 48.0 - 54.0, 18.0)
}

fn song_spots(r: Rect) -> [(media::Command, f32, f32); 3] {
    let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0 + 37.0);
    [(media::Command::Previous, x - 42.0, y), (media::Command::Toggle, x, y), (media::Command::Next, x + 42.0, y)]
}

fn song_part(r: Rect, x: f32, y: f32) -> Option<media::Command> {
    let near = |(_, bx, by): &(media::Command, f32, f32)| (x - bx).abs() <= 19.0 && (y - by).abs() <= 19.0;
    song_spots(r).into_iter().find(near).map(|b| b.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_stay_inside() {
        let mut cards = Vec::new();
        assert_eq!(height(&cards, 99), 0.0);
        for k in Widget::ALL {
            board::add(&mut cards, k);
            let h = height(&cards, 99);
            for r in cards.iter().map(|c| place(c, 640.0)) {
                assert!(r.x >= EDGE && r.x + r.w <= 640.0 - EDGE + 0.1 && r.y + r.h <= h, "{k:?}");
            }
        }
        // On a small display the last rows are left out.
        assert!(height(&cards, 3) <= GAP + 3.0 * (ROW_H + GAP) && shown(&cards, 3).count() < cards.len());
        assert_eq!((rows_in(0.0), rows_in(GAP + 2.0 * (ROW_H + GAP))), (0, 2));
    }

    #[test]
    fn words() {
        assert_eq!((degrees(-0.3, false), degrees(20.0, true)), ("0°".into(), "68°".into()));
        assert_eq!([5, 65, 1500].map(uptime), ["5 min", "1 h 5 min", "1 d 1 h"]);
        assert_eq!([0.0, 51_200.0, 3.5 * 1048576.0].map(speed), ["0 KB/s", "50 KB/s", "3.5 MB/s"]);
    }
}
