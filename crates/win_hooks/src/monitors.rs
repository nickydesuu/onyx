use windows::{
    core::{BOOL, PCWSTR},
    Win32::{
        Foundation::{LPARAM, POINT, RECT},
        Graphics::Gdi::*,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::{
                GetCursorPos, SystemParametersInfoW, EDD_GET_DEVICE_INTERFACE_NAME, MONITORINFOF_PRIMARY, SPIF_SENDCHANGE,
                SPI_SETWORKAREA,
            },
        },
    },
};

#[derive(Debug, Clone)]
pub struct Monitor {
    pub handle: HMONITOR,
    /// Contains the EDID model, so it identifies the physical display.
    pub device_path: String,
    pub rect: RECT,
    pub primary: bool,
    pub scale: f32,
}

pub fn all() -> Vec<Monitor> {
    unsafe extern "system" fn add(h: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<HMONITOR>) };
        out.push(h);
        true.into()
    }
    let mut handles: Vec<HMONITOR> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut handles as *mut _ as isize)) };
    handles.into_iter().filter_map(describe).collect()
}

/// Model name as Windows settings show it, e.g. "LG ULTRAGEAR".
pub fn friendly_name(device_path: &str) -> Option<String> {
    use windows::Win32::Devices::Display::*;
    let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]);
    unsafe {
        let (mut paths, mut modes) = (0, 0);
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes).ok().ok()?;
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS, &mut paths, path.as_mut_ptr(), &mut modes, mode.as_mut_ptr(), None,
        )
        .ok()
        .ok()?;
        path.iter().take(paths as usize).find_map(|p| {
            let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            name.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            name.header.adapterId = p.targetInfo.adapterId;
            name.header.id = p.targetInfo.id;
            let ok = DisplayConfigGetDeviceInfo(&mut name.header) == 0;
            let same = text(&name.monitorDevicePath).eq_ignore_ascii_case(device_path);
            (ok && same).then(|| text(&name.monitorFriendlyDeviceName)).filter(|n| !n.is_empty())
        })
    }
}

/// Where the space for maximised windows ends, at the bottom.
pub fn work_bottom(handle: HMONITOR) -> Option<i32> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(handle, &mut info) }.as_bool().then_some(info.rcWork.bottom)
}

/// Sets where maximised windows go on the display that holds `r`. Explorer does
/// it by itself for docked bars, but not on the display of its hidden taskbar.
pub fn set_work_area(r: RECT) {
    let mut r = r;
    let area = Some(&mut r as *mut _ as *mut _);
    let _ = unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, area, SPIF_SENDCHANGE) };
}

/// The display the mouse is on.
pub fn under_cursor() -> Option<Monitor> {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    at(p)
}

pub fn at(p: POINT) -> Option<Monitor> {
    describe(unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY) })
}

/// How `[[monitor]]` rules refer to a display: its model, plus the connector
/// if there are two alike.
pub fn rule_id(device_path: &str, all: &[Monitor]) -> String {
    let part = |path: &str, n: usize| path.split('#').nth(n).unwrap_or_default().to_string();
    let model = part(device_path, 1);
    if all.iter().filter(|m| part(&m.device_path, 1) == model).count() > 1 {
        format!("{model}#{}", part(device_path, 2))
    } else {
        model
    }
}

fn describe(handle: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(handle, &mut info as *mut _ as *mut MONITORINFO) }.as_bool() {
        return None;
    }
    let mut dev = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
    let name = PCWSTR(info.szDevice.as_ptr());
    let device_path = if unsafe { EnumDisplayDevicesW(name, 0, &mut dev, EDD_GET_DEVICE_INTERFACE_NAME) }.as_bool() {
        let id = &dev.DeviceID;
        String::from_utf16_lossy(&id[..id.iter().position(|c| *c == 0).unwrap_or(id.len())])
    } else {
        String::new()
    };
    let (mut dx, mut dy) = (96, 96);
    let _ = unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
    Some(Monitor {
        handle,
        device_path,
        rect: info.monitorInfo.rcMonitor,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        scale: dx as f32 / 96.0,
    })
}
