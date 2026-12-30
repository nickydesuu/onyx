//! What the PC is connected through, and the Wi-Fi networks around. Read on its
//! own thread, since Windows can take a while to answer.

use std::sync::{
    mpsc::{channel, Sender},
    Mutex,
};
use windows::{
    core::{GUID, PCWSTR},
    Networking::{
        Connectivity::{
            ConnectionProfile, NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler,
        },
        HostNameType,
    },
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, WPARAM},
        NetworkManagement::WiFi::*,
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

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Details {
    pub name: String,
    /// Bits per second; 0 if unknown.
    pub speed: u64,
    pub address: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WifiNetwork {
    pub name: String,
    /// Signal, 0 to 4.
    pub bars: u8,
    pub secure: bool,
    pub connected: bool,
    /// Name of the saved profile, needed to connect without asking anything.
    pub profile: Option<String>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct State {
    pub now: Network,
    pub details: Details,
    /// `None` if this PC has no Wi-Fi, or Windows does not let us look.
    pub wifi: Option<Vec<WifiNetwork>>,
}

static STATE: Mutex<State> =
    Mutex::new(State { now: Network::Offline, details: Details { name: String::new(), speed: 0, address: String::new() }, wifi: None });

pub fn current() -> Network {
    STATE.lock().map(|s| s.now).unwrap_or_default()
}

pub fn state() -> State {
    STATE.lock().map(|s| s.clone()).unwrap_or_default()
}

enum Ask {
    Refresh,
    /// Also reads the networks around; `true` starts a new search first.
    Wifi(bool),
    Connect(String),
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
            let handler = NetworkStatusChangedEventHandler::new(move |_| {
                let _ = notify.send(Ask::Refresh);
                Ok(())
            });
            let _ = NetworkInformation::NetworkStatusChanged(&handler);
            while let Ok(ask) = rx.recv() {
                let mut next = state();
                (next.now, next.details) = read();
                match ask {
                    Ask::Refresh => {}
                    Ask::Wifi(search) => next.wifi = Wlan::open().and_then(|w| w.networks(search)),
                    Ask::Connect(profile) => {
                        if let Some(w) = Wlan::open() {
                            w.connect(&profile);
                            next.wifi = w.networks(false);
                        }
                    }
                }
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

    /// Wi-Fi strength changes without an event.
    pub fn refresh(&self) {
        let _ = self.0.send(Ask::Refresh);
    }

    pub fn look_around(&self, search: bool) {
        let _ = self.0.send(Ask::Wifi(search));
    }

    /// Joins a network Windows already knows.
    pub fn connect(&self, profile: String) {
        let _ = self.0.send(Ask::Connect(profile));
    }
}

fn read() -> (Network, Details) {
    // Fails with a null profile when there is no connection.
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else { return Default::default() };
    if profile.GetNetworkConnectivityLevel().is_ok_and(|l| l == NetworkConnectivityLevel::None) {
        return Default::default();
    }
    let now = if profile.IsWlanConnectionProfile().unwrap_or(false) {
        Network::Wifi(profile.GetSignalBars().and_then(|b| b.Value()).unwrap_or(4).min(4))
    } else {
        Network::Wired
    };
    let details = Details {
        name: profile.ProfileName().map(|n| n.to_string()).unwrap_or_default(),
        speed: profile.NetworkAdapter().and_then(|a| a.InboundMaxBitsPerSecond()).unwrap_or(0),
        address: address(&profile).unwrap_or_default(),
    };
    (now, details)
}

/// Address of this PC inside the local network.
fn address(profile: &ConnectionProfile) -> Option<String> {
    let adapter = profile.NetworkAdapter().ok()?.NetworkAdapterId().ok()?;
    NetworkInformation::GetHostNames().ok()?.into_iter().find_map(|h| {
        let same = h.IPInformation().ok()?.NetworkAdapter().ok()?.NetworkAdapterId().ok()? == adapter;
        (same && h.Type().ok()? == HostNameType::Ipv4).then(|| h.CanonicalName().ok().map(|n| n.to_string()))?
    })
}

/// Every Wi-Fi interface. Some cards show up as two.
struct Wlan(HANDLE, Vec<GUID>);

impl Wlan {
    fn open() -> Option<Self> {
        unsafe {
            let (mut version, mut handle) = (0, HANDLE::default());
            if WlanOpenHandle(2, None, &mut version, &mut handle) != 0 {
                return None;
            }
            let mut wlan = Self(handle, Vec::new());
            let mut list = std::ptr::null_mut();
            if WlanEnumInterfaces(handle, None, &mut list) != 0 || list.is_null() {
                return None;
            }
            let count = (*list).dwNumberOfItems as usize;
            let items = std::slice::from_raw_parts((&raw const (*list).InterfaceInfo) as *const WLAN_INTERFACE_INFO, count);
            wlan.1 = items.iter().map(|i| i.InterfaceGuid).collect();
            WlanFreeMemory(list as *const _);
            (!wlan.1.is_empty()).then_some(wlan)
        }
    }

    /// Strongest first, with the connected one on top. `None` if Windows
    /// refuses, which it does when location is turned off.
    fn networks(&self, search: bool) -> Option<Vec<WifiNetwork>> {
        let mut found: Option<Vec<WifiNetwork>> = None;
        for card in &self.1 {
            unsafe {
                if search {
                    // Results arrive over the next seconds.
                    WlanScan(self.0, card, None, None, None);
                }
                let mut list = std::ptr::null_mut();
                if WlanGetAvailableNetworkList(self.0, card, 0, None, &mut list) != 0 || list.is_null() {
                    continue;
                }
                let count = (*list).dwNumberOfItems as usize;
                let items =
                    std::slice::from_raw_parts((&raw const (*list).Network) as *const WLAN_AVAILABLE_NETWORK, count);
                found.get_or_insert_default().extend(items.iter().filter_map(describe));
                WlanFreeMemory(list as *const _);
            }
        }
        found.map(tidy)
    }

    fn connect(&self, profile: &str) {
        let name: Vec<u16> = profile.encode_utf16().chain([0]).collect();
        let how = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(name.as_ptr()),
            dot11BssType: dot11_BSS_type_any,
            ..Default::default()
        };
        // The first interface that knows the network takes it.
        self.1.iter().any(|card| unsafe { WlanConnect(self.0, card, &how, None) } == 0);
    }
}

impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe { WlanCloseHandle(self.0, None) };
    }
}

