//! Notification-area icons of other programs.
//!
//! `Shell_NotifyIcon` finds the first window of class `Shell_TrayWnd` and sends
//! it a WM_COPYDATA. We keep a window of that class in front of Explorer's,
//! read the message and pass it on, so Explorer's own tray stays complete and
//! is correct the moment we exit. This protocol is not documented.

use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicIsize, AtomicU32, AtomicU64, Ordering::Relaxed},
        Mutex,
    },
};
use windows::{
    core::{w, BOOL, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::{
            DataExchange::COPYDATASTRUCT,
            LibraryLoader::GetModuleHandleW,
            Registry::*,
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::WindowsAndMessaging::*,
    },
};

/// Title that tells our window apart from Explorer's.
pub const TITLE: &str = "Onyx tray";
/// Side of the pixel data in `TrayIcon`.
pub const ICON_PX: i32 = 32;

const TIMER_FRONT: usize = 1;
const STOP: u32 = WM_APP + 1;

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 1;
const NIF_ICON: u32 = 2;
const NIF_TIP: u32 = 4;
const NIF_STATE: u32 = 8;
const NIF_GUID: u32 = 0x20;
const NIN_SELECT: u32 = WM_USER;

#[derive(Clone, Debug)]
pub struct TrayIcon {
    /// Stable while the icon exists.
    pub id: u64,
    /// Changes whenever `pixels` does.
    pub revision: u64,
    /// Premultiplied BGRA, `ICON_PX` square. Empty if the app gave no icon.
    pub pixels: Vec<u8>,
    pub tip: String,
    pub hidden: bool,
    /// File name of its program, in lower case.
    pub exe: String,
    /// The user chose "always show" for it in Windows settings.
    pub promoted: bool,
    hwnd: isize,
    uid: u32,
    guid: [u8; 16],
    callback: u32,
    version: u32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button {
    LeftDown,
    LeftUp,
    LeftDouble,
    RightDown,
    RightUp,
}

static ICONS: Mutex<Vec<TrayIcon>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);

/// Icons to show, in the order the programs added them.
pub fn icons() -> Vec<TrayIcon> {
    ICONS.lock().map(|l| l.iter().filter(|i| !i.hidden && !i.pixels.is_empty()).cloned().collect()).unwrap_or_default()
}

/// Reads again which icons the user wants always visible.
pub fn reload_promoted() {
    let Ok(mut list) = ICONS.lock() else { return };
    let mut any = false;
    for i in list.iter_mut() {
        let now = is_promoted(HWND(i.hwnd as *mut _), i.uid);
        any |= std::mem::replace(&mut i.promoted, now) != now;
    }
    drop(list);
    if any {
        changed();
    }
}

/// Posts `message` to `target` whenever the icons change.
pub fn start(target: HWND, message: u32) {
    TARGET.store(target.0 as isize, Relaxed);
    MESSAGE.store(message, Relaxed);
    std::thread::spawn(|| unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            lpszClassName: w!("Shell_TrayWnd"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let title: Vec<u16> = TITLE.encode_utf16().chain([0]).collect();
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("Shell_TrayWnd"),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0, 0, 0, 0, None, None, Some(module.into()), None,
        ) else {
            return;
        };
        WINDOW.store(hwnd.0 as isize, Relaxed);
        // Store apps and other low-privilege senders.
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
        bring_to_front(hwnd);
        SetTimer(Some(hwnd), TIMER_FRONT, 2000, None);
        // Every program answers this by adding its icons again.
        let _ = SendNotifyMessageW(HWND_BROADCAST, RegisterWindowMessageW(w!("TaskbarCreated")), WPARAM(0), LPARAM(0));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&msg);
        }
    });
}

/// Steps aside so that programs talk to Explorer directly again.
pub fn stop() {
    let hwnd = HWND(WINDOW.swap(0, Relaxed) as *mut _);
    if !hwnd.is_invalid() {
        unsafe {
            SendMessageTimeoutW(hwnd, STOP, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 500, None);
        }
    }
}

fn bring_to_front(hwnd: HWND) {
    // FindWindow returns the first match in z-order.
    if unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) } != Ok(hwnd) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) };
    }
}

