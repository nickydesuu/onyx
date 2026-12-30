//! Open windows, as the taskbar and Alt+Tab would list them.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use windows::{
    core::{w, BOOL, PWSTR},
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, HWND, LPARAM, PROPERTYKEY, RECT, WPARAM},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Gdi::{GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST},
        },
        Storage::Packaging::Appx::GetApplicationUserModelId,
        System::{
            Com::{CoTaskMemFree, StructuredStorage::PropVariantToStringAlloc},
            Threading::{
                AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
                QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_TERMINATE,
            },
        },
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, MOD_WIN},
            Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            WindowsAndMessaging::*,
        },
    },
};

const PKEY_APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
    pid: 5,
};

#[derive(Debug, Clone, PartialEq)]
pub struct AppWindow {
    pub hwnd: HWND,
    pub title: String,
    /// Application id from the window or the program, used by Store apps and
    /// web apps.
    pub app_id: Option<String>,
    pub exe: String,
    key: String,
    pub monitor: HMONITOR,
    pub maximized: bool,
}

impl AppWindow {
    /// Windows with the same key share one button. It survives updates.
    pub fn group(&self) -> &str {
        &self.key
    }
}

pub fn all() -> Vec<AppWindow> {
    unsafe extern "system" fn add(h: HWND, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<AppWindow>) };
        if let Some(w) = describe(h) {
            out.push(w);
        }
        true.into()
    }
    let mut list: Vec<AppWindow> = Vec::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&mut list as *mut _ as isize)) };
    list
}

fn describe(hwnd: HWND) -> Option<AppWindow> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return None;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let forced = ex & WS_EX_APPWINDOW.0 != 0;
        let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid());
        if ex & WS_EX_TOOLWINDOW.0 != 0 || (!forced && (owned || ex & WS_EX_NOACTIVATE.0 != 0)) {
            return None;
        }
        // Set by the shell for windows that asked not to be listed.
        if !GetPropW(hwnd, w!("ITaskList_Deleted")).is_invalid() {
            return None;
        }
        // Cloaked: other virtual desktops and suspended Store apps.
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 {
            return None;
        }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, &mut buf);
        if n <= 0 {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            return None;
        }
        let exe = exe_path(pid).unwrap_or_default();
        let app_id = app_id(hwnd).or_else(|| store_id(pid));
        Some(AppWindow {
            hwnd,
            title: String::from_utf16_lossy(&buf[..n as usize]),
            key: app_id.clone().unwrap_or_else(|| shell_core::versions::steady(&exe)),
            app_id,
            exe,
            monitor: MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            maximized: IsZoomed(hwnd).as_bool() && !IsIconic(hwnd).as_bool(),
        })
    }
}

fn app_id(hwnd: HWND) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let value = store.GetValue(&PKEY_APP_ID).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        let s = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        s.filter(|s| !s.is_empty())
    }
}

/// Application id of a program installed as a package, like those of the Store.
fn store_id(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let r = GetApplicationUserModelId(process, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(process);
        // The length includes the final zero.
        (r == ERROR_SUCCESS && len > 1).then(|| String::from_utf16_lossy(&buf[..len as usize - 1]))
    }
}

pub fn exe_path(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

pub fn foreground() -> HWND {
    unsafe { GetForegroundWindow() }
}

/// What covers a display entirely.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Fullscreen {
    pub monitor: HMONITOR,
    /// A browser or a video player. Anything else could be a game, and those
    /// must not find us listening to the keyboard or the mouse.
    pub video: bool,
}

/// Only programs known to be harmless: a wrong "no" costs the Windows key, a
/// wrong "yes" could upset an anti-cheat.
fn plays_video(exe: &str) -> bool {
    const KNOWN: [&str; 24] = [
        "brave.exe", "chrome.exe", "chromium.exe", "msedge.exe", "firefox.exe", "librewolf.exe", "waterfox.exe",
        "zen.exe", "opera.exe", "opera_gx.exe", "vivaldi.exe", "arc.exe", "thorium.exe", "vlc.exe", "mpv.exe",
        "mpvnet.exe", "mpc-hc.exe", "mpc-hc64.exe", "mpc-be64.exe", "potplayermini64.exe", "wmplayer.exe",
        "microsoft.media.player.exe", "plex.exe", "stremio.exe",
    ];
    let name = exe.rsplit('\\').next().unwrap_or(exe).to_lowercase();
    KNOWN.contains(&name.as_str())
}

