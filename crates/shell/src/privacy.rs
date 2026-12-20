//! Camera / microphone in use.
//! Camera: Media Foundation's sensor activity monitor (reports which processes stream a camera).
//! Microphone: active audio capture sessions on any input device.
//! Both are callbacks that wake one background thread; it posts WM_PRIVACY with a bitmask
//! (1 = camera, 2 = microphone) when the state changes. Nothing is polled.

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_PRIVACY: u32 = WM_APP + 10;
pub const CAM: usize = 1;
pub const MIC: usize = 2;

static USERS: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));
static KICK: AtomicIsize = AtomicIsize::new(0);
static CAM_PID: AtomicU32 = AtomicU32::new(0);

/// Names of the apps using the camera and the microphone right now.
pub fn users() -> (String, String) { USERS.lock().unwrap().clone() }

fn kick() { unsafe { let _ = SetEvent(HANDLE(KICK.load(Ordering::Relaxed) as _)); } }

#[implement(IMFSensorActivitiesReportCallback)]
struct CamCb;
impl IMFSensorActivitiesReportCallback_Impl for CamCb_Impl {
    fn OnActivitiesReport(&self, r: Option<&IMFSensorActivitiesReport>) -> Result<()> {
        let mut pid = 0;
        if let Some(r) = r { unsafe {
            for i in 0..r.GetCount().unwrap_or(0) {
                let Ok(a) = r.GetActivityReport(i) else { continue };
                for j in 0..a.GetProcessCount().unwrap_or(0) {
                    if let Ok(p) = a.GetProcessActivity(j) {
                        if p.GetStreamingState().map(|b| b.as_bool()).unwrap_or(false) { pid = p.GetProcessId().unwrap_or(1).max(1); }
                    }
                }
            }
        } }
        CAM_PID.store(pid, Ordering::Relaxed);
        kick();
        Ok(())
    }
}

#[implement(IAudioSessionNotification)]
struct NewSession;
impl IAudioSessionNotification_Impl for NewSession_Impl {
    fn OnSessionCreated(&self, _: Option<&IAudioSessionControl>) -> Result<()> { kick(); Ok(()) }
}

#[implement(IAudioSessionEvents)]
struct SessionEv;
impl IAudioSessionEvents_Impl for SessionEv_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> { kick(); Ok(()) }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> { kick(); Ok(()) }
}

pub fn start(hwnd: HWND) {
    let h = hwnd.0 as isize;
    std::thread::spawn(move || unsafe {
        // Audio session notifications only arrive on an MTA thread.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(ev) = CreateEventW(None, false, true, None) else { return };
        KICK.store(ev.0 as isize, Ordering::Relaxed);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_LITE);
        let cam_cb: IMFSensorActivitiesReportCallback = CamCb.into();
        let monitor = MFCreateSensorActivityMonitor(&cam_cb).ok();
        if let Some(m) = &monitor { let _ = m.Start(); }

        let en: Option<IMMDeviceEnumerator> = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok();
        let new_cb: IAudioSessionNotification = NewSession.into();
        let mut mgrs: Vec<IAudioSessionManager2> = vec![];
        let mut watched: Vec<(IAudioSessionControl, IAudioSessionEvents)> = vec![];
        let mut last = usize::MAX;
        let mut n_dev = usize::MAX;
        loop {
            // (Re)attach to every input device when the device list changes.
            if let Some(en) = &en {
                let devs = en.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE).ok();
                let n = devs.as_ref().and_then(|d| d.GetCount().ok()).unwrap_or(0) as usize;
                if n != n_dev {
                    n_dev = n;
                    for m in mgrs.drain(..) { let _ = m.UnregisterSessionNotification(&new_cb); }
                    if let Some(d) = devs { for i in 0..n as u32 {
                        if let Ok(m) = d.Item(i).and_then(|dev| dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)) {
                            let _ = m.RegisterSessionNotification(&new_cb);
                            mgrs.push(m);
                        }
                    } }
                }
            }
            // Watch every capture session; the mic is in use while one is active.
            for (s, e) in watched.drain(..) { let _ = s.UnregisterAudioSessionNotification(&e); }
            let me = GetCurrentProcessId();
            let mut mic_pid = 0;
            for m in &mgrs {
                let Ok(list) = m.GetSessionEnumerator() else { continue };
                for i in 0..list.GetCount().unwrap_or(0) {
                    let Ok(s) = list.GetSession(i) else { continue };
                    let e: IAudioSessionEvents = SessionEv.into();
                    let _ = s.RegisterAudioSessionNotification(&e);
                    if s.GetState().map(|st| st == AudioSessionStateActive).unwrap_or(false) {
                        let pid = s.cast::<IAudioSessionControl2>().and_then(|c| c.GetProcessId()).unwrap_or(0);
                        if pid != me { mic_pid = pid.max(1); }
                    }
                    watched.push((s, e));
                }
            }
            let cam_pid = CAM_PID.load(Ordering::Relaxed);
            let mask = if cam_pid != 0 { CAM } else { 0 } | if mic_pid != 0 { MIC } else { 0 };
            *USERS.lock().unwrap() = (name(cam_pid), name(mic_pid));
            if mask != last { last = mask; let _ = PostMessageW(HWND(h as _), WM_PRIVACY, WPARAM(mask), LPARAM(0)); }
            WaitForSingleObject(ev, INFINITE);
        }
    });
}

/// Process id → "Zoom", "Chrome", ...
fn name(pid: u32) -> String {
    if pid <= 1 { return String::new(); }
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 512]; let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok { return String::new(); }
        let p = String::from_utf16_lossy(&buf[..len as usize]);
        let s = p.rsplit('\\').next().unwrap_or(&p).trim_end_matches(".exe").trim_end_matches(".EXE").to_string();
        match s.to_ascii_lowercase().as_str() { "msedge" => "Edge".into(), "chrome" => "Chrome".into(), "windowscamera" => "Camera".into(), _ => s }
    }
}
