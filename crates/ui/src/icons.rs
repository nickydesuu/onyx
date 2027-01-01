//! Reads installed apps and their icons on a background thread, because the
//! shell can take tens of milliseconds per icon.

use std::sync::{
    mpsc::{channel, Receiver, Sender},
    Arc,
};
use windows::{
    core::{Interface, Result, HSTRING, PWSTR},
    Win32::{
        Foundation::{GENERIC_READ, HWND, LPARAM, SIZE, WPARAM},
        Graphics::{Gdi::*, Imaging::*},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        },
        UI::{Shell::*, WindowsAndMessaging::PostMessageW},
    },
};

const COVER_PX: u32 = 320;
const PHOTO_PX: u32 = 900;
const LOGO: &[u8] = include_bytes!("mark.png");
/// Icon of our own programs. Windows can take a while to notice a new one.
const TILE: &[u8] = include_bytes!("tile.png");
const OURS: &str = "\\onyx-studio.exe";

pub const APPS_FOLDER: &str = "shell:AppsFolder\\";

#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub name: String,
    /// Identifier inside `shell:AppsFolder`.
    pub id: String,
}

pub enum Request {
    /// Tries each shell path in order; answers under `key`.
    Icon { key: String, sources: Vec<String> },
    /// A picture file, for a place of size pixels; also answers with an icon.
    Picture { key: String, path: String, size: u32 },
    /// The middle of a picture file, as a square without gaps.
    Photo { key: String, path: String },
    /// The logo in one color, for a place of `size` pixels.
    Logo { key: String, ink: (f32, f32, f32), size: u32 },
    /// The picture of a song, as the file itself. Spotify adds a frame with its
    /// name around it, which is cut off.
    Cover { key: String, file: Arc<Vec<u8>>, spotify: bool },
    Apps,
}

pub enum Reply {
    /// Premultiplied BGRA square of `size` pixels; empty if nothing was found.
    Icon { key: String, size: u32, pixels: Vec<u8> },
    Apps(Vec<App>),
}

pub struct Loader {
    tx: Sender<Request>,
    pub rx: Receiver<Reply>,
}

impl Loader {
    /// Posts `message` to `notify` whenever a reply is waiting in `rx`.
    pub fn new(notify: HWND, message: u32, size: u32) -> Self {
        let (tx, requests) = channel::<Request>();
        let (replies, rx) = channel();
        let target = notify.0 as isize;
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            for r in requests {
                let reply = match r {
                    Request::Icon { key, sources } => Reply::Icon {
                        key,
                        size,
                        pixels: sources.iter().find_map(|s| icon(s, size).ok()).unwrap_or_default(),
                    },
                    Request::Picture { key, path, size } => {
                        Reply::Icon { key, size, pixels: picture(&path, size).unwrap_or_default() }
                    }
                    Request::Photo { key, path } => {
                        Reply::Icon { key, size: PHOTO_PX, pixels: photo(&path, PHOTO_PX).unwrap_or_default() }
                    }
                    Request::Logo { key, ink, size } => {
                        Reply::Icon { key, size, pixels: logo(ink, size).unwrap_or_default() }
                    }
                    Request::Cover { key, file, spotify } => {
                        let pixels = from_memory(&file, COVER_PX, spotify).unwrap_or_default();
                        Reply::Icon { key, size: COVER_PX, pixels }
                    }
                    Request::Apps => Reply::Apps(apps().unwrap_or_default()),
                };
                if replies.send(reply).is_err() {
                    break;
                }
                let _ = unsafe { PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(0), LPARAM(0)) };
            }
        });
        Self { tx, rx }
    }

    pub fn request(&self, r: Request) {
        let _ = self.tx.send(r);
    }
}

fn icon(source: &str, size: u32) -> Result<Vec<u8>> {
    if source.to_lowercase().ends_with(OURS) {
        return from_memory(TILE, size, false);
    }
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(source), None)?;
        let side = size as i32;
        let bmp = factory.GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK | SIIGBF_RESIZETOFIT)?;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side,
                biHeight: -side,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (size * size * 4) as usize];
        let dc = GetDC(None);
        let rows = GetDIBits(dc, bmp, 0, size, Some(pixels.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(bmp.into());
        if rows == 0 {
            return Err(windows::core::Error::from_thread());
        }
        if pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            // Very old icons carry no alpha channel.
            pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
        }
        blend_edges(&mut pixels);
        Ok(pixels)
    }
}

/// Most icons of Windows come with their color apart from their alpha, which
/// would leave the edges jagged. A color above its alpha gives them away.
fn blend_edges(pixels: &mut [u8]) {
    let pixels = pixels.as_chunks_mut::<4>().0;
    if pixels.iter().any(|p| p[0].max(p[1]).max(p[2]) > p[3]) {
        for p in pixels {
            let a = p[3] as u32;
            p[..3].iter_mut().for_each(|c| *c = ((*c as u32 * a + 127) / 255) as u8);
        }
    }
}

fn picture(path: &str, size: u32) -> Result<Vec<u8>> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let file = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        square(&wic, &file, size, Cut::None)
    }
}

enum Cut {
    None,
    Spotify,
    Middle,
}

fn photo(path: &str, size: u32) -> Result<Vec<u8>> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let file = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        square(&wic, &file, size, Cut::Middle)
    }
}

fn from_memory(file: &[u8], size: u32, spotify: bool) -> Result<Vec<u8>> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = SHCreateMemStream(Some(file)).ok_or_else(windows::core::Error::empty)?;
        let file = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        square(&wic, &file, size, if spotify { Cut::Spotify } else { Cut::None })
    }
}

