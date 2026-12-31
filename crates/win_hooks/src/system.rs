//! How busy the PC is.

use std::time::Instant;
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::FILETIME,
        NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_ROW2},
        Storage::FileSystem::GetDiskFreeSpaceExW,
        System::{
            SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::GetSystemTimes,
        },
    },
};

/// The first three, from 0 to 1.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Load {
    pub cpu: f32,
    pub memory: f32,
    /// Used part of the disk that Windows is on.
    pub disk: f32,
    /// Bytes per second from and to the network.
    pub down: f32,
    pub up: f32,
}

/// The processor is measured between one reading and the next.
#[derive(Default)]
pub struct Meter {
    last: Option<(u64, u64)>,
    traffic: Option<(Instant, u64, u64)>,
}

impl Meter {
    pub fn read(&mut self) -> Load {
        let now = times();
        let cpu = match (self.last, now) {
            (Some(a), Some(b)) => busy(a, b),
            _ => 0.0,
        };
        self.last = now.or(self.last);
        let bytes = traffic().map(|(down, up)| (Instant::now(), down, up));
        let (down, up) = match (self.traffic, bytes) {
            (Some(a), Some(b)) => {
                let seconds = (b.0 - a.0).as_secs_f32().max(0.05);
                (b.1.saturating_sub(a.1) as f32 / seconds, b.2.saturating_sub(a.2) as f32 / seconds)
            }
            _ => (0.0, 0.0),
        };
        self.traffic = bytes;
        Load { cpu, memory: memory().unwrap_or(0.0), disk: disk().unwrap_or(0.0), down, up }
    }
}

/// Time doing nothing, and in total.
fn times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()? };
    let n = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    // The kernel's includes the idle time.
    Some((n(idle), n(kernel) + n(user)))
}

fn busy(a: (u64, u64), b: (u64, u64)) -> f32 {
    let (idle, total) = (b.0.saturating_sub(a.0), b.1.saturating_sub(a.1));
    if total == 0 { 0.0 } else { (1.0 - idle as f32 / total as f32).clamp(0.0, 1.0) }
}

/// Bytes received and sent by the real network cards since Windows started.
fn traffic() -> Option<(u64, u64)> {
    unsafe {
        let mut table = std::ptr::null_mut();
        GetIfTable2(&mut table).ok().ok()?;
        let n = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((&raw const (*table).Table) as *const MIB_IF_ROW2, n);
        // The first bit marks hardware; the rest repeat what goes through it.
        let real = rows.iter().filter(|r| r.InterfaceAndOperStatusFlags._bitfield & 1 != 0);
        let sum = real.fold((0u64, 0u64), |t, r| (t.0.wrapping_add(r.InOctets), t.1.wrapping_add(r.OutOctets)));
        FreeMibTable(table as *const _);
        Some(sum)
    }
}

/// Since Windows started.
pub fn minutes_on() -> u64 {
    unsafe { GetTickCount64() / 60_000 }
}

fn memory() -> Option<f32> {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m).ok()? };
    Some(m.dwMemoryLoad as f32 / 100.0)
}

fn disk() -> Option<f32> {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let (mut free, mut total) = (0, 0);
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(format!("{drive}\\")), None, Some(&mut total), Some(&mut free)).ok()? };
    (total > 0).then_some(1.0 - free as f32 / total as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_is_the_part_that_is_not_idle() {
        assert_eq!(busy((0, 0), (75, 100)), 0.25);
        assert_eq!(busy((10, 10), (10, 10)), 0.0);
        let mut m = Meter::default();
        assert_eq!(m.read().cpu, 0.0, "nothing to compare with yet");
        let l = m.read();
        assert!((0.01..=1.0).contains(&l.memory) && (0.0..=1.0).contains(&l.disk) && (0.0..=1.0).contains(&l.cpu));
    }
}
