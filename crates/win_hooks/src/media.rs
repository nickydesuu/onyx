//! The song that is playing. Programs such as Spotify tell Windows about it for
//! the lock screen and the media keys, so no account or password is needed.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        mpsc::{channel, Sender},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    core::Result,
    Foundation::TypedEventHandler,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback,
    },
    Storage::Streams::DataReader,
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
        UI::WindowsAndMessaging::PostMessageW,
    },
};

#[derive(Clone, PartialEq, Debug, Default)]
pub struct State {
    /// Application id or program of the player.
    pub app: String,
    /// Empty if nothing is open.
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub length: Duration,
    /// Changes with the picture; 0 if there is none.
    pub cover: u64,
    position: Duration,
    read_at: Option<Instant>,
}

impl State {
    /// How far the song is now, 0 to 1, and what is left. `None` if the player
    /// does not say.
    pub fn progress(&self) -> Option<(f32, Duration)> {
        if self.length.is_zero() {
            return None;
        }
        let since = self.read_at.filter(|_| self.playing).map_or(Duration::ZERO, |t| t.elapsed());
        let now = (self.position + since).min(self.length);
        Some((now.as_secs_f32() / self.length.as_secs_f32(), self.length - now))
    }

    pub fn is_spotify(&self) -> bool {
        is_spotify(&self.app)
    }
}

fn is_spotify(app: &str) -> bool {
    app.to_lowercase().contains("spotify")
}

/// Any program with something to play, whatever the bar shows.
#[derive(Clone, PartialEq, Debug)]
pub struct Player {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

impl Player {
    /// Whether it is that program. Each one names itself in its own way.
    pub fn is_from(&self, app_id: Option<&str>, exe: &str) -> bool {
        let same = |a: &str| !a.is_empty() && a.eq_ignore_ascii_case(&self.app);
        let file = exe.rsplit('\\').next().unwrap_or_default();
        let stem = file.rsplit_once('.').map_or(file, |f| f.0);
        let id = app_id.unwrap_or_default();
        same(id) || same(file) || same(stem) || same(id.split('.').next().unwrap_or_default())
    }
}

static PLAYERS: Mutex<Vec<Player>> = Mutex::new(Vec::new());

/// As of the last `Monitor::look`.
pub fn players() -> Vec<Player> {
    PLAYERS.lock().map(|p| p.clone()).unwrap_or_default()
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static COVER: Mutex<Option<Arc<Vec<u8>>>> = Mutex::new(None);

pub fn state() -> State {
    STATE.lock().ok().and_then(|s| s.clone()).unwrap_or_default()
}

/// The picture of the song as a PNG or JPG file.
pub fn cover() -> Option<Arc<Vec<u8>>> {
    COVER.lock().ok()?.clone()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Previous,
    Toggle,
    Next,
}

enum Ask {
    /// Another player, or another song.
    Song,
    /// Paused, moved forward…
    Time,
    Do(Command),
    /// Every program, not only the one on the bar.
    Look,
    To(String, Command),
    Stop,
}

pub struct Monitor {
    tx: Sender<Ask>,
    pub only_spotify: bool,
}

impl Monitor {
    /// Posts `message` to `target` when `state` changes.
    pub fn new(target: HWND, message: u32, only_spotify: bool) -> Self {
        let (tx, rx) = channel();
        let _ = tx.send(Ask::Song);
        let notify = tx.clone();
        let target = target.0 as isize;
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let Ok(manager) = Manager::RequestAsync().and_then(|r| r.join()) else { return };
            let tell = notify.clone();
            let _ = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
                let _ = tell.send(Ask::Song);
                Ok(())
            }));
            let tell = notify.clone();
            let _ = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                let _ = tell.send(Ask::Song);
                Ok(())
            }));
            // Kept, since its events stop when it goes away.
            let mut watched: Option<(String, Session)> = None;
            let mut last = State::default();
            publish(&last);
            while let Ok(ask) = rx.recv() {
                match ask {
                    Ask::Stop => break,
                    Ask::Do(c) => {
                        if let Some((_, s)) = &watched {
                            let _ = order(s, c);
                        }
                        continue;
                    }
                    Ask::To(app, c) => {
                        if let Some((_, s)) = sessions(&manager).into_iter().find(|s| s.0 == app) {
                            let _ = order(&s, c);
                        }
                        // It takes a moment to say that it changed.
                        std::thread::sleep(Duration::from_millis(250));
                        look(&manager, target, message);
                        continue;
                    }
                    Ask::Look => {
                        look(&manager, target, message);
                        continue;
                    }
                    Ask::Song | Ask::Time => {}
                }
                let found = choose(&manager, only_spotify);
                let same = found.as_ref().map(|f| &f.0) == watched.as_ref().map(|w| &w.0);
                if !same {
                    if let Some((_, s)) = &found {
                        let _ = watch(s, &notify);
                    }
                    watched = found;
                }
                let whole = !same || matches!(ask, Ask::Song);
                let next = watched.as_ref().and_then(|(app, s)| read(app, s, whole, &last).ok()).unwrap_or_default();
                if next != last {
                    publish(&next);
                    last = next;
                    let _ = unsafe { PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(0), LPARAM(0)) };
                }
            }
        });
        Self { tx, only_spotify }
    }

    /// Reads `players` again.
    pub fn look(&self) {
        let _ = self.tx.send(Ask::Look);
    }

    pub fn order_to(&self, app: &str, c: Command) {
        let _ = self.tx.send(Ask::To(app.into(), c));
    }

    pub fn order(&self, c: Command) {
        let _ = self.tx.send(Ask::Do(c));
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.tx.send(Ask::Stop);
    }
}