/// The full-screen game or video that has the focus, if any.
pub fn fullscreen() -> Option<Fullscreen> {
    unsafe {
        let hwnd = GetForegroundWindow();
        // The desktop, Start, Search and Task View cover the display too.
        const SHELL: [&str; 6] = [
            "Progman",
            "WorkerW",
            "Windows.UI.Core.CoreWindow",
            "XamlExplorerHostIslandWindow",
            "MultitaskingViewFrame",
            "ForegroundStaging",
        ];
        if hwnd.is_invalid() || SHELL.contains(&crate::class_name(hwnd).as_str()) {
            return None;
        }
        // Maximised windows also cover the display but keep their title bar.
        if GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0 {
            return None;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).ok()?;
        GetMonitorInfoW(monitor, &mut info).ok().ok()?;
        let m = info.rcMonitor;
        (r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom).then(|| {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            Fullscreen { monitor, video: exe_path(pid).is_some_and(|e| plays_video(&e)) }
        })
    }
}

/// Brings one of our own or another app's window to the front.
pub fn activate(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return;
        }
        // Windows only grants focus to the process that got the last input.
        crate::keyboard::claim_input();
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return;
        }
        // Joining the input of a game could stall it, and looks suspicious.
        if !crate::keyboard::may_inject() {
            return;
        }
        let other = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let me = GetCurrentThreadId();
        if other != 0 && other != me && AttachThreadInput(me, other, true).as_bool() {
            let _ = SetForegroundWindow(hwnd);
            let _ = AttachThreadInput(me, other, false);
        }
    }
}

pub fn minimize(hwnd: HWND) {
    let _ = unsafe { ShowWindowAsync(hwnd, SW_MINIMIZE) };
}

pub fn exists(hwnd: HWND) -> bool {
    unsafe { IsWindow(Some(hwnd)) }.as_bool()
}