fn logo(ink: (f32, f32, f32), size: u32) -> Result<Vec<u8>> {
    let mut pixels = from_memory(LOGO, size, false)?;
    // Its thin lines would look faint when they are light and small.
    let lift = if crate::is_bright((ink.0, ink.1, ink.2, 1.0)) && size < 64 { 0.8 } else { 1.0 };
    for p in pixels.as_chunks_mut::<4>().0 {
        let a = ((p[3] as f32 / 255.0).powf(lift) * 255.0).round();
        p[3] = a as u8;
        (p[0], p[1], p[2]) = ((a * ink.2).round() as u8, (a * ink.1).round() as u8, (a * ink.0).round() as u8);
    }
    Ok(pixels)
}

/// Fits the picture in a square without stretching it.
unsafe fn square(wic: &IWICImagingFactory, file: &IWICBitmapDecoder, size: u32, cut: Cut) -> Result<Vec<u8>> {
    unsafe {
        // An .ico holds several sizes.
        let mut best = (file.GetFrame(0)?, 0);
        for i in 0..file.GetFrameCount()?.min(32) {
            let frame = file.GetFrame(i)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            if w > best.1 {
                best = (frame, w);
            }
        }
        let mut source: IWICBitmapSource = best.0.cast()?;
        let (mut w, mut h) = (0, 0);
        source.GetSize(&mut w, &mut h)?;
        let part = match cut {
            Cut::Spotify if (w, h) == (300, 300) => Some(WICRect { X: 33, Y: 0, Width: 234, Height: 234 }),
            Cut::Middle if w != h => {
                let side = w.min(h) as i32;
                Some(WICRect { X: (w as i32 - side) / 2, Y: (h as i32 - side) / 2, Width: side, Height: side })
            }
            _ => None,
        };
        if let Some(part) = part {
            let inside = wic.CreateBitmapClipper()?;
            inside.Initialize(&source, &part)?;
            source = inside.cast()?;
            (w, h) = (part.Width as u32, part.Height as u32);
        }
        let k = size as f32 / w.max(h).max(1) as f32;
        let fit = |v: u32| ((v as f32 * k).round() as u32).clamp(1, size);
        let (w, h) = (fit(w), fit(h));

        let bgra = wic.CreateFormatConverter()?;
        let format = &GUID_WICPixelFormat32bppPBGRA;
        bgra.Initialize(&source, format, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let small = wic.CreateBitmapScaler()?;
        small.Initialize(&bgra, w, h, WICBitmapInterpolationModeFant)?;
        let mut tight = vec![0u8; (w * h * 4) as usize];
        small.CopyPixels(std::ptr::null(), w * 4, &mut tight)?;

        let mut out = vec![0u8; (size * size * 4) as usize];
        let (left, top) = ((size - w) / 2, (size - h) / 2);
        for (y, row) in tight.chunks((w * 4) as usize).enumerate() {
            let at = (((top + y as u32) * size + left) * 4) as usize;
            out[at..at + row.len()].copy_from_slice(row);
        }
        Ok(out)
    }
}

fn take(s: PWSTR) -> Option<String> {
    unsafe {
        let out = s.to_string().ok();
        CoTaskMemFree(Some(s.0 as *const _));
        out
    }
}

fn apps() -> Result<Vec<App>> {
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        let mut out = Vec::new();
        loop {
            let mut next = [None];
            let mut got = 0;
            if items.Next(&mut next, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(item) = next[0].take() else { break };
            let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok().and_then(take);
            let id = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok().and_then(take);
            if let (Some(name), Some(id)) = (name, id) {
                out.push(App { name, id });
            }
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_takes_the_color_of_the_text() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let red = logo((1.0, 0.0, 0.0), 192).unwrap();
        let area: usize = red.as_chunks::<4>().0.iter().map(|p| p[3] as usize).sum::<usize>() / 255;
        assert!(area > 1000, "only {area} pixels");
        assert!(red.as_chunks::<4>().0.iter().all(|p| p[0] == 0 && p[1] == 0 && p[2] == p[3]));
        assert_eq!(red[3], 0, "no background");
    }

    #[test]
    fn edges_are_blended_only_once() {
        let mut apart = [200, 100, 0, 128, 255, 255, 255, 255, 90, 90, 90, 0];
        blend_edges(&mut apart);
        assert_eq!(apart, [100, 50, 0, 128, 255, 255, 255, 255, 0, 0, 0, 0]);
        let done = apart;
        blend_edges(&mut apart);
        assert_eq!(apart, done);
    }

    #[test]
    fn pictures_fit_without_stretching() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        // 2 by 1 pixels, red, as a 24-bit .bmp
        let mut bmp = b"BM\x3e\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x02\0\0\0\x01\0\0\0\x01\0\x18\0".to_vec();
        bmp.resize(54, 0);
        bmp.extend([0, 0, 255, 0, 0, 255, 0, 0]);
        let path = std::env::temp_dir().join(format!("onyx-{}.bmp", std::process::id()));
        std::fs::write(&path, bmp).unwrap();
        let out = picture(path.to_str().unwrap(), 8).unwrap();
        let middle = photo(path.to_str().unwrap(), 8).unwrap();
        assert!(middle.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 255, 255]), "no gaps");
        std::fs::remove_file(&path).unwrap();
        let pixel = |x: usize, y: usize| &out[(y * 8 + x) * 4..][..4];
        assert_eq!((pixel(0, 0), pixel(0, 4), pixel(7, 7)), (&[0u8; 4][..], &[0, 0, 255, 255][..], &[0u8; 4][..]));
        assert!(picture("C:\\nope.png", 8).is_err());
    }
}