fn changed() {
    let target = HWND(TARGET.load(Relaxed) as *mut _);
    let _ = unsafe { PostMessageW(Some(target), MESSAGE.load(Relaxed), WPARAM(0), LPARAM(0)) };
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COPYDATA => {
                let result = forward(msg, wp, lp);
                let data = &*(lp.0 as *const COPYDATASTRUCT);
                if data.dwData == 1 && !data.lpData.is_null() {
                    let bytes = std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
                    if let Some(n) = Notify::parse(bytes) {
                        let adding = n.message == NIM_ADD;
                        if apply(n) {
                            changed();
                        }
                        // Explorer rejects icons it already has, which would
                        // make programs believe theirs is missing.
                        if adding {
                            return LRESULT(1);
                        }
                    }
                }
                result
            }
            WM_TIMER => {
                bring_to_front(hwnd);
                forget_dead();
                LRESULT(0)
            }
            STOP => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            // Other messages meant for the real taskbar.
            m if m >= WM_USER && m != STOP => forward(msg, wp, lp),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

unsafe fn forward(msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(real) = crate::taskbar::primary() else { return LRESULT(0) };
    let mut result = 0usize;
    unsafe { SendMessageTimeoutW(real, msg, wp, lp, SMTO_ABORTIFHUNG, 2000, Some(&mut result)) };
    LRESULT(result as isize)
}

/// The part of SHELLTRAYDATA we use. Handles are 32-bit even on 64-bit Windows.
struct Notify {
    message: u32,
    hwnd: isize,
    uid: u32,
    flags: u32,
    callback: u32,
    icon: u32,
    tip: String,
    state: u32,
    state_mask: u32,
    version: u32,
    guid: [u8; 16],
}

impl Notify {
    fn parse(b: &[u8]) -> Option<Self> {
        const SIGNATURE: u32 = 0x3475_3423;
        const NID: usize = 8;
        let u32_at = |o: usize| b.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
        if u32_at(0)? != SIGNATURE {
            return None;
        }
        // Old programs send a shorter structure; missing fields read as zero.
        let field = |o: usize| u32_at(NID + o).unwrap_or(0);
        let tip: Vec<u16> = b
            .get(NID + 24..)
            .unwrap_or_default()
            .chunks(2)
            .take(128)
            .map_while(|c| (c.len() == 2).then(|| u16::from_le_bytes([c[0], c[1]])))
            .take_while(|c| *c != 0)
            .collect();
        Some(Self {
            message: u32_at(4)?,
            hwnd: u32_at(NID + 4)? as i32 as isize,
            uid: u32_at(NID + 8)?,
            flags: u32_at(NID + 12)?,
            callback: field(16),
            icon: field(20),
            tip: String::from_utf16_lossy(&tip),
            state: field(280),
            state_mask: field(284),
            version: field(800),
            guid: b.get(NID + 936..NID + 952).and_then(|g| g.try_into().ok()).unwrap_or_default(),
        })
    }

    fn matches(&self, i: &TrayIcon) -> bool {
        if self.flags & NIF_GUID != 0 {
            i.guid == self.guid
        } else {
            i.hwnd == self.hwnd && i.uid == self.uid
        }
    }

    /// Volume, network, battery… which Windows adds on its own and we replace.
    fn is_system(&self) -> bool {
        // {7820AE7x-23E3-4229-82C1-E41CB67D5B9C}
        self.flags & NIF_GUID != 0
            && self.guid[1..4] == [0xAE, 0x20, 0x78]
            && self.guid[4..] == [0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C]
    }
}

/// Returns true if something visible changed.
fn apply(n: Notify) -> bool {
    if n.is_system() {
        return false;
    }
    // Slow work happens before taking the lock.
    let pixels = (n.flags & NIF_ICON != 0 && n.message <= NIM_MODIFY).then(|| pixels(n.icon)).flatten();
    let Ok(mut list) = ICONS.lock() else { return false };
    let at = list.iter().position(|i| n.matches(i));
    let at = match (n.message, at) {
        (NIM_DELETE, Some(i)) => {
            list.remove(i);
            return true;
        }
        (NIM_SETVERSION, Some(i)) => {
            list[i].version = n.version;
            return false;
        }
        (NIM_ADD, None) => {
            let guid = if n.flags & NIF_GUID != 0 { n.guid } else { [0; 16] };
            list.push(TrayIcon {
                id: NEXT.fetch_add(1, Relaxed),
                revision: 0,
                pixels: Vec::new(),
                tip: String::new(),
                hidden: false,
                exe: exe_name(HWND(n.hwnd as *mut _)).unwrap_or_default(),
                promoted: is_promoted(HWND(n.hwnd as *mut _), n.uid),
                hwnd: n.hwnd,
                uid: n.uid,
                guid,
                callback: 0,
                version: 0,
            });
            list.len() - 1
        }
        (NIM_ADD | NIM_MODIFY, Some(i)) => i,
        _ => return false,
    };
    let icon = &mut list[at];
    let mut visible = n.message == NIM_ADD;
    // An app that restarted keeps its GUID but has a new window.
    icon.hwnd = n.hwnd;
    icon.uid = n.uid;
    if n.flags & NIF_MESSAGE != 0 {
        icon.callback = n.callback;
    }
    if n.flags & NIF_TIP != 0 {
        icon.tip = n.tip;
    }
    if n.flags & NIF_STATE != 0 && n.state_mask & 1 != 0 {
        let hidden = n.state & 1 != 0;
        visible |= icon.hidden != hidden;
        icon.hidden = hidden;
    }
    if let Some(p) = pixels.filter(|p| *p != icon.pixels) {
        icon.pixels = p;
        icon.revision = NEXT.fetch_add(1, Relaxed);
        visible = true;
    }
    visible
}

/// Programs that crash never remove their icons.
fn forget_dead() {
    let Ok(mut list) = ICONS.lock() else { return };
    let before = list.len();
    list.retain(|i| unsafe { IsWindow(Some(HWND(i.hwnd as *mut _))) }.as_bool());
    if list.len() != before {
        drop(list);
        changed();
    }
}

/// Renders the icon over black and over white; the difference is its alpha.
/// Works the same for modern icons and for old ones with a 1-bit mask.
fn pixels(icon: u32) -> Option<Vec<u8>> {
    let icon = HICON(icon as i32 as isize as *mut c_void);
    if icon.is_invalid() {
        return None;
    }
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: ICON_PX,
                biHeight: -ICON_PX,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, bmp.into());
        let len = (ICON_PX * ICON_PX * 4) as usize;
        let render = |fill: u8| {
            std::ptr::write_bytes(bits as *mut u8, fill, len);
            let ok = DrawIconEx(dc, 0, 0, icon, ICON_PX, ICON_PX, 0, None, DI_NORMAL).is_ok();
            let _ = GdiFlush();
            ok.then(|| std::slice::from_raw_parts(bits as *const u8, len).to_vec())
        };
        let both = render(0).zip(render(255));
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        let (mut black, white) = both?;
        for (b, w) in black.as_chunks_mut::<4>().0.iter_mut().zip(white.as_chunks::<4>().0) {
            let clear = (0..3).map(|c| w[c].saturating_sub(b[c])).max().unwrap_or(0);
            b[3] = 255 - clear;
            for c in 0..3 {
                b[c] = b[c].min(b[3]);
            }
        }
        Some(black)
    }
}