pub fn title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// Asks a window to close, as its own X button does.
pub fn close(hwnd: HWND) {
    let _ = unsafe { PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
}

/// The process behind a window. Store apps are drawn inside a frame that
/// belongs to a process shared by all of them, so look inside it.
fn owner(hwnd: HWND) -> Option<u32> {
    let pid = |h| {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        (pid != 0).then_some(pid)
    };
    if crate::class_name(hwnd) == "ApplicationFrameWindow" {
        let inner = unsafe { FindWindowExW(Some(hwnd), None, w!("Windows.UI.Core.CoreWindow"), None) }.ok()?;
        return pid(inner);
    }
    pid(hwnd)
}

/// Explorer also draws the desktop, so its windows can only be closed.
pub fn can_end(hwnd: HWND) -> bool {
    owner(hwnd).is_some_and(|p| p != crate::taskbar::explorer_pid() && p != unsafe { GetCurrentProcessId() })
}

/// Ends the programs behind these windows at once. Unsaved work is lost.
pub fn end(windows: &[HWND]) -> bool {
    let mut pids: Vec<u32> = windows.iter().filter(|h| can_end(**h)).filter_map(|h| owner(*h)).collect();
    pids.sort_unstable();
    pids.dedup();
    // Tries them all, even if one fails.
    let failed = pids.into_iter().filter(|p| !end_process(*p)).count();
    failed == 0
}

pub fn end_process(pid: u32) -> bool {
    let ended = unsafe {
        OpenProcess(PROCESS_TERMINATE, false, pid).and_then(|p| {
            let r = TerminateProcess(p, 1);
            let _ = CloseHandle(p);
            r
        })
    };
    ended.is_ok()
}

/// Closes Windows' own Start as soon as it opens and posts a message, so that
/// the launcher takes its place. Used during games: no key is listened to, held
/// back or simulated.
///
/// Windows only lets us come to the front if it has just handed us a key, so
/// the Windows key is also registered as a hotkey. That arrives when the key
/// goes down, before knowing whether it is part of Win+E, so all it does is
/// `unlock_front`.
pub struct StartWatch(HWINEVENTHOOK, HWND);

const HOTKEYS: [(i32, u32); 2] = [(0x4F1, 0x5B), (0x4F2, 0x5C)];

static START_TARGET: AtomicIsize = AtomicIsize::new(0);
/// The last window in front that was neither ours nor part of Start.
static LAST_APP: AtomicIsize = AtomicIsize::new(0);
static START_MESSAGE: AtomicU32 = AtomicU32::new(0);

impl StartWatch {
    pub fn new(target: HWND, message: u32) -> Option<Self> {
        START_TARGET.store(target.0 as isize, Relaxed);
        START_MESSAGE.store(message, Relaxed);
        note_app(unsafe { GetForegroundWindow() });
        hide_start(true);
        let (from, to) = (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND);
        let hook = unsafe { SetWinEventHook(from, to, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT) };
        if hook.is_invalid() {
            return None;
        }
        for (id, key) in HOTKEYS {
            let _ = unsafe { RegisterHotKey(Some(target), id, MOD_WIN | MOD_NOREPEAT, key) };
        }
        Some(Self(hook, target))
    }
}

impl Drop for StartWatch {
    fn drop(&mut self) {
        for (id, _) in HOTKEYS {
            let _ = unsafe { UnregisterHotKey(Some(self.1), id) };
        }
        lock_front();
        hide_start(false);
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

/// Hides Start and Search from view, or shows them normally again. They still
/// open, which is how we learn that the Windows key was pressed alone.
pub fn hide_start(on: bool) {
    let mut prev = None;
    while let Ok(h) = unsafe { FindWindowExW(None, prev, w!("Windows.UI.Core.CoreWindow"), None) } {
        if is_start(h) {
            crate::set_see_through(h, on);
        }
        prev = Some(h);
    }
}

/// Milliseconds during which Windows refuses to change the window in front,
/// as they were before `unlock_front`. MAX means that nothing is changed.
static FRONT_LOCK: AtomicU32 = AtomicU32::new(u32::MAX);

/// For a moment, lets us come to the front. Only works right after a hotkey.
/// The change is not saved: signing out also undoes it.
pub fn unlock_front() {
    unsafe {
        let mut before = 0u32;
        let read = SystemParametersInfoW(
            SPI_GETFOREGROUNDLOCKTIMEOUT,
            0,
            Some(&mut before as *mut u32 as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        if read.is_ok() && before != 0 && set_front_lock(0) {
            FRONT_LOCK.store(before, Relaxed);
        }
    }
}

/// Undoes `unlock_front`, so that no other program can steal the focus.
pub fn lock_front() {
    let before = FRONT_LOCK.load(Relaxed);
    if before != u32::MAX && set_front_lock(before) {
        FRONT_LOCK.store(u32::MAX, Relaxed);
    }
}

fn set_front_lock(ms: u32) -> bool {
    // The value travels in the place of the pointer.
    let value = Some(ms as usize as *mut _);
    unsafe { SystemParametersInfoW(SPI_SETFOREGROUNDLOCKTIMEOUT, 0, value, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok()
}

fn is_start(hwnd: HWND) -> bool {
    if crate::class_name(hwnd) != "Windows.UI.Core.CoreWindow" {
        return false;
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let exe = exe_path(pid).unwrap_or_default().to_lowercase();
    exe.ends_with("\\startmenuexperiencehost.exe") || exe.ends_with("\\searchhost.exe")
}

/// In front only while Windows changes from one window to another.
pub fn is_passing(hwnd: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    hwnd.is_invalid()
        || pid == unsafe { GetCurrentProcessId() }
        || crate::class_name(hwnd) == "ForegroundStaging"
        || is_start(hwnd)
}

fn note_app(hwnd: HWND) {
    if !is_passing(hwnd) {
        LAST_APP.store(hwnd.0 as isize, Relaxed);
    }
}

/// Gives the focus back to the window that had it before the launcher. Returns
/// true once that is settled: it is in front, or the user chose another one.
pub fn give_back_focus() -> bool {
    let app = HWND(LAST_APP.load(Relaxed) as *mut _);
    let front = foreground();
    if front == app || !is_passing(front) || !exists(app) {
        return true;
    }
    let _ = unsafe { SetForegroundWindow(app) };
    foreground() == app
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, hwnd: HWND, _: i32, _: i32, _: u32, _: u32) {
    note_app(hwnd);
    if is_start(hwnd) {
        let target = HWND(START_TARGET.load(Relaxed) as *mut _);
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        let _ = unsafe { PostMessageW(Some(target), START_MESSAGE.load(Relaxed), WPARAM(0), LPARAM(0)) };
    }
}

static WATCHED: AtomicIsize = AtomicIsize::new(0);
static ZOOMED: AtomicBool = AtomicBool::new(false);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);

/// Posts a message when the watched window is maximised or restored, which
/// Windows does not announce. Listens to that window's thread only.
pub struct ZoomWatch(HWINEVENTHOOK);

impl ZoomWatch {
    pub fn new(hwnd: HWND, target: HWND, message: u32) -> Option<Self> {
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if thread == 0 {
            return None;
        }
        WATCHED.store(hwnd.0 as isize, Relaxed);
        ZOOMED.store(unsafe { IsZoomed(hwnd) }.as_bool(), Relaxed);
        TARGET.store(target.0 as isize, Relaxed);
        MESSAGE.store(message, Relaxed);
        let (from, to) = (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE);
        let hook = unsafe { SetWinEventHook(from, to, None, Some(on_move), pid, thread, WINEVENT_OUTOFCONTEXT) };
        (!hook.is_invalid()).then_some(Self(hook))
    }

    pub fn window(&self) -> HWND {
        HWND(WATCHED.load(Relaxed) as *mut _)
    }
}

impl Drop for ZoomWatch {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

unsafe extern "system" fn on_move(_: HWINEVENTHOOK, _: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 && hwnd.0 as isize == WATCHED.load(Relaxed) {
        let now = unsafe { IsZoomed(hwnd) }.as_bool();
        if ZOOMED.swap(now, Relaxed) != now {
            let target = HWND(TARGET.load(Relaxed) as *mut _);
            let _ = unsafe { PostMessageW(Some(target), MESSAGE.load(Relaxed), WPARAM(0), LPARAM(0)) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only touches the programs it starts itself.
    #[test]
    #[ignore]
    fn closes_and_ends_the_right_program() {
        let open = || {
            let child = std::process::Command::new("charmap.exe").spawn().unwrap();
            let window = (0..50).find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(100));
                all().into_iter().find(|w| owner(w.hwnd) == Some(child.id())).map(|w| w.hwnd)
            });
            (child, window.expect("Character Map shows its window"))
        };
        let gone = |c: &mut std::process::Child| {
            (0..30).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(100));
                c.try_wait().unwrap().is_some()
            })
        };
        let ((mut a, wa), (mut b, wb)) = (open(), open());
        assert!(can_end(wa) && title(wa) == title(wb));
        close(wa);
        assert!(gone(&mut a));
        assert!(b.try_wait().unwrap().is_none(), "the other one is untouched");
        assert!(end(&[wb]));
        assert!(gone(&mut b));
    }

    #[test]
    fn games_are_never_taken_for_videos() {
        for e in [r"C:\Program Files\BraveSoftware\brave.exe", "VLC.EXE", r"D:\mpc-hc64.exe"] {
            assert!(plays_video(e), "{e}");
        }
        for e in ["", r"C:\Games\FortniteClient-Win64-Shipping.exe", "RobloxPlayerBeta.exe", r"C:\chrome.exe\game.exe"] {
            assert!(!plays_video(e), "{e}");
        }
    }

    #[test]
    fn explorer_cannot_be_ended() {
        if let Some(taskbar) = crate::taskbar::primary() {
            assert!(!can_end(taskbar));
        }
        assert!(!can_end(HWND::default()));
    }

    /// Shows a small window for a moment: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn notices_maximising_and_restoring() {
        unsafe {
            let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
            let make = |s| CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("test"), s, 0, 0, 300, 200, None, None, None, None);
            let (window, listener) = (make(style).unwrap(), make(WS_POPUP).unwrap());
            let watch = ZoomWatch::new(window, listener, WM_APP).unwrap();
            assert_eq!(watch.window(), window);
            let notices = || {
                let (mut msg, mut n) = (MSG::default(), 0);
                for _ in 0..40 {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        n += (msg.hwnd == listener && msg.message == WM_APP) as i32;
                        DispatchMessageW(&msg);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                n
            };
            notices();
            let _ = SetWindowPos(window, None, 50, 50, 0, 0, SWP_NOSIZE);
            assert_eq!(notices(), 0, "moving is not maximising");
            let _ = ShowWindow(window, SW_MAXIMIZE);
            assert_eq!(notices(), 1);
            let _ = ShowWindow(window, SW_RESTORE);
            assert_eq!(notices(), 1);
            let _ = DestroyWindow(window);
        }
    }
}