//! Bluetooth switch and paired devices. Only runs if the user wants its icon.

use std::sync::{
    mpsc::{channel, Sender},
    Mutex,
};
use windows::{
    core::{Result, HSTRING},
    Devices::{
        Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice},
        Enumeration::DeviceInformation,
        Radios::{Radio, RadioKind, RadioState},
    },
    Foundation::TypedEventHandler,
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
        UI::WindowsAndMessaging::PostMessageW,
    },
};

#[derive(Clone, PartialEq, Debug)]
pub struct Device {
    pub name: String,
    pub connected: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct State {
    /// `None` if this PC has no Bluetooth.
    pub on: Option<bool>,
    /// Connected ones first.
    pub devices: Vec<Device>,
}

static STATE: Mutex<State> = Mutex::new(State { on: None, devices: Vec::new() });

pub fn state() -> State {
    STATE.lock().map(|s| s.clone()).unwrap_or_default()
}

enum Ask {
    Refresh,
    Turn(bool),
    Stop,
}

pub struct Monitor(Sender<Ask>);

impl Monitor {
    /// Posts `message` to `target` when `state` changes.
    pub fn new(target: HWND, message: u32) -> Self {
        let (tx, rx) = channel();
        let _ = tx.send(Ask::Refresh);
        let notify = tx.clone();
        let target = target.0 as isize;
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            // Tells when it is turned on or off somewhere else. Kept, since the
            // events stop when it goes away.
            let watched = radio().ok();
            if let Some(r) = &watched {
                let _ = r.StateChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = notify.send(Ask::Refresh);
                    Ok(())
                }));
            }
            while let Ok(ask) = rx.recv() {
                match ask {
                    Ask::Stop => break,
                    Ask::Refresh => {}
                    Ask::Turn(on) => {
                        let _ = turn(on);
                    }
                }
                let next = read();
                let changed = STATE.lock().is_ok_and(|mut s| {
                    let changed = *s != next;
                    *s = next;
                    changed
                });
                if changed {
                    let _ = unsafe { PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(0), LPARAM(0)) };
                }
            }
        });
        Self(tx)
    }

    /// Devices come and go without an event.
    pub fn refresh(&self) {
        let _ = self.0.send(Ask::Refresh);
    }

    pub fn turn(&self, on: bool) {
        let _ = self.0.send(Ask::Turn(on));
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.0.send(Ask::Stop);
    }
}

fn radio() -> Result<Radio> {
    let all = Radio::GetRadiosAsync()?.join()?;
    all.into_iter().find(|r| r.Kind() == Ok(RadioKind::Bluetooth)).ok_or_else(windows::core::Error::empty)
}

fn turn(on: bool) -> Result<()> {
    let _ = Radio::RequestAccessAsync()?.join()?;
    radio()?.SetStateAsync(if on { RadioState::On } else { RadioState::Off })?.join().map(|_| ())
}

fn read() -> State {
    let Ok(on) = radio().and_then(|r| r.State()).map(|s| s == RadioState::On) else { return State::default() };
    let mut devices: Vec<Device> = Vec::new();
    // Headphones and phones; then mice, pens and the like, of the newer kind.
    let classic = BluetoothDevice::GetDeviceSelectorFromPairingState(true)
        .map(|s| (s, BluetoothDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected)));
    let modern = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)
        .map(|s| (s, BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected)));
    for (paired, connected) in [classic, modern].into_iter().flatten() {
        let now: Vec<HSTRING> = connected.and_then(|s| find(&s)).unwrap_or_default().into_iter().map(|d| d.0).collect();
        for (id, name) in find(&paired).unwrap_or_default() {
            let connected = on && now.contains(&id);
            match devices.iter_mut().find(|d| d.name == name) {
                Some(d) => d.connected |= connected,
                None if !name.is_empty() => devices.push(Device { name, connected }),
                None => {}
            }
        }
    }
    devices.sort_by_key(|d| (!d.connected, d.name.to_lowercase()));
    State { on: Some(on), devices }
}

/// Identifier and name of each match.
fn find(selector: &HSTRING) -> Result<Vec<(HSTRING, String)>> {
    let list = DeviceInformation::FindAllAsyncAqsFilter(selector)?.join()?;
    Ok(list.into_iter().filter_map(|d| Some((d.Id().ok()?, d.Name().ok()?.to_string()))).collect())
}

#[cfg(test)]
mod tests {
    /// Prints how many this PC has: `cargo test -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn reads_this_pc() {
        let _ = unsafe { super::CoInitializeEx(None, super::COINIT_MULTITHREADED) };
        let s = super::read();
        println!("on: {:?}, paired: {}, connected: {}", s.on, s.devices.len(), s.devices.iter().filter(|d| d.connected).count());
        assert!(s.on.is_some() || s.devices.is_empty());
    }
}