fn publish(s: &State) {
    if let Ok(mut now) = STATE.lock() {
        *now = Some(s.clone());
    }
}

fn look(manager: &Manager, target: isize, message: u32) {
    let read = |(app, s): (String, Session)| {
        let p = s.TryGetMediaPropertiesAsync()?.join()?;
        let (title, artist) = (p.Title()?.to_string(), p.Artist()?.to_string());
        Result::Ok(Player { app, title, artist, playing: is_playing(&s) })
    };
    let mut next: Vec<Player> = Vec::new();
    for p in sessions(manager).into_iter().filter_map(|s| read(s).ok()) {
        if !next.iter().any(|n| n.app == p.app) {
            next.push(p);
        }
    }
    let changed = PLAYERS.lock().is_ok_and(|mut p| std::mem::replace(&mut *p, next.clone()) != next);
    if changed {
        let _ = unsafe { PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(0), LPARAM(0)) };
    }
}

/// The one in use first; it appears twice.
fn sessions(manager: &Manager) -> Vec<(String, Session)> {
    let id = |s: &Session| s.SourceAppUserModelId().map(|i| i.to_string()).unwrap_or_default();
    let mut all: Vec<(String, Session)> = Vec::new();
    all.extend(manager.GetCurrentSession().ok().map(|s| (id(&s), s)));
    if let Ok(list) = manager.GetSessions() {
        all.extend(list.into_iter().map(|s| (id(&s), s)));
    }
    all
}

/// The one that is playing, or else the last one used.
fn choose(manager: &Manager, only_spotify: bool) -> Option<(String, Session)> {
    let mut all = sessions(manager);
    all.retain(|(id, _)| !only_spotify || is_spotify(id));
    let at = all.iter().position(|(_, s)| is_playing(s)).unwrap_or(0);
    (at < all.len()).then(|| all.swap_remove(at))
}

fn is_playing(s: &Session) -> bool {
    s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|p| p == Playback::Playing)
}

fn watch(s: &Session, tx: &Sender<Ask>) -> Result<()> {
    let tell = tx.clone();
    s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
        let _ = tell.send(Ask::Song);
        Ok(())
    }))?;
    let tell = tx.clone();
    s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
        let _ = tell.send(Ask::Time);
        Ok(())
    }))?;
    let tell = tx.clone();
    s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
        let _ = tell.send(Ask::Time);
        Ok(())
    }))?;
    Ok(())
}

