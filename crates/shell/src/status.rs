//! Wi-Fi / Bluetooth / network state for the pill and control centre, plus brightness control.
//! A background thread listens for radio and network changes (no polling) and posts
//! WM_STATUS to the pill. Radio toggles also run off the UI thread.

use std::sync::Mutex;
use windows::Devices::Radios::*;
use windows::Foundation::TypedEventHandler;
use windows::Networking::Connectivity::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_STATUS: u32 = WM_APP + 11;

#[derive(Clone, Default)]
pub struct Status {
    pub wifi: Option<bool>, // None = no Wi-Fi radio
    pub bt: Option<bool>,
    pub ssid: String,       // connected Wi-Fi network
    pub bars: u8,           // 0..5
    pub online: bool,
    pub wired: bool,
}

static ST: Mutex<Option<Status>> = Mutex::new(None);
static RADIOS: Mutex<Vec<Radio>> = Mutex::new(vec![]);
static HWND_: Mutex<isize> = Mutex::new(0);

pub fn get() -> Status { ST.lock().unwrap().clone().unwrap_or_default() }

pub fn start(hwnd: HWND) {
    *HWND_.lock().unwrap() = hwnd.0 as isize;
    std::thread::spawn(|| {
        let _ = Radio::RequestAccessAsync().and_then(|a| a.get());
        if let Ok(list) = Radio::GetRadiosAsync().and_then(|a| a.get()) {
            let mut v = RADIOS.lock().unwrap();
            for r in list {
                let _ = r.StateChanged(&TypedEventHandler::new(|_, _| { update(); Ok(()) }));
                v.push(r);
            }
        }
        let _ = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(|_| { update(); Ok(()) }));
        update();
        loop { std::thread::park(); }
    });
}

fn update() {
    let mut s = Status::default();
    for r in RADIOS.lock().unwrap().iter() {
        let on = r.State().map(|x| x == RadioState::On).unwrap_or(false);
        match r.Kind() { Ok(RadioKind::WiFi) => s.wifi = Some(on), Ok(RadioKind::Bluetooth) => s.bt = Some(on), _ => {} }
    }
    if let Ok(p) = NetworkInformation::GetInternetConnectionProfile() {
        s.online = p.GetNetworkConnectivityLevel().map(|l| l == NetworkConnectivityLevel::InternetAccess).unwrap_or(false);
        if p.IsWlanConnectionProfile().unwrap_or(false) {
            s.ssid = p.WlanConnectionProfileDetails().and_then(|d| d.GetConnectedSsid()).map(|h| h.to_string()).unwrap_or_default();
            s.bars = p.GetSignalBars().and_then(|b| b.Value()).unwrap_or(0);
        } else if !p.IsWwanConnectionProfile().unwrap_or(false) {
            s.wired = true;
        }
    }
    *ST.lock().unwrap() = Some(s);
    unsafe { let _ = PostMessageW(HWND(*HWND_.lock().unwrap() as _), WM_STATUS, WPARAM(0), LPARAM(0)); }
}

/// Turn the Wi-Fi or Bluetooth radio on/off.
pub fn toggle(kind: RadioKind) {
    std::thread::spawn(move || {
        let r = RADIOS.lock().unwrap().iter().find(|r| r.Kind().ok() == Some(kind)).cloned();
        if let Some(r) = r {
            let on = r.State().map(|x| x == RadioState::On).unwrap_or(false);
            let _ = r.SetStateAsync(if on { RadioState::Off } else { RadioState::On }).and_then(|a| a.get());
        }
        update();
    });
}

// ---- brightness: the active power plan's display brightness (applies immediately on laptops) ----
const VIDEO_SUBGROUP: windows::core::GUID = windows::core::GUID::from_u128(0x7516b95f_f776_4464_8c53_06167f40cc99);
const VIDEO_BRIGHTNESS: windows::core::GUID = windows::core::GUID::from_u128(0xaded5e82_b909_4619_9949_f5d71dac0bcb);

pub fn set_brightness(pc: u32) {
    use windows::Win32::System::Power::*;
    use windows::Win32::System::Registry::HKEY;
    unsafe {
        let mut g: *mut windows::core::GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(HKEY::default(), &mut g).is_err() || g.is_null() { return; }
        let _ = PowerWriteACValueIndex(HKEY::default(), g, Some(&VIDEO_SUBGROUP), Some(&VIDEO_BRIGHTNESS), pc);
        let _ = PowerWriteDCValueIndex(HKEY::default(), g, Some(&VIDEO_SUBGROUP), Some(&VIDEO_BRIGHTNESS), pc);
        let _ = PowerSetActiveScheme(HKEY::default(), Some(g));
        let _ = windows::Win32::Foundation::LocalFree(HLOCAL(g as _));
    }
}
