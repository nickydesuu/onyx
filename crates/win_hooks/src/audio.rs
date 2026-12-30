//! Volume of the default output device.

use std::cell::RefCell;
use windows::{
    core::{implement, Interface, Result, GUID, HRESULT, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, PROPERTYKEY, S_OK, WPARAM},
        Media::Audio::{
            eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole,
            Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl},
            AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
            IMMNotificationClient, ISimpleAudioVolume, DEVICE_STATE_ACTIVE, IMMNotificationClient_Impl, MMDeviceEnumerator,
            AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
        },
        System::Com::{
            CoCreateInstance, CoTaskMemFree, StructuredStorage::PropVariantToStringAlloc, CLSCTX_ALL, STGM_READ,
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
};

const PKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
    pid: 14,
};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Volume {
    /// 0 to 1, as shown by Windows.
    pub level: f32,
    pub muted: bool,
}

/// Sound of one program, which may play through several devices.
#[derive(Clone, PartialEq, Debug)]
pub struct AppVolume {
    /// Path of the program; empty for the sounds of Windows.
    pub exe: String,
    pub level: f32,
    pub muted: bool,
}

/// Somewhere the sound can come out.
#[derive(Clone, PartialEq, Debug)]
pub struct Output {
    pub name: String,
    pub current: bool,
    id: String,
}

/// Not documented, but the same since Windows 7 and what every program that
/// switches the output uses. Only the last method matters here; the others
/// keep its place in the table.
#[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows_core::IUnknown {
    unsafe fn mix_format(&self) -> HRESULT;
    unsafe fn device_format(&self) -> HRESULT;
    unsafe fn reset_device_format(&self) -> HRESULT;
    unsafe fn set_device_format(&self) -> HRESULT;
    unsafe fn processing_period(&self) -> HRESULT;
    unsafe fn set_processing_period(&self) -> HRESULT;
    unsafe fn share_mode(&self) -> HRESULT;
    unsafe fn set_share_mode(&self) -> HRESULT;
    unsafe fn property(&self) -> HRESULT;
    unsafe fn set_property(&self) -> HRESULT;
    unsafe fn set_default(&self, id: PCWSTR, role: ERole) -> HRESULT;
}

const POLICY_CONFIG: GUID = GUID::from_u128(0x870AF99C_171D_4F9E_AF0D_E63DF40C2BC9);

fn device_id(device: &IMMDevice) -> Result<String> {
    unsafe {
        let text = device.GetId()?;
        let id = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0 as *const _));
        Ok(id)
    }
}

fn device_name(device: &IMMDevice) -> Result<String> {
    unsafe {
        let value = device.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_FRIENDLY_NAME)?;
        let text = PropVariantToStringAlloc(&value)?;
        let name = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0 as *const _));
        Ok(name)
    }
}

/// Lives on one thread; Windows calls back on others, which only post messages.
pub struct Audio {
    devices: IMMDeviceEnumerator,
    watcher: IMMNotificationClient,
    callback: IAudioEndpointVolumeCallback,
    output: Option<IAudioEndpointVolume>,
    pub device: String,
    /// What `apps` found last, to change it without searching again.
    sessions: RefCell<Vec<(String, ISimpleAudioVolume)>>,
}

#[implement(IAudioEndpointVolumeCallback)]
struct OnVolume(isize, u32);

impl IAudioEndpointVolumeCallback_Impl for OnVolume_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        post(self.0, self.1, 0);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct OnDevice(isize, u32);

impl IMMNotificationClient_Impl for OnDevice_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            post(self.0, self.1, 1);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

fn post(hwnd: isize, message: u32, device_changed: usize) {
    let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), message, WPARAM(device_changed), LPARAM(0)) };
}

