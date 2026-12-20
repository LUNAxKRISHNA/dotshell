//! Now playing, from Windows' media sessions (the same source as Windows' own media flyout).
//! Chrome/Edge (YouTube etc.), Spotify and most players publish a session. A background
//! thread listens for session, track and play-state changes and posts WM_MEDIA to the
//! notch: nothing is polled.

use std::sync::Mutex;
use windows::Foundation::{EventRegistrationToken, TypedEventHandler};
use windows::Media::Control::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_MEDIA: u32 = WM_APP + 8;

#[derive(Clone, Default)]
pub struct Info {
    pub title: String,
    pub artist: String,
    pub app: String,
    pub playing: bool,
    pub present: bool,
    pub pos: f64, // seconds at `stamp`
    pub dur: f64,
    pub stamp: i64, // FILETIME (100 ns) of `pos`
}

struct State {
    hwnd: isize,
    mgr: Option<GlobalSystemMediaTransportControlsSessionManager>,
    subs: Vec<(GlobalSystemMediaTransportControlsSession, EventRegistrationToken, EventRegistrationToken)>,
    cur: Option<GlobalSystemMediaTransportControlsSession>,
}

static STATE: Mutex<State> = Mutex::new(State { hwnd: 0, mgr: None, subs: vec![], cur: None });
static INFO: Mutex<Option<Info>> = Mutex::new(None);

pub fn info() -> Info { INFO.lock().unwrap().clone().unwrap_or_default() }

pub fn now_ft() -> i64 {
    let f = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64
}

pub fn start(hwnd: HWND) {
    STATE.lock().unwrap().hwnd = hwnd.0 as isize;
    std::thread::spawn(|| {
        let ok = (|| -> windows::core::Result<()> {
            let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
            mgr.SessionsChanged(&TypedEventHandler::new(|_, _| { resubscribe(); Ok(()) }))?;
            mgr.CurrentSessionChanged(&TypedEventHandler::new(|_, _| { refresh(); Ok(()) }))?;
            STATE.lock().unwrap().mgr = Some(mgr);
            resubscribe();
            Ok(())
        })();
        if ok.is_ok() { loop { std::thread::park(); } } // keep the subscriptions' apartment alive
    });
}

/// Listen to every session's track and play-state changes.
fn resubscribe() {
    {
        let mut st = STATE.lock().unwrap();
        for (s, a, b) in st.subs.drain(..) { let _ = s.RemovePlaybackInfoChanged(a); let _ = s.RemoveMediaPropertiesChanged(b); }
        let Some(mgr) = st.mgr.clone() else { return };
        if let Ok(list) = mgr.GetSessions() {
            for s in list {
                let a = s.PlaybackInfoChanged(&TypedEventHandler::new(|_, _| { refresh(); Ok(()) }));
                let b = s.MediaPropertiesChanged(&TypedEventHandler::new(|_, _| { refresh(); Ok(()) }));
                if let (Ok(a), Ok(b)) = (a, b) { st.subs.push((s, a, b)); }
            }
        }
    }
    refresh();
}

fn playing(s: &GlobalSystemMediaTransportControlsSession) -> bool {
    s.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()).map(|p| p == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing).unwrap_or(false)
}

/// Pick a playing session (else Windows' current one) and publish its details.
fn refresh() {
    let (mgr, hwnd) = { let st = STATE.lock().unwrap(); (st.mgr.clone(), st.hwnd) };
    let Some(mgr) = mgr else { return };
    let sessions: Vec<_> = mgr.GetSessions().map(|l| l.into_iter().collect()).unwrap_or_default();
    let cur = sessions.iter().find(|s| playing(s)).cloned().or_else(|| mgr.GetCurrentSession().ok());
    let info = cur.as_ref().map(|s| {
        let mut i = Info { present: true, playing: playing(s), ..Default::default() };
        if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|a| a.get()) {
            i.title = p.Title().map(|h| h.to_string()).unwrap_or_default();
            i.artist = p.Artist().map(|h| h.to_string()).unwrap_or_default();
        }
        i.app = pretty_app(&s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default());
        if let Ok(t) = s.GetTimelineProperties() {
            i.pos = t.Position().map(|d| d.Duration as f64 / 1e7).unwrap_or(0.0);
            i.dur = t.EndTime().map(|d| d.Duration as f64 / 1e7).unwrap_or(0.0);
            i.stamp = t.LastUpdatedTime().map(|d| d.UniversalTime).unwrap_or(0);
        }
        i
    });
    STATE.lock().unwrap().cur = cur;
    *INFO.lock().unwrap() = info;
    unsafe { let _ = PostMessageW(HWND(hwnd as _), WM_MEDIA, WPARAM(0), LPARAM(0)); }
}

/// "chrome.exe" → "Chrome", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify" → "Spotify".
fn pretty_app(id: &str) -> String {
    let s = id.rsplit('!').next().unwrap_or(id);
    let s = s.rsplit('\\').next().unwrap_or(s);
    let s = s.trim_end_matches(".exe").trim_end_matches(".EXE");
    let s = match s.to_ascii_lowercase().as_str() { "msedge" => "Edge", "chrome" => "Chrome", "firefox" => "Firefox", _ => s };
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

#[derive(Clone, Copy)]
pub enum Cmd { Prev, Toggle, Next }

/// Send a transport command; runs off the UI thread.
pub fn cmd(c: Cmd) {
    let Some(s) = STATE.lock().unwrap().cur.clone() else { return };
    std::thread::spawn(move || {
        let r = match c { Cmd::Prev => s.TrySkipPreviousAsync(), Cmd::Toggle => s.TryTogglePlayPauseAsync(), Cmd::Next => s.TrySkipNextAsync() };
        if let Ok(op) = r { let _ = op.get(); }
    });
}
