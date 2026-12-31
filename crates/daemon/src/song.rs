//! Big card for the song on the bar: its picture, how far it is, the buttons,
//! the volume of that program, and a way to open it.

use super::*;
use std::time::Duration;
use win_hooks::media;

pub const HEIGHT: f32 = 512.0;
const EDGE: f32 = 14.0;
const PICTURE: Rect = Rect::new(EDGE, EDGE, WIDTH - EDGE * 2.0, WIDTH - EDGE * 2.0);
const TOP: f32 = PICTURE.y + PICTURE.h;
const LINE: Rect = Rect::new(EDGE + 4.0, TOP + 60.0, WIDTH - EDGE * 2.0 - 8.0, 4.0);
const BUTTONS_Y: f32 = TOP + 108.0;
const SPEAKER: Rect = Rect::new(EDGE, TOP + 140.0, 34.0, 34.0);
const TRACK: Rect = Rect::new(EDGE + 42.0, TOP + 147.0, 176.0, 20.0);
const OPEN: Rect = Rect::new(EDGE, HEIGHT - 32.0 - EDGE + 4.0, WIDTH - EDGE * 2.0, 32.0);
const LIGHT: Rgba = (0.99, 0.99, 0.99, 1.0);

fn spots() -> [(media::Command, f32); 3] {
    let x = WIDTH / 2.0;
    [(media::Command::Previous, x - 58.0), (media::Command::Toggle, x), (media::Command::Next, x + 58.0)]
}

fn button_at(x: f32, y: f32) -> Option<media::Command> {
    let near = |b: &(media::Command, f32)| (x - b.1).abs() <= 24.0 && (y - BUTTONS_Y).abs() <= 24.0;
    spots().into_iter().find(near).map(|b| b.0)
}

