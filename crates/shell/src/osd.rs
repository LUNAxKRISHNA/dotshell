//! Volume and brightness change notifications, posted to the notch window.
//! Volume: Windows' audio endpoint callback (runs on an audio thread; we only post a message).
//! Brightness: the power-setting notification Windows sends when display brightness changes.

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_VOLUME: u32 = WM_APP + 7; // wparam: volume * 1000, lparam: muted

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeCb(isize);

impl IAudioEndpointVolumeCallback_Impl for VolumeCb_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        unsafe {
            let d = &*data;
            let _ = PostMessageW(HWND(self.0 as _), WM_VOLUME, WPARAM((d.fMasterVolume * 1000.0).round() as usize), LPARAM(d.bMuted.0 as isize));
        }
        Ok(())
    }
}

pub const WM_AUDIODEV: u32 = WM_APP + 9; // the default output device changed

#[implement(IMMNotificationClient)]
struct DeviceCb(isize);

impl IMMNotificationClient_Impl for DeviceCb_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> { Ok(()) }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eMultimedia { unsafe { let _ = PostMessageW(HWND(self.0 as _), WM_AUDIODEV, WPARAM(0), LPARAM(0)); } }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY) -> Result<()> { Ok(()) }
}

/// Keeps the registrations alive.
pub struct Listeners {
    hwnd: isize,
    en: Option<(IMMDeviceEnumerator, IMMNotificationClient)>,
    vol: Option<(IAudioEndpointVolume, IAudioEndpointVolumeCallback)>,
    meter: Option<IAudioMeterInformation>,
}

impl Listeners {
    /// (Re)attach to the current default output device.
    pub unsafe fn bind(&mut self) {
        if let Some((v, cb)) = self.vol.take() { let _ = v.UnregisterControlChangeNotify(&cb); }
        self.meter = None;
        let Some((en, _)) = &self.en else { return };
        let Ok(dev) = en.GetDefaultAudioEndpoint(eRender, eMultimedia) else { return };
        self.vol = (|| -> Result<_> {
            let v: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
            let cb: IAudioEndpointVolumeCallback = VolumeCb(self.hwnd).into();
            v.RegisterControlChangeNotify(&cb)?;
            Ok((v, cb))
        })().ok();
        self.meter = dev.Activate(CLSCTX_ALL, None).ok();
    }
    pub unsafe fn volume(&self) -> (f32, bool) {
        self.vol.as_ref().map(|(v, _)| (v.GetMasterVolumeLevelScalar().unwrap_or(0.0), v.GetMute().map(|b| b.as_bool()).unwrap_or(false))).unwrap_or((0.0, false))
    }
    pub unsafe fn set_volume(&self, f: f32) { if let Some((v, _)) = &self.vol { let _ = v.SetMute(false, std::ptr::null()); let _ = v.SetMasterVolumeLevelScalar(f, std::ptr::null()); } }
    pub unsafe fn toggle_mute(&self) { if let Some((v, _)) = &self.vol { let m = v.GetMute().map(|b| b.as_bool()).unwrap_or(false); let _ = v.SetMute(!m, std::ptr::null()); } }
    /// Current output peak level, 0..1.
    pub unsafe fn peak(&self) -> f32 { self.meter.as_ref().and_then(|m| m.GetPeakValue().ok()).unwrap_or(0.0) }
}

// {8ffee2c6-2d01-46be-adb9-398addc5b4ff}
const GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS: GUID = GUID::from_u128(0x8ffee2c6_2d01_46be_adb9_398addc5b4ff);

pub unsafe fn listen(hwnd: HWND) -> Listeners {
    let en = (|| -> Result<_> {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let cb: IMMNotificationClient = DeviceCb(hwnd.0 as isize).into();
        en.RegisterEndpointNotificationCallback(&cb)?;
        Ok((en, cb))
    })().ok();
    let mut l = Listeners { hwnd: hwnd.0 as isize, en, vol: None, meter: None };
    l.bind();
    let _ = RegisterPowerSettingNotification(HANDLE(hwnd.0), &GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS, DEVICE_NOTIFY_WINDOW_HANDLE);
    l
}

/// Turn WM_POWERBROADCAST into a brightness percent, if that's what it is.
pub unsafe fn brightness_from(wp: WPARAM, lp: LPARAM) -> Option<u32> {
    if wp.0 as u32 != PBT_POWERSETTINGCHANGE { return None; }
    let s = &*(lp.0 as *const POWERBROADCAST_SETTING);
    if s.PowerSetting != GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS || s.DataLength < 4 { return None; }
    Some(std::ptr::read_unaligned(s.Data.as_ptr() as *const u32))
}
