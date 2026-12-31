//! Brightness of each display. External ones are asked through their cable,
//! which takes a while, so it all happens on its own thread.

use std::sync::{
    mpsc::{channel, Sender},
    Mutex,
};
use windows::{
    core::{w, Result},
    Win32::{
        Devices::Display::{
            DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
            GetPhysicalMonitorsFromHMONITOR, SetMonitorBrightness, PHYSICAL_MONITOR,
        },
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM},
        Graphics::Gdi::HMONITOR,
        Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
        System::IO::DeviceIoControl,
        UI::WindowsAndMessaging::PostMessageW,
    },
};

/// 0 to 1 for each display that lets it change.
static LEVELS: Mutex<Vec<(isize, f32)>> = Mutex::new(Vec::new());

pub fn level(display: HMONITOR) -> Option<f32> {
    let id = display.0 as isize;
    LEVELS.lock().ok()?.iter().find(|l| l.0 == id).map(|l| l.1)
}

fn remember(id: isize, level: Option<f32>) {
    if let Ok(mut all) = LEVELS.lock() {
        all.retain(|l| l.0 != id);
        all.extend(level.map(|l| (id, l)));
    }
}

enum Ask {
    Read(isize),
    Set(isize, f32),
}

pub struct Control(Sender<Ask>);

impl Control {
    /// Posts `message` to `target` after each reading.
    pub fn new(target: HWND, message: u32) -> Self {
        let (tx, rx) = channel();
        let target = target.0 as isize;
        std::thread::spawn(move || {
            while let Ok(mut ask) = rx.recv() {
                // While a slider moves only the last place matters.
                while let (Ask::Set(..), Ok(next)) = (&ask, rx.try_recv()) {
                    ask = next;
                }
                match ask {
                    Ask::Read(id) => {
                        remember(id, Screen::open(id).and_then(|s| s.read()));
                        let _ = unsafe { PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(0), LPARAM(0)) };
                    }
                    Ask::Set(id, level) => {
                        if let Some(s) = Screen::open(id) {
                            s.set(level);
                        }
                    }
                }
            }
        });
        Self(tx)
    }

    pub fn refresh(&self, display: HMONITOR) {
        let _ = self.0.send(Ask::Read(display.0 as isize));
    }

    pub fn set(&self, display: HMONITOR, level: f32) {
        let (id, level) = (display.0 as isize, level.clamp(0.0, 1.0));
        remember(id, Some(level));
        let _ = self.0.send(Ask::Set(id, level));
    }
}

enum Screen {
    /// With its lowest and highest values.
    Cable(Vec<PHYSICAL_MONITOR>, u32, u32),
    /// The one built into a laptop.
    Laptop(HANDLE),
}

const LCD_QUERY: u32 = 0x23_0498;
const LCD_SET: u32 = 0x23_049C;

impl Screen {
    fn open(id: isize) -> Option<Self> {
        Self::cable(HMONITOR(id as *mut _)).or_else(|| Self::laptop().ok())
    }

    fn cable(display: HMONITOR) -> Option<Self> {
        unsafe {
            let mut n = 0;
            GetNumberOfPhysicalMonitorsFromHMONITOR(display, &mut n).ok()?;
            let mut list = vec![PHYSICAL_MONITOR::default(); n as usize];
            GetPhysicalMonitorsFromHMONITOR(display, &mut list).ok()?;
            let mut screen = Self::Cable(list, 0, 0);
            let Self::Cable(list, low, high) = &mut screen else { return None };
            let mut now = 0;
            let first = list.first()?.hPhysicalMonitor;
            (GetMonitorBrightness(first, low, &mut now, high) != 0 && *high > *low).then_some(screen)
        }
    }

    fn laptop() -> Result<Self> {
        const READ_WRITE: u32 = 0xC000_0000;
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        let h = unsafe {
            CreateFileW(w!(r"\\.\LCD"), READ_WRITE, share, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None)?
        };
        Ok(Self::Laptop(h))
    }

    fn read(&self) -> Option<f32> {
        unsafe {
            match self {
                Self::Cable(list, ..) => {
                    let (mut low, mut now, mut high) = (0, 0, 0);
                    let ok = GetMonitorBrightness(list.first()?.hPhysicalMonitor, &mut low, &mut now, &mut high) != 0;
                    (ok && high > low).then(|| (now.clamp(low, high) - low) as f32 / (high - low) as f32)
                }
                Self::Laptop(h) => {
                    // Policy, plugged in, on battery.
                    let (mut out, mut got) = ([0u8; 3], 0);
                    DeviceIoControl(*h, LCD_QUERY, None, 0, Some(out.as_mut_ptr() as *mut _), 3, Some(&mut got), None).ok()?;
                    let now = if out[0] == 2 { out[2] } else { out[1] };
                    (got == 3).then(|| now.min(100) as f32 / 100.0)
                }
            }
        }
    }

    fn set(&self, level: f32) {
        unsafe {
            match self {
                Self::Cable(list, low, high) => {
                    let value = low + ((high - low) as f32 * level).round() as u32;
                    if let Some(m) = list.first() {
                        SetMonitorBrightness(m.hPhysicalMonitor, value);
                    }
                }
                Self::Laptop(h) => {
                    let v = (level * 100.0).round() as u8;
                    let data = [3u8, v, v];
                    let _ = DeviceIoControl(*h, LCD_SET, Some(data.as_ptr() as *const _), 3, None, 0, None, None);
                }
            }
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        unsafe {
            match self {
                Self::Cable(list, ..) => {
                    let _ = DestroyPhysicalMonitors(list);
                }
                Self::Laptop(h) => {
                    let _ = CloseHandle(*h);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// Reads each display and sets the value it already has:
    /// `cargo test -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn reads_this_pc() {
        for m in crate::monitors::all() {
            let screen = super::Screen::open(m.handle.0 as isize);
            let level = screen.as_ref().and_then(|s| s.read());
            println!("primary={} level={level:?}", m.primary);
            if let (Some(s), Some(l)) = (screen, level) {
                s.set(l);
                assert_eq!(s.read(), Some(l));
            }
        }
    }
}