/// Reads the "show in taskbar" switch from Windows settings.
fn is_promoted(hwnd: HWND, uid: u32) -> bool {
    let Some(exe) = exe_name(hwnd) else { return false };
    let mut found = false;
    each_setting(|name, id, on| {
        if name != exe {
            return true;
        }
        if id == Some(uid) {
            found = on;
            return false;
        }
        // Programs with changing ids: any promoted entry counts.
        found |= on;
        true
    });
    found
}

/// Goes through what Windows remembers of every icon: file name of its program
/// in lower case, identifier, and whether it is promoted. Stops at `false`.
fn each_setting(mut visit: impl FnMut(String, Option<u32>, bool) -> bool) {
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!("Control Panel\\NotifyIconSettings"), None, KEY_READ, &mut root)
            != ERROR_SUCCESS
        {
            return;
        }
        for i in 0.. {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(root, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None) != ERROR_SUCCESS {
                break;
            }
            let key = PCWSTR(name.as_ptr());
            let mut path = [0u16; 600];
            let mut size = size_of_val(&path) as u32;
            let read = RegGetValueW(
                root, key, w!("ExecutablePath"), RRF_RT_REG_SZ, None, Some(path.as_mut_ptr() as *mut _), Some(&mut size),
            );
            if read != ERROR_SUCCESS {
                continue;
            }
            // Paths may start with a folder GUID, so only the file name counts.
            let path = String::from_utf16_lossy(&path[..(size as usize / 2).saturating_sub(1)]).to_lowercase();
            let exe = path.rsplit('\\').next().unwrap_or_default().to_string();
            if !visit(exe, dword(root, key, w!("UID")), dword(root, key, w!("IsPromoted")) == Some(1)) {
                break;
            }
        }
        let _ = RegCloseKey(root);
    }
}
/// Programs running now that have had an icon, with the choice made in Windows
/// settings. File names in lower case.
pub fn programs() -> Vec<(String, bool)> {
    let running = running();
    let mut out: Vec<(String, bool)> = Vec::new();
    each_setting(|exe, _, on| {
        // Explorer's own are drawn by us.
        if exe != "explorer.exe" && running.contains(&exe) {
            match out.iter_mut().find(|o| o.0 == exe) {
                Some(o) => o.1 |= on,
                None => out.push((exe, on)),
            }
        }
        true
    });
    out.sort();
    out
}

