//! Reads installed apps and their icons on a background thread, because the
//! shell can take tens of milliseconds per icon.

use std::sync::mpsc::{channel, Receiver, Sender};
use windows::{
    core::{Result, HSTRING, PWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, SIZE, WPARAM},
        Graphics::Gdi::*,
        System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED},
        UI::{Shell::*, WindowsAndMessaging::PostMessageW},
    },
};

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
        Ok(pixels)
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