fn time(d: Duration) -> String {
    let s = d.as_secs();
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// The program that is playing, among the ones with sound.
fn sound_of(app: &str, all: Vec<AppVolume>) -> Option<AppVolume> {
    // "Spotify.exe", or "SpotifyAB.SpotifyMusic_zpd…!Spotify" from the Store.
    let wanted = app.rsplit('!').next().unwrap_or(app).to_lowercase();
    let wanted = wanted.trim_end_matches(".exe");
    let name = |v: &AppVolume| v.exe.rsplit('\\').next().unwrap_or_default().to_lowercase();
    all.into_iter().find(|v| !wanted.is_empty() && name(v).trim_end_matches(".exe") == wanted)
}

impl Flyout {
    /// Reads the volume of the player again, unless it is being moved.
    pub fn read_sound(&mut self, s: &Shared) {
        if self.grab.is_none() {
            let (song, audio) = (s.status.song(), s.status.audio.as_ref());
            self.sound = song.zip(audio).and_then(|(song, a)| sound_of(&song.app, a.apps()));
        }
    }

    /// Of the player, or of everything if Windows does not tell them apart.
    fn song_volume(&self, s: &Shared) -> (f32, bool) {
        let whole = s.status.volume.unwrap_or_default();
        self.sound.as_ref().map_or((whole.level, whole.muted), |v| (v.level, v.muted))
    }

    pub(super) fn paint_song(&self, s: &Shared, c: &Canvas) -> Result<()> {
        let Some(song) = s.status.song() else {
            let r = Rect::new(0.0, 0.0, WIDTH, HEIGHT);
            return c.text(tr("No suena nada", "Nothing is playing"), r, font(14.0, Align::Center), DIM);
        };
        match &s.cover {
            Some(bmp) => c.picture(bmp, PICTURE, 12.0, 1.0)?,
            None => {
                c.fill(PICTURE, 12.0, HOVER)?;
                glyph(c, '\u{E8D6}', PICTURE, 64.0, DIM)?;
            }
        }
        let row = |y: f32, h: f32| Rect::new(EDGE + 2.0, TOP + y, WIDTH - EDGE * 2.0 - 4.0, h);
        let big = Font { size: 17.0, semibold: true, align: Align::Center };
        let title = if song.artist.is_empty() { 20.0 } else { 10.0 };
        c.text(&song.title, row(title, 24.0), big, TEXT)?;
        c.text(&song.artist, row(33.0, 20.0), font(13.0, Align::Center), DIM)?;

        c.fill(LINE, 2.0, (1.0, 1.0, 1.0, 0.16))?;
        if let Some((at, left)) = song.progress() {
            c.fill(Rect::new(LINE.x, LINE.y, (LINE.w * at).max(4.0), LINE.h), 2.0, s.accent())?;
            let times = Rect::new(LINE.x, LINE.y + 6.0, LINE.w, 16.0);
            c.text(&time(song.length.saturating_sub(left)), times, font(11.0, Align::Left), DIM)?;
            c.text(&time(song.length), times, font(11.0, Align::Right), DIM)?;
        }
        let over = self.hover.and_then(|(x, y)| button_at(x, y));
        for (b, x) in spots() {
            let ink = if b == media::Command::Toggle { LIGHT } else { TEXT };
            song_button(c, b, (x, BUTTONS_Y), 1.45, song.playing, s.accent(), ink, over == Some(b))?;
        }

        let (level, muted) = self.song_volume(s);
        if self.hovered(SPEAKER) {
            c.fill(SPEAKER, 10.0, HOVER)?;
        }
        glyph(c, volume_glyph(Some(Volume { level, muted })), SPEAKER, 18.0, TEXT)?;
        let filled = TRACK.h + (TRACK.w - TRACK.h) * level.clamp(0.0, 1.0);
        c.fill(TRACK, TRACK.h / 2.0, (1.0, 1.0, 1.0, 0.13))?;
        let color = if muted { (1.0, 1.0, 1.0, 0.3) } else { s.accent() };
        c.fill(Rect::new(TRACK.x, TRACK.y, filled, TRACK.h), TRACK.h / 2.0, color)?;
        c.fill(Rect::new(TRACK.x + filled - TRACK.h, TRACK.y, TRACK.h, TRACK.h), TRACK.h / 2.0, LIGHT)?;
        let number = format!("{}%", (level * 100.0).round() as u32);
        let at = Rect::new(TRACK.x + TRACK.w, SPEAKER.y, WIDTH - EDGE - 2.0 - TRACK.x - TRACK.w, SPEAKER.h);
        c.text(&number, at, font(12.5, Align::Right), TEXT)?;

        c.fill(OPEN, 10.0, (1.0, 1.0, 1.0, if self.hovered(OPEN) { 0.16 } else { 0.08 }))?;
        let text = if song.is_spotify() { tr("Abrir Spotify", "Open Spotify") } else { tr("Abrir el reproductor", "Open the player") };
        c.text(text, OPEN, Font { size: 13.0, semibold: true, align: Align::Center }, TEXT)
    }

    pub(super) fn song_grab(x: f32, y: f32) -> Option<Grab> {
        let near = Rect::new(TRACK.x - 6.0, TRACK.y - 6.0, TRACK.w + 12.0, TRACK.h + 12.0);
        near.contains(x, y).then_some(Grab::Song)
    }

    pub(super) fn song_level(x: f32) -> f32 {
        ((x - TRACK.x - TRACK.h / 2.0) / (TRACK.w - TRACK.h)).clamp(0.0, 1.0)
    }

    pub(super) fn set_song(&mut self, s: &Shared, level: f32, muted: bool) {
        let Some(audio) = &s.status.audio else { return };
        match &mut self.sound {
            Some(v) => {
                (v.level, v.muted) = (level, muted);
                audio.set_app(v);
            }
            None => {
                audio.set_level(level);
                audio.set_muted(muted);
            }
        }
    }

    pub(super) fn song_click(&mut self, s: &Shared, x: f32, y: f32) -> Option<Hit> {
        if OPEN.contains(x, y) || PICTURE.contains(x, y) {
            return Some(Hit::Player);
        }
        if SPEAKER.contains(x, y) {
            let (level, muted) = self.song_volume(s);
            self.set_song(s, level, !muted);
            let _ = self.paint(s);
            return None;
        }
        button_at(x, y).map(Hit::Song)
    }

    /// Anywhere on the card, the wheel changes that volume.
    pub(super) fn song_wheel(&mut self, s: &Shared, down: bool) {
        let level = self.song_volume(s).0 + if down { -0.04 } else { 0.04 };
        self.set_song(s, level.clamp(0.0, 1.0), false);
        let _ = self.paint(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_sound_of_the_player() {
        let v = |exe: &str| AppVolume { exe: exe.into(), level: 0.5, muted: false };
        let all = || vec![v(""), v(r"C:\b\Brave.exe"), v(r"C:\a\Spotify.exe")];
        for app in ["Spotify.exe", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"] {
            assert_eq!(sound_of(app, all()).unwrap().exe, r"C:\a\Spotify.exe");
        }
        assert_eq!(sound_of("Other", all()), None);
        assert_eq!(sound_of("", all()), None);
    }

    #[test]
    fn times() {
        assert_eq!([5, 65, 3725].map(|s| time(Duration::from_secs(s))), ["0:05", "1:05", "1:02:05"]);
    }
}