fn running() -> Vec<String> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            out.push(String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase());
            more = Process32NextW(snapshot, &mut e).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    out
}

unsafe fn dword(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(root, key, name, RRF_RT_REG_DWORD, None, Some(&mut value as *mut _ as *mut _), Some(&mut size))
    };
    (r == ERROR_SUCCESS).then_some(value)
}

fn exe_name(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        ok.ok()?;
        String::from_utf16_lossy(&buf[..len as usize]).to_lowercase().rsplit('\\').next().map(str::to_string)
    }
}

/// The menu that a program opens for its own icon. Each one makes it its own
/// way, so this looks for windows that were not there before.
pub struct AppMenu {
    pid: u32,
    before: Vec<HWND>,
    menu: Vec<HWND>,
    checks: u32,
    gone: u32,
}

impl AppMenu {
    /// Call it before clicking the icon.
    pub fn expect(id: u64) -> Option<Self> {
        let hwnd = ICONS.lock().ok()?.iter().find(|i| i.id == id)?.hwnd;
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut pid)) };
        (pid != 0).then(|| Self { pid, before: visible_windows(pid), menu: Vec::new(), checks: 0, gone: 0 })
    }

    /// False once the menu closed, or if none came. Meant to be called every
    /// `CHECK_MS`. Keeps `card` behind the menu.
    pub fn is_open(&mut self, card: HWND) -> bool {
        self.checks += 1;
        let now = visible_windows(self.pid);
        if self.menu.is_empty() {
            self.menu = now.into_iter().filter(|h| !self.before.contains(h)).collect();
            for h in &self.menu {
                // Shown later, a topmost one is already in front.
                if unsafe { GetWindowLongPtrW(*h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 == 0 {
                    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                    let _ = unsafe { SetWindowPos(card, Some(*h), 0, 0, 0, 0, flags) };
                }
            }
            return !self.menu.is_empty() || self.checks < 1500 / Self::CHECK_MS;
        }
        // A moment more, for a click on the card to give it the focus.
        self.gone = if self.menu.iter().any(|h| now.contains(h)) { 0 } else { self.gone + 1 };
        self.gone < 2
    }

    pub const CHECK_MS: u32 = 80;
}

fn visible_windows(pid: u32) -> Vec<HWND> {
    unsafe extern "system" fn add(hwnd: HWND, lp: LPARAM) -> BOOL {
        let (pid, list) = unsafe { &mut *(lp.0 as *mut (u32, Vec<HWND>)) };
        let mut owner = 0;
        let mut r = RECT::default();
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == *pid && IsWindowVisible(hwnd).as_bool() && GetWindowRect(hwnd, &mut r).is_ok() {
                let real = r.right - r.left > 20 && r.bottom - r.top > 10;
                if real && !matches!(crate::class_name(hwnd).as_str(), "SysShadow" | "tooltips_class32") {
                    list.push(hwnd);
                }
            }
        }
        true.into()
    }
    let mut data = (pid, Vec::new());
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&mut data as *mut _ as isize)) };
    data.1
}

/// Tells the owner that its icon was clicked at `at` (screen pixels).
pub fn click(id: u64, button: Button, at: POINT) {
    let Some(icon) = ICONS.lock().ok().and_then(|l| l.iter().find(|i| i.id == id).cloned()) else { return };
    if icon.callback == 0 {
        return;
    }
    let hwnd = HWND(icon.hwnd as *mut _);
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        // Lets the program open its menu or window in front.
        let _ = AllowSetForegroundWindow(pid);
    }
    let post = |event: u32| {
        let (wp, lp) = if icon.version >= 4 {
            let xy = (at.x as u16 as usize) | ((at.y as u16 as usize) << 16);
            (xy, (event & 0xFFFF) as isize | ((icon.uid & 0xFFFF) as isize) << 16)
        } else {
            (icon.uid as usize, event as isize)
        };
        let _ = unsafe { PostMessageW(Some(hwnd), icon.callback, WPARAM(wp), LPARAM(lp)) };
    };
    match button {
        Button::LeftDown => post(WM_LBUTTONDOWN),
        Button::LeftDouble => post(WM_LBUTTONDBLCLK),
        Button::RightDown => post(WM_RBUTTONDOWN),
        Button::LeftUp => {
            post(WM_LBUTTONUP);
            if icon.version >= 3 {
                post(NIN_SELECT);
            }
        }
        Button::RightUp => {
            post(WM_RBUTTONUP);
            if icon.version >= 3 {
                post(WM_CONTEXTMENU);
            }
        }
    }
}

