//! Windows notifications (the toasts in Notification Centre), read with UserNotificationListener.
//! That needs package identity: dotshell is registered as a signed sparse package (see
//! package/AppxManifest.xml) and dotshell.exe.manifest ties the exe to it.
//! A background thread listens for changes and posts WM_NOTIFY_CHANGED to the notch.
//! If the change event isn't available, it re-reads every 10 s instead.

use std::sync::Mutex;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::*;
use windows::UI::Notifications::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_NOTIFY_CHANGED: u32 = WM_APP + 12;

#[derive(Clone)]
#[allow(dead_code)] // id: for removing a single notification later
pub struct Note { pub id: u32, pub app: String, pub title: String, pub body: String, pub time: i64 }

static LIST: Mutex<Vec<Note>> = Mutex::new(vec![]);
static STATE: Mutex<(isize, Option<UserNotificationListener>, String)> = Mutex::new((0, None, String::new()));

/// Newest first.
pub fn list() -> Vec<Note> { LIST.lock().unwrap().clone() }
/// Why notifications aren't available, if they aren't.
pub fn problem() -> String { STATE.lock().unwrap().2.clone() }

fn log(s: &str) {
    STATE.lock().unwrap().2 = s.to_string();
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("dotshell-notify.txt")) { let _ = writeln!(f, "{s}"); }
}

pub fn start(hwnd: HWND) {
    STATE.lock().unwrap().0 = hwnd.0 as isize;
    std::thread::spawn(|| {
        let l = match UserNotificationListener::Current() { Ok(l) => l, Err(e) => { log(&format!("no listener (package identity missing?): {e}")); return; } };
        match l.RequestAccessAsync().and_then(|a| a.get()) {
            Ok(s) if s == UserNotificationListenerAccessStatus::Allowed => {}
            Ok(s) => { log(&format!("access not allowed: {}", s.0)); post(); return; }
            Err(e) => { log(&format!("access request failed: {e}")); post(); return; }
        }
        STATE.lock().unwrap().1 = Some(l.clone());
        STATE.lock().unwrap().2.clear();
        reload();
        let evented = l.NotificationChanged(&TypedEventHandler::new(|_, _| { reload(); Ok(()) })).is_ok();
        if evented { loop { std::thread::park(); } }
        log("change event unavailable; re-reading every 10 s");
        loop { std::thread::sleep(std::time::Duration::from_secs(10)); reload(); }
    });
}

fn post() { unsafe { let _ = PostMessageW(HWND(STATE.lock().unwrap().0 as _), WM_NOTIFY_CHANGED, WPARAM(0), LPARAM(0)); } }

fn reload() {
    let Some(l) = STATE.lock().unwrap().1.clone() else { return };
    let mut v = vec![];
    if let Ok(list) = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.get()) {
        for n in list {
            let app = n.AppInfo().and_then(|a| a.DisplayInfo()).and_then(|d| d.DisplayName()).map(|h| h.to_string()).unwrap_or_default();
            let texts: Vec<String> = n.Notification().and_then(|x| x.Visual())
                .and_then(|v| v.GetBinding(&KnownNotificationBindings::ToastGeneric()?))
                .and_then(|b| b.GetTextElements())
                .map(|t| t.into_iter().filter_map(|e| e.Text().ok().map(|h| h.to_string())).collect()).unwrap_or_default();
            v.push(Note {
                id: n.Id().unwrap_or(0),
                app,
                title: texts.first().cloned().unwrap_or_default(),
                body: texts.get(1..).map(|r| r.join(" ")).unwrap_or_default(),
                time: n.CreationTime().map(|t| t.UniversalTime).unwrap_or(0),
            });
        }
    }
    v.sort_by(|a, b| b.time.cmp(&a.time));
    *LIST.lock().unwrap() = v;
    post();
}

/// Remove every notification from Notification Centre (the notch's Clear).
pub fn clear_all() {
    std::thread::spawn(|| {
        if let Some(l) = STATE.lock().unwrap().1.clone() { let _ = l.ClearNotifications(); }
        reload();
    });
}