impl Audio {
    /// `message` arrives with wParam 1 when `reopen` has to be called.
    pub fn new(target: HWND, message: u32) -> Result<Self> {
        let hwnd = target.0 as isize;
        unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let watcher: IMMNotificationClient = OnDevice(hwnd, message).into();
            devices.RegisterEndpointNotificationCallback(&watcher)?;
            let mut audio = Self {
                devices,
                watcher,
                callback: OnVolume(hwnd, message).into(),
                output: None,
                device: String::new(),
                sessions: RefCell::default(),
            };
            audio.reopen();
            Ok(audio)
        }
    }

    /// Follows the default device. A PC without speakers is not an error.
    pub fn reopen(&mut self) {
        self.close();
        let open = || unsafe {
            let device = self.devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            volume.RegisterControlChangeNotify(&self.callback)?;
            Result::Ok((volume, device_name(&device)?))
        };
        if let Ok((volume, name)) = open() {
            self.output = Some(volume);
            self.device = name;
        }
    }

    fn close(&mut self) {
        self.device.clear();
        if let Some(v) = self.output.take() {
            let _ = unsafe { v.UnregisterControlChangeNotify(&self.callback) };
        }
    }

    pub fn volume(&self) -> Option<Volume> {
        let v = self.output.as_ref()?;
        unsafe { Some(Volume { level: v.GetMasterVolumeLevelScalar().ok()?, muted: v.GetMute().ok()?.as_bool() }) }
    }

    pub fn set_level(&self, level: f32) {
        if let Some(v) = &self.output {
            let _ = unsafe { v.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null()) };
        }
    }

    fn default_id(&self, role: ERole) -> Option<String> {
        unsafe { self.devices.GetDefaultAudioEndpoint(eRender, role) }.and_then(|d| device_id(&d)).ok()
    }

    /// Every output that is connected, by name.
    pub fn outputs(&self) -> Vec<Output> {
        let now = self.default_id(eConsole);
        let mut list = Vec::new();
        unsafe {
            if let Ok(devices) = self.devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
                for d in (0..devices.GetCount().unwrap_or(0)).filter_map(|i| devices.Item(i).ok()) {
                    if let (Ok(id), Ok(name)) = (device_id(&d), device_name(&d)) {
                        list.push(Output { name, current: now.as_ref() == Some(&id), id });
                    }
                }
            }
        }
        list.sort_by_key(|o| o.name.to_lowercase());
        list
    }

    /// Calls keep their own output, unless they were using the same one.
    pub fn set_output(&self, output: &Output) -> Result<()> {
        let together = self.default_id(eCommunications) == self.default_id(eConsole);
        let id: Vec<u16> = output.id.encode_utf16().chain([0]).collect();
        unsafe {
            let policy: IPolicyConfig = CoCreateInstance(&POLICY_CONFIG, None, CLSCTX_ALL)?;
            for role in [eConsole, eMultimedia].into_iter().chain(together.then_some(eCommunications)) {
                policy.set_default(PCWSTR(id.as_ptr()), role).ok()?;
            }
        }
        Ok(())
    }

    /// Programs with sound on any device: with a mixer such as a GoXLR, each
    /// one can use its own.
    pub fn apps(&self) -> Vec<AppVolume> {
        let mut found = Vec::new();
        let mut list: Vec<AppVolume> = Vec::new();
        let mut read = |device: IMMDevice| unsafe {
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            for i in 0..sessions.GetCount()? {
                let Ok(session) = sessions.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
                if session.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
                    continue;
                }
                let exe = if session.IsSystemSoundsSession() == S_OK {
                    String::new()
                } else {
                    match session.GetProcessId().ok().and_then(crate::apps::exe_path) {
                        Some(exe) => exe,
                        None => continue,
                    }
                };
                let volume: ISimpleAudioVolume = session.cast()?;
                let (level, muted) = (volume.GetMasterVolume()?, volume.GetMute()?.as_bool());
                match list.iter_mut().find(|a| a.exe == exe) {
                    // Shows the loudest, and as muted only if all of it is.
                    Some(a) => {
                        a.level = a.level.max(level);
                        a.muted &= muted;
                    }
                    None => list.push(AppVolume { exe: exe.clone(), level, muted }),
                }
                found.push((exe, volume));
            }
            Result::Ok(())
        };
        unsafe {
            if let Ok(devices) = self.devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
                for i in 0..devices.GetCount().unwrap_or(0) {
                    if let Ok(d) = devices.Item(i) {
                        let _ = read(d);
                    }
                }
            }
        }
        self.sessions.replace(found);
        // Windows last, the rest in an order that does not jump around.
        list.sort_by_key(|a| (a.exe.is_empty(), a.exe.rsplit('\\').next().unwrap_or_default().to_lowercase()));
        list
    }

    pub fn set_app(&self, app: &AppVolume) {
        for (_, v) in self.sessions.borrow().iter().filter(|(exe, _)| *exe == app.exe) {
            unsafe {
                let _ = v.SetMasterVolume(app.level.clamp(0.0, 1.0), std::ptr::null());
                let _ = v.SetMute(app.muted, std::ptr::null());
            }
        }
    }

    pub fn set_muted(&self, muted: bool) {
        if let Some(v) = &self.output {
            let _ = unsafe { v.SetMute(muted, std::ptr::null()) };
        }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.close();
        let _ = unsafe { self.devices.UnregisterEndpointNotificationCallback(&self.watcher) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

    /// Needs a PC with sound. Chooses the output already in use, so nothing
    /// changes.
    #[test]
    #[ignore]
    fn lists_and_chooses_outputs() {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap() };
        let audio = Audio::new(HWND::default(), 0).unwrap();
        let list = audio.outputs();
        let now: Vec<_> = list.iter().filter(|o| o.current).collect();
        assert_eq!(now.len(), 1);
        assert_eq!(now[0].name, audio.device);
        let calls = audio.default_id(eCommunications);
        audio.set_output(now[0]).unwrap();
        assert_eq!(audio.outputs(), list);
        assert_eq!(audio.default_id(eCommunications), calls);
        println!("{} outputs", list.len());
    }
}