fn describe(n: &WLAN_AVAILABLE_NETWORK) -> Option<WifiNetwork> {
    const CONNECTED: u32 = 1;
    const HAS_PROFILE: u32 = 2;
    let ssid = &n.dot11Ssid.ucSSID[..(n.dot11Ssid.uSSIDLength as usize).min(32)];
    let name = String::from_utf8_lossy(ssid).trim().to_string();
    // Hidden networks have no name to show.
    if name.is_empty() {
        return None;
    }
    let end = n.strProfileName.iter().position(|c| *c == 0).unwrap_or(n.strProfileName.len());
    let profile = String::from_utf16_lossy(&n.strProfileName[..end]);
    Some(WifiNetwork {
        name,
        bars: (n.wlanSignalQuality.min(100) as f32 / 25.0).round() as u8,
        secure: n.bSecurityEnabled.as_bool(),
        connected: n.dwFlags & CONNECTED != 0,
        profile: (n.dwFlags & HAS_PROFILE != 0 && !profile.is_empty()).then_some(profile),
    })
}

/// Windows lists a network once per profile and per kind of security.
fn tidy(mut list: Vec<WifiNetwork>) -> Vec<WifiNetwork> {
    list.sort_by_key(|n| (!n.connected, n.profile.is_none(), std::cmp::Reverse(n.bars), n.name.to_lowercase()));
    let mut seen = std::collections::HashSet::new();
    list.retain(|n| seen.insert(n.name.clone()));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only reads: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn reads_this_pc() {
        let (now, details) = read();
        println!("{now:?} name={} speed={} address={}", !details.name.is_empty(), details.speed, !details.address.is_empty());
        let wlan = Wlan::open();
        println!("interfaces: {:?}", wlan.as_ref().map(|w| w.1.len()));
        println!("networks: {:?}", wlan.and_then(|w| w.networks(false)).map(|n| n.len()));
        assert!(now == Network::Offline || !details.name.is_empty());
    }

    #[test]
    fn each_network_appears_once_and_known_ones_first() {
        let n = |name: &str, bars, connected, profile: Option<&str>| WifiNetwork {
            name: name.into(),
            bars,
            secure: true,
            connected,
            profile: profile.map(str::to_string),
        };
        let list = tidy(vec![n("Cafe", 4, false, None), n("Casa", 2, false, None), n("Casa", 2, true, Some("Casa")), n("Work", 1, false, Some("Work"))]);
        let names: Vec<&str> = list.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["Casa", "Work", "Cafe"]);
        assert!(list[0].connected && list[0].profile.is_some());
    }
}
