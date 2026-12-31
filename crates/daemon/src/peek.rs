//! What shows up when the mouse rests on an app of the bar: its windows in
//! small, and the buttons of the music if it is playing.

use crate::{app::Shared, bar::song_button, status::glyph, win, win::tr};
use shell_ui::{place, push, shape::Shape, Align, Canvas, ContainerVisual, Font, Layer, Rect, Rgba, Scene};
use win_hooks::{
    apps,
    media::{self, Player},
    thumbs::{self, Thumb},
};
use windows::{
    core::{w, Result},
    Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::{
            DestroyWindow, KillTimer, SetTimer, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST,
        },
    },
};

pub const TIMER_OPEN: usize = 1;
pub const TIMER_CLOSE: usize = 2;
pub const TIMER_GONE: usize = 3;

/// Resting this long opens it, and leaving for this long closes it.
const OPEN_MS: u32 = 380;
const CLOSE_MS: u32 = 220;

const TILE_W: f32 = 212.0;
const PICTURE_H: f32 = 124.0;
const TITLE_H: f32 = 30.0;
const TILE_H: f32 = TITLE_H + PICTURE_H + 8.0;
const PAD: f32 = 8.0;
const SONG_H: f32 = 52.0;
const RADIUS: f32 = 16.0;
const TEXT: Rgba = (1.0, 1.0, 1.0, 0.93);
const DIM: Rgba = (1.0, 1.0, 1.0, 0.6);
const HOVER: Rgba = (1.0, 1.0, 1.0, 0.10);

/// An app of the bar under the mouse.
#[derive(Clone, PartialEq)]
pub struct Target {
    pub key: String,
    pub windows: Vec<HWND>,
    /// Centre of its button, in screen pixels.
    pub x: i32,
    pub bar: HWND,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Focus(HWND),
    Close(HWND),
    Song(media::Command),
}

struct Tile {
    window: HWND,
    title: String,
    /// Window of ours that holds the miniature, over the card.
    host: Option<HWND>,
    thumb: Option<Thumb>,
}

impl Drop for Tile {
    fn drop(&mut self) {
        self.thumb = None;
        if let Some(h) = self.host.take() {
            let _ = unsafe { DestroyWindow(h) };
        }
    }
}

pub struct Peek {
    pub hwnd: HWND,
    _scene: Scene,
    panel: ContainerVisual,
    background: ContainerVisual,
    shape: Option<Shape>,
    content: Option<Layer>,
    pub open: Option<Target>,
    waiting: Option<Target>,
    /// App that was clicked: not again until the mouse goes somewhere else.
    ignored: Option<String>,
    tiles: Vec<Tile>,
    song: Option<Player>,
    size: (f32, f32),
    at: (i32, i32),
    scale: f32,
    hover: Option<(f32, f32)>,
}

impl Peek {
    pub fn new(s: &Shared) -> Result<Self> {
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let hwnd = win::create(w!("Onyx preview"), ex, RECT { left: 0, top: 0, right: 1, bottom: 1 })?;
        let scene = s.gfx.scene(hwnd)?;
        let (panel, background) = (s.gfx.container()?, s.gfx.container()?);
        push(&scene.root, &panel)?;
        push(&panel, &background)?;
        panel.SetOpacity(0.0)?;
        Ok(Self {
            hwnd,
            _scene: scene,
            panel,
            background,
            shape: None,
            content: None,
            open: None,
            waiting: None,
            ignored: None,
            tiles: Vec::new(),
            song: None,
            size: (0.0, 0.0),
            at: (0, 0),
            scale: 1.0,
            hover: None,
        })
    }