/// Our own window must never be mistaken for Explorer's.
pub(crate) fn is_ours(hwnd: HWND) -> bool {
    let mut buf = [0u16; 32];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n]) == TITLE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(kind: u32, uid: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 8 + 956];
        let mut put = |o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(0, 0x3475_3423);
        put(4, kind);
        put(8, 956);
        put(12, 0x1234);
        put(16, uid);
        put(20, flags);
        put(24, 0x8001);
        put(8 + 800, 4);
        for (i, c) in tip.encode_utf16().enumerate() {
            b[8 + 24 + i * 2..][..2].copy_from_slice(&c.to_le_bytes());
        }
        b
    }

    /// Shows two small windows for a moment.
    #[test]
    #[ignore]
    fn follows_the_menu_of_a_program() {
        let window = |x| unsafe {
            let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
            CreateWindowExW(ex, w!("STATIC"), w!(""), WS_POPUP | WS_VISIBLE, x, 0, 60, 60, None, None, None, None).unwrap()
        };
        let card = window(0);
        let pid = std::process::id();
        let mut m = AppMenu { pid, before: visible_windows(pid), menu: Vec::new(), checks: 0, gone: 0 };
        assert!(m.is_open(card) && m.menu.is_empty(), "still waiting for it");
        let menu = window(80);
        assert!(m.is_open(card) && m.menu == [menu]);
        unsafe { DestroyWindow(menu).unwrap() };
        assert!(m.is_open(card), "one more moment");
        assert!(!m.is_open(card));
        // A program that shows nothing does not keep us waiting for ever.
        let mut none = AppMenu { pid, before: visible_windows(pid), menu: Vec::new(), checks: 0, gone: 0 };
        assert!((0..40).any(|_| !none.is_open(card)));
        unsafe { DestroyWindow(card).unwrap() };
    }

    #[test]
    fn parses_and_tracks_icons() {
        let n = Notify::parse(&message(NIM_ADD, 7, NIF_MESSAGE | NIF_TIP, "Música")).unwrap();
        assert_eq!((n.hwnd, n.uid, n.callback, n.version, n.tip.as_str()), (0x1234, 7, 0x8001, 4, "Música"));
        assert!(apply(n));
        assert!(!apply(Notify::parse(&message(NIM_SETVERSION, 7, 0, "")).unwrap()));
        assert!(!apply(Notify::parse(&message(NIM_MODIFY, 99, NIF_TIP, "x")).unwrap()));
        {
            let list = ICONS.lock().unwrap();
            assert_eq!((list.len(), list[0].version, list[0].tip.as_str()), (1, 4, "Música"));
        }
        assert!(apply(Notify::parse(&message(NIM_DELETE, 7, 0, "")).unwrap()));
        assert!(ICONS.lock().unwrap().is_empty());
    }

    #[test]
    fn rejects_garbage_and_short_messages() {
        assert!(Notify::parse(&[]).is_none());
        assert!(Notify::parse(&[0; 964]).is_none());
        assert!(Notify::parse(&message(0, 1, 0, "")[..20]).is_none());
        assert!(Notify::parse(&message(0, 1, 0, "")[..60]).is_some());
    }

    #[test]
    fn recognises_system_icons() {
        let mut b = message(NIM_ADD, 0, NIF_GUID, "");
        let guid = windows::core::GUID::from_u128(0x7820AE73_23E3_4229_82C1_E41CB67D5B9C);
        b[8 + 936..8 + 940].copy_from_slice(&guid.data1.to_le_bytes());
        b[8 + 940..8 + 942].copy_from_slice(&guid.data2.to_le_bytes());
        b[8 + 942..8 + 944].copy_from_slice(&guid.data3.to_le_bytes());
        b[8 + 944..8 + 952].copy_from_slice(&guid.data4);
        assert!(Notify::parse(&b).unwrap().is_system());
    }
}
