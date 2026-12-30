//! Volume of the default output device.

use windows::{
    core::{implement, Result, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, PROPERTYKEY, WPARAM},
        Media::Audio::{
            eConsole, eRender, EDataFlow, ERole,
            Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl},
            IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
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

/// Lives on one thread; Windows calls back on others, which only post messages.
pub struct Audio {
    devices: IMMDeviceEnumerator,
    watcher: IMMNotificationClient,
    callback: IAudioEndpointVolumeCallback,
    output: Option<IAudioEndpointVolume>,
    pub device: String,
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
            let value = device.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_FRIENDLY_NAME)?;
            let text = PropVariantToStringAlloc(&value)?;
            let name = text.to_string().unwrap_or_default();
            CoTaskMemFree(Some(text.0 as *const _));
            Result::Ok((volume, name))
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
