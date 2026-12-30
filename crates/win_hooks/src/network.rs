//! What the PC is connected through. Read on its own thread, since Windows can
//! take a while to answer.

use std::sync::{
    mpsc::{channel, Sender},
    Mutex,
};
use windows::{
    Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
        UI::WindowsAndMessaging::PostMessageW,
    },
};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Network {
    #[default]
    Offline,
    Wired,
    /// Signal, 0 to 4.
    Wifi(u8),
}

static CURRENT: Mutex<Network> = Mutex::new(Network::Offline);

pub fn current() -> Network {
    CURRENT.lock().map(|n| *n).unwrap_or_default()
}

pub struct Monitor(Sender<()>);

impl Monitor {
    /// Posts `message` to `target` when `current` changes.
    pub fn new(target: HWND, message: u32) -> Self {
        let (tx, rx) = channel();
        let _ = tx.send(());
        let notify = tx.clone();
        let target = target.0 as isize;
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let handler = NetworkStatusChangedEventHandler::new(move |_| {
                let _ = notify.send(());
                Ok(())
            });
            let _ = NetworkInformation::NetworkStatusChanged(&handler);
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {}
                let now = read();
                let changed = CURRENT.lock().is_ok_and(|mut n| std::mem::replace(&mut *n, now) != now);
                if changed {
                    let _ = unsafe { PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(0), LPARAM(0)) };
                }
            }
        });
        Self(tx)
    }

    /// Wi-Fi strength changes without an event.
    pub fn refresh(&self) {
        let _ = self.0.send(());
    }
}

fn read() -> Network {
    // Fails with a null profile when there is no connection.
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else { return Network::Offline };
    if profile.GetNetworkConnectivityLevel().is_ok_and(|l| l == NetworkConnectivityLevel::None) {
        return Network::Offline;
    }
    if profile.IsWlanConnectionProfile().unwrap_or(false) {
        let bars = profile.GetSignalBars().and_then(|b| b.Value()).unwrap_or(4);
        Network::Wifi(bars.min(4))
    } else {
        Network::Wired
    }
}