/// Without `song`, the title and the picture are the ones already known.
fn read(app: &str, s: &Session, song: bool, last: &State) -> Result<State> {
    let mut next = State { app: app.into(), playing: is_playing(s), ..last.clone() };
    if song {
        let p = s.TryGetMediaPropertiesAsync()?.join()?;
        next.title = p.Title()?.to_string();
        next.artist = p.Artist()?.to_string();
        let picture = p.Thumbnail().and_then(|t| {
            let stream = t.OpenReadAsync()?.join()?;
            let size = stream.Size()?.min(8 << 20) as u32;
            let reader = DataReader::CreateDataReader(&stream)?;
            let got = reader.LoadAsync(size)?.join()?;
            let mut bytes = vec![0; got as usize];
            reader.ReadBytes(&mut bytes)?;
            Ok(bytes)
        });
        let picture = picture.ok().filter(|b| !b.is_empty());
        next.cover = picture.as_ref().map_or(0, |b| {
            let mut h = DefaultHasher::new();
            b.hash(&mut h);
            h.finish().max(1)
        });
        if next.cover != last.cover {
            if let Ok(mut c) = COVER.lock() {
                *c = picture.map(Arc::new);
            }
        }
    }
    let ticks = |t: i64| Duration::from_nanos(t.max(0) as u64 * 100);
    if let Ok(t) = s.GetTimelineProperties() {
        let start = t.StartTime()?.Duration;
        next.length = ticks(t.EndTime()?.Duration - start);
        next.position = ticks(t.Position()?.Duration - start);
        // It is as old as the last time the player said so.
        let since_1601 = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default() + Duration::from_secs(11_644_473_600);
        let age = since_1601.saturating_sub(ticks(t.LastUpdatedTime()?.UniversalTime));
        // Some players leave it at zero.
        let age = if age < Duration::from_secs(24 * 3600) { age } else { Duration::ZERO };
        next.read_at = Instant::now().checked_sub(age);
        // The same reading, so nothing changed.
        let close = |a: Instant, b: Instant| a.max(b) - a.min(b) < Duration::from_millis(300);
        if next.position == last.position && next.read_at.zip(last.read_at).is_some_and(|(a, b)| close(a, b)) {
            next.read_at = last.read_at;
        }
    }
    Ok(next)
}

fn order(s: &Session, c: Command) -> Result<bool> {
    match c {
        Command::Previous => s.TrySkipPreviousAsync()?.join(),
        Command::Toggle => s.TryTogglePlayPauseAsync()?.join(),
        Command::Next => s.TrySkipNextAsync()?.join(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_moves_only_while_playing() {
        let mut s = State { length: Duration::from_secs(200), position: Duration::from_secs(50), ..Default::default() };
        s.read_at = Instant::now().checked_sub(Duration::from_secs(50));
        assert_eq!(s.progress(), Some((0.25, Duration::from_secs(150))));
        s.playing = true;
        assert!((s.progress().unwrap().0 - 0.5).abs() < 0.01);
        s.position = Duration::from_secs(190);
        assert_eq!(s.progress().unwrap(), (1.0, Duration::ZERO));
        assert_eq!(State::default().progress(), None);
    }

    #[test]
    fn players_belong_to_their_program() {
        let p = |app: &str| Player { app: app.into(), title: String::new(), artist: String::new(), playing: true };
        assert!(p("Spotify.exe").is_from(None, r"C:\a\Spotify.exe"));
        assert!(p("Brave").is_from(Some("Brave.VZYH4V"), r"C:\b\brave.exe"));
        assert!(p("Claude_abc!Claude").is_from(Some("Claude_abc!Claude"), "x"));
        assert!(!p("Spotify.exe").is_from(Some("Brave.VZYH4V"), r"C:\b\brave.exe"));
        assert!(!p("").is_from(None, ""));
    }

    #[test]
    fn tells_spotify_apart() {
        assert!(is_spotify("Spotify.exe") && is_spotify("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        assert!(!is_spotify("Brave"));
    }

    /// Only reads, and does not print the song: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn reads_this_pc() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let manager = Manager::RequestAsync().unwrap().join().unwrap();
        for only_spotify in [true, false] {
            let Some((app, s)) = choose(&manager, only_spotify) else {
                println!("nothing open");
                continue;
            };
            let r = read(&app, &s, true, &State::default()).unwrap();
            println!(
                "{app}: title={} artist={} playing={} length={:?} progress={:?} cover={:?}",
                !r.title.is_empty(), !r.artist.is_empty(), r.playing, r.length, r.progress().map(|p| p.0), cover().map(|c| c.len()),
            );
        }
    }
}
