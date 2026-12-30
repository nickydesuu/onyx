//! Open windows, as the taskbar and Alt+Tab would list them.

use windows::{
    core::{w, BOOL, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, PROPERTYKEY, RECT},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Gdi::{GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST},
        },
        System::{
            Com::{CoTaskMemFree, StructuredStorage::PropVariantToStringAlloc},
            Threading::{
                AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
                QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::{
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
    /// Application id from the window, used by Store apps and web apps.
    pub app_id: Option<String>,
    pub exe: String,
    pub monitor: HMONITOR,
}

impl AppWindow {
    /// Windows with the same key share one button.
    pub fn group(&self) -> &str {
        self.app_id.as_deref().unwrap_or(&self.exe)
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
        Some(AppWindow {
            hwnd,
            title: String::from_utf16_lossy(&buf[..n as usize]),
            app_id: app_id(hwnd),
            exe: exe_path(pid).unwrap_or_default(),
            monitor: MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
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

fn exe_path(pid: u32) -> Option<String> {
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

/// The display covered by a full-screen game or video, if one has the focus.
pub fn fullscreen_monitor() -> Option<HMONITOR> {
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
        (r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom).then_some(monitor)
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