    fn timer(&self, id: usize, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), id, ms, None) };
    }

    fn stop(&self, id: usize) {
        let _ = unsafe { KillTimer(Some(self.hwnd), id) };
    }

    /// The mouse is over an app of a bar, or over none. True if the caller has
    /// to open it now, because it is already open for another app.
    pub fn over(&mut self, target: Option<Target>) -> bool {
        let Some(t) = target else {
            self.ignored = None;
            self.leave();
            return false;
        };
        if self.ignored.as_ref().is_some_and(|k| *k == t.key) {
            return false;
        }
        self.ignored = None;
        if self.open.as_ref().is_some_and(|o| o.key == t.key && o.bar == t.bar) {
            self.stop(TIMER_CLOSE);
            self.stop(TIMER_OPEN);
            self.waiting = None;
            return false;
        }
        if self.waiting.as_ref().is_some_and(|w| w.key == t.key && w.bar == t.bar) {
            return false;
        }
        self.waiting = Some(t);
        if self.open.is_some() {
            self.stop(TIMER_CLOSE);
            return true;
        }
        self.timer(TIMER_OPEN, OPEN_MS);
        false
    }

    /// The mouse left the bar or the card.
    pub fn leave(&mut self) {
        self.waiting = None;
        self.stop(TIMER_OPEN);
        if self.open.is_some() {
            self.timer(TIMER_CLOSE, CLOSE_MS);
        }
    }

    /// Something was pressed on the bar.
    pub fn dismiss(&mut self, s: &Shared, key: Option<String>) -> Result<()> {
        self.ignored = key;
        self.waiting = None;
        self.stop(TIMER_OPEN);
        self.hide(s)
    }

    pub fn waiting(&mut self) -> Option<Target> {
        self.stop(TIMER_OPEN);
        self.waiting.take()
    }

    /// `top` is the top of the bar.
    pub fn show(&mut self, s: &Shared, t: Target, song: Option<Player>, top: i32, monitor: RECT, scale: f32) -> Result<()> {
        let windows: Vec<HWND> = t.windows.iter().copied().filter(|h| apps::exists(*h)).collect();
        if windows.is_empty() && song.is_none() {
            return self.hide(s);
        }
        let fresh = self.open.is_none();
        self.tiles.clear();
        (self.scale, self.song, self.hover) = (scale, song, None);
        let k = scale;
        let room = ((monitor.right - monitor.left) as f32 / k - PAD * 4.0) / TILE_W;
        self.tiles.extend(windows.into_iter().take((room as usize).clamp(1, 6)).map(|window| Tile {
            window,
            title: apps::title(window),
            host: None,
            thumb: None,
        }));

        let columns = self.tiles.len().max(1) as f32;
        let tall = if self.tiles.is_empty() { 0.0 } else { TILE_H };
        let song_h = if self.song.is_some() { SONG_H } else { 0.0 };
        self.size = (columns * TILE_W + PAD * 2.0, tall + song_h + PAD * 2.0);
        let (w, h) = ((self.size.0 * k) as i32, (self.size.1 * k) as i32);
        let gap = (10.0 * k) as i32;
        let left = (t.x - w / 2).clamp(monitor.left + gap, (monitor.right - w - gap).max(monitor.left + gap));
        let y = top - gap - h;
        self.at = (left, y);
        self.open = Some(t);
        win::set_rect(self.hwnd, RECT { left, top: y, right: left + w, bottom: y + h });

        let theme = &s.config.theme;
        let tint = (0.0, 0.0, 0.0, if theme.glass { theme.tint.max(0.5) } else { 1.0 });
        let (w, h) = (w as f32, h as f32);
        let shape = s.gfx.shape(w, h, tint, theme.glass, (1.0, 1.0, 1.0, 0.14), 1.0)?;
        self.panel.Children()?.RemoveAll()?;
        self.background.Children()?.RemoveAll()?;
        push(&self.panel, &self.background)?;
        push(&self.background, &shape.visual)?;
        s.gfx.morph(&shape, Rect::new(0.0, 0.0, w, h), RADIUS * k, false)?;
        self.shape = Some(shape);
        let layer = s.gfx.layer(self.size.0, self.size.1, k)?;
        push(&self.panel, &layer.visual)?;
        self.content = Some(layer);
        self.paint(s)?;

        self.stop(TIMER_GONE);
        win::show(self.hwnd, true);
        win::set_topmost(self.hwnd, true);
        if fresh {
            place(&self.panel, 0.0, 10.0 * k)?;
            s.gfx.spring_offset(&self.panel, 0.0, 0.0)?;
        }
        s.gfx.fade(&self.panel, 1.0, 80)?;
        self.fill();
        Ok(())
    }

    /// Puts each miniature in its place, over the card.
    fn fill(&mut self) {
        let (k, at) = (self.scale, self.at);
        for i in 0..self.tiles.len() {
            let r = picture(i);
            let tile = &mut self.tiles[i];
            let px = RECT {
                left: at.0 + (r.x * k) as i32,
                top: at.1 + (r.y * k) as i32,
                right: at.0 + ((r.x + r.w) * k) as i32,
                bottom: at.1 + ((r.y + r.h) * k) as i32,
            };
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
            let Ok(host) = win::create(w!("Onyx miniature"), ex, px) else { continue };
            tile.host = Some(host);
            win::let_through(host);
            let Some(thumb) = Thumb::new(host, tile.window) else { continue };
            let Some((w, h)) = thumb.size() else { continue };
            // Whole, in the middle, and never bigger than it is.
            let (fw, fh) = ((px.right - px.left) as f32, (px.bottom - px.top) as f32);
            let fit = (fw / w).min(fh / h).min(1.0);
            let (w, h) = ((w * fit) as i32, (h * fit) as i32);
            let inside = RECT {
                left: px.left + (px.right - px.left - w) / 2,
                top: px.top + (px.bottom - px.top - h) / 2,
                right: px.left + (px.right - px.left - w) / 2 + w,
                bottom: px.top + (px.bottom - px.top - h) / 2 + h,
            };
            win::set_rect(host, inside);
            thumbs::round_corners(host);
            thumb.show(RECT { left: 0, top: 0, right: w, bottom: h });
            win::show(host, true);
            win::set_topmost(host, true);
            tile.thumb = Some(thumb);
        }
    }

    pub fn hide(&mut self, s: &Shared) -> Result<()> {
        self.stop(TIMER_CLOSE);
        if self.open.take().is_some() {
            self.tiles.clear();
            s.gfx.fade(&self.panel, 0.0, 80)?;
            self.timer(TIMER_GONE, s.gfx.after(100));
        }
        Ok(())
    }

    /// The song changed while it was open.
    pub fn set_song(&mut self, s: &Shared, song: Option<Player>) -> Result<()> {
        // Appearing or going away would change the size under the mouse.
        if self.song.is_some() && song.is_some() && self.song != song {
            self.song = song;
            return self.paint(s);
        }
        Ok(())
    }

    fn song_row(&self) -> Rect {
        Rect::new(PAD, self.size.1 - PAD - SONG_H, self.size.0 - PAD * 2.0, SONG_H)
    }

    pub fn paint(&self, s: &Shared) -> Result<()> {
        match &self.content {
            Some(layer) if self.open.is_some() => s.gfx.draw(layer, |c| self.draw(s, c)),
            _ => Ok(()),
        }
    }

    fn draw(&self, s: &Shared, c: &Canvas) -> Result<()> {
        let icon = self.open.as_ref().and_then(|t| s.icons.get(&t.key)).and_then(|i| i.as_ref());
        let over = |r: Rect| self.hover.is_some_and(|(x, y)| r.contains(x, y));
        for (i, tile) in self.tiles.iter().enumerate() {
            let r = tile_rect(i);
            let hovered = over(r);
            if hovered {
                c.fill(r, 11.0, HOVER)?;
            }
            if let Some(bmp) = icon {
                c.image(bmp, Rect::new(r.x + 8.0, r.y + 7.0, 16.0, 16.0));
            }
            let name = Rect::new(r.x + 31.0, r.y, r.w - 62.0, TITLE_H);
            c.text(&tile.title, name, Font { size: 12.0, semibold: false, align: Align::Left }, TEXT)?;
            if hovered {
                let x = close(i);
                if over(x) {
                    c.fill(x, 7.0, (0.9, 0.28, 0.3, 1.0))?;
                }
                glyph(c, '\u{E711}', x, 9.0, if over(x) { (0.99, 0.99, 0.99, 1.0) } else { TEXT })?;
            }
            // Behind the miniature, or instead of it if there is none.
            let p = picture(i);
            c.fill(p, 7.0, (1.0, 1.0, 1.0, 0.05))?;
            if tile.thumb.is_none() {
                if let Some(bmp) = icon {
                    c.image(bmp, Rect::new(p.x + p.w / 2.0 - 22.0, p.y + p.h / 2.0 - 22.0, 44.0, 44.0));
                }
            }
        }
        if let Some(song) = &self.song {
            let r = self.song_row();
            let title = if song.title.is_empty() { tr("Sonando", "Playing") } else { &song.title };
            let w = r.w - 134.0;
            let top = if song.artist.is_empty() { 16.0 } else { 7.0 };
            c.text(title, Rect::new(r.x + 8.0, r.y + top, w, 19.0), Font { size: 12.5, semibold: true, align: Align::Left }, TEXT)?;
            let artist = Rect::new(r.x + 8.0, r.y + 26.0, w, 17.0);
            c.text(&song.artist, artist, Font { size: 11.5, semibold: false, align: Align::Left }, DIM)?;
            for (b, x, y) in spots(r) {
                let ink = if b == media::Command::Toggle { (0.99, 0.99, 0.99, 1.0) } else { TEXT };
                let hovered = self.hover.is_some_and(|(hx, hy)| song_at(r, hx, hy) == Some(b));
                song_button(c, b, (x, y), 1.0, song.playing, s.accent(), ink, hovered)?;
            }
        }
        Ok(())
    }

    pub fn mouse(&mut self, s: &Shared, at: Option<(i32, i32)>) -> Result<()> {
        self.hover = at.map(|(x, y)| (x as f32 / self.scale, y as f32 / self.scale));
        match at {
            Some(_) => self.stop(TIMER_CLOSE),
            None => self.leave(),
        }
        self.paint(s)
    }

    pub fn click(&self, x: i32, y: i32) -> Option<Hit> {
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        if self.song.is_some() && self.song_row().contains(x, y) {
            return song_at(self.song_row(), x, y).map(Hit::Song);
        }
        let i = (0..self.tiles.len()).find(|i| tile_rect(*i).contains(x, y))?;
        let window = self.tiles[i].window;
        Some(if close(i).contains(x, y) { Hit::Close(window) } else { Hit::Focus(window) })
    }

    /// Program whose song it shows.
    pub fn player(&self) -> Option<&str> {
        self.song.as_ref().map(|p| p.app.as_str())
    }

    /// For tests: draws it as if it were open, without any window.
    #[cfg(test)]
    pub fn picture(&mut self, s: &Shared, c: &Canvas, key: &str, titles: &[&str], song: Option<Player>) -> Result<()> {
        self.open = Some(Target { key: key.into(), windows: Vec::new(), x: 0, bar: HWND::default() });
        self.tiles.clear();
        for t in titles {
            self.tiles.push(Tile { window: HWND::default(), title: t.to_string(), host: None, thumb: None });
        }
        self.song = song;
        self.size = (titles.len().max(1) as f32 * TILE_W + PAD * 2.0, TILE_H + SONG_H + PAD * 2.0);
        self.hover = Some((40.0, 60.0));
        let r = Rect::new(0.0, 0.0, self.size.0, self.size.1);
        c.fill(r, RADIUS, (0.0, 0.0, 0.0, 0.6))?;
        c.stroke(r, RADIUS, (1.0, 1.0, 1.0, 0.14))?;
        self.draw(s, c)
    }
}

fn tile_rect(i: usize) -> Rect {
    Rect::new(PAD + i as f32 * TILE_W, PAD, TILE_W, TILE_H)
}

fn picture(i: usize) -> Rect {
    let r = tile_rect(i);
    Rect::new(r.x + 8.0, r.y + TITLE_H, r.w - 16.0, PICTURE_H)
}

fn close(i: usize) -> Rect {
    let r = tile_rect(i);
    Rect::new(r.x + r.w - 28.0, r.y + 4.0, 22.0, 22.0)
}

fn spots(r: Rect) -> [(media::Command, f32, f32); 3] {
    let (x, y) = (r.x + r.w, r.y + r.h / 2.0);
    [(media::Command::Previous, x - 98.0, y), (media::Command::Toggle, x - 60.0, y), (media::Command::Next, x - 22.0, y)]
}

fn song_at(r: Rect, x: f32, y: f32) -> Option<media::Command> {
    let near = |(_, bx, by): &(media::Command, f32, f32)| (x - bx).abs() <= 18.0 && (y - by).abs() <= 18.0;
    spots(r).into_iter().find(near).map(|b| b.0)
}
