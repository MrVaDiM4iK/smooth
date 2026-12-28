//! Spotify desktop's own Add to Liked Songs button. All UI Automation stays
//! on a worker. There is no global keyboard shortcut, token or HTTP client.
use crate::{media::Track, util, wins};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Song {
    pub app: String,
    pub title: String,
    pub artist: String,
}

fn desktop(id: &str) -> bool {
    ["SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "Spotify.exe", "Spotify"].iter().any(|app| app.eq_ignore_ascii_case(id))
}

impl Song {
    pub fn from_track(t: &Track) -> Option<Self> {
        (desktop(&t.app) && !t.title.trim().is_empty() && !t.artist.trim().is_empty()).then(|| Self { app: t.app.clone(), title: t.title.clone(), artist: t.artist.clone() })
    }

    /// Check Windows again immediately before the single invoke, even if a
    /// minimized Spotify window still exposes the previous track's controls.
    fn current(&self) -> bool {
        let Ok(sessions) = Manager::RequestAsync().and_then(|a| a.join()).and_then(|m| m.GetSessions()) else { return false };
        let mut matches = sessions.into_iter().filter(|s| s.SourceAppUserModelId().is_ok_and(|id| id == self.app));
        let Some(session) = matches.next() else { return false };
        if matches.next().is_some() {
            return false;
        }
        let Ok(props) = session.TryGetMediaPropertiesAsync().and_then(|p| p.join()) else { return false };
        props.Title().is_ok_and(|v| v == self.title) && props.Artist().is_ok_and(|v| v == self.artist)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Unknown,
    Ready,
    Saving,
    Saved,
    /// The Spotify checkmark can also represent a different playlist.
    Playlist(isize, u32),
    Unavailable,
    Unconfirmed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Add,
    Saved,
    Playlist,
}

// A playlist button alone doesn't tell us whether this track is liked.
fn action(name: &str) -> Option<Action> {
    match name {
        "Add to Liked Songs" | "Save to Liked Songs" | "Dodaj do Polubionych utworów" | "Añadir a Canciones que te gustan" | "Agregar a Tus me gusta" => Some(Action::Add),
        "Remove from Liked Songs" | "Added to Liked Songs" | "Saved to Liked Songs" | "Usuń z Polubionych utworów" | "Quitar de Canciones que te gustan" | "Quitar de Tus me gusta" => {
            Some(Action::Saved)
        }
        "Add to playlist" | "Add to Playlist" | "Edit playlists" | "Add to other playlists" | "Dodaj do playlisty" | "Añadir a una lista" | "Agregar a playlist" => Some(Action::Playlist),
        _ => None,
    }
}

enum Control {
    Add(IUIAutomationInvokePattern),
    Saved,
    Playlist(isize, u32),
}

fn same_song(song: &Song, links: &[String]) -> bool {
    let Some((title, artists)) = links.split_first() else { return false };
    // Windows can report just the first artist or the complete list.
    title == &song.title && !artists.is_empty() && (artists[0] == song.artist || artists.join(", ") == song.artist)
}

fn control(u: &IUIAutomation, h: HWND, pid: u32, song: &Song) -> Option<Control> {
    unsafe {
        if wins::pid(h) != pid {
            return None;
        }
        let root = u.ElementFromHandle(h).ok()?;
        let named = |name: &str| u.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(name)).ok();
        let kind = |ty: UIA_CONTROLTYPE_ID| u.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(ty.0)).ok();
        let bars = ["Now playing bar", "Pasek Teraz odtwarzane", "Barra de reproducción"];
        let bar = bars.iter().find_map(|name| root.FindFirst(TreeScope_Descendants, &named(name)?).ok())?;
        if bar.CurrentProcessId().ok()? as u32 != pid || bar.CurrentControlType().ok()? != UIA_GroupControlTypeId {
            return None;
        }
        // Only the track group in the player footer. Never use an album card,
        // queue entry, playlist row or a button found by searching the whole app.
        let groups = bar.FindAll(TreeScope_Children, &kind(UIA_GroupControlTypeId)?).ok()?;
        for i in 0..groups.Length().ok()? {
            let group = groups.GetElement(i).ok()?;
            let name = group.CurrentName().ok()?.to_string();
            if !["Now playing:", "Teraz odtwarzane:", "Reproduciendo:", "En reproducción:"].iter().any(|s| name.starts_with(s)) {
                continue;
            }
            let links = group.FindAll(TreeScope_Descendants, &kind(UIA_HyperlinkControlTypeId)?).ok()?;
            let names = (0..links.Length().ok()?).map(|i| Some(links.GetElement(i).ok()?.CurrentName().ok()?.to_string())).collect::<Option<Vec<_>>>()?;
            if !same_song(song, &names) {
                return None;
            }
            let buttons = group.FindAll(TreeScope_Descendants, &kind(UIA_ButtonControlTypeId)?).ok()?;
            let mut found = None;
            for j in 0..buttons.Length().ok()? {
                let b = buttons.GetElement(j).ok()?;
                let Some(a) = action(&b.CurrentName().ok()?.to_string()) else { continue };
                if found.is_some() || b.CurrentProcessId().ok()? as u32 != pid || !b.CurrentIsEnabled().ok()?.as_bool() {
                    return None;
                }
                found = Some(match a {
                    Action::Add => Control::Add(b.GetCurrentPatternAs(UIA_InvokePatternId).ok()?),
                    Action::Saved => Control::Saved,
                    Action::Playlist => Control::Playlist(util::id(h), pid),
                });
            }
            return found;
        }
        None
    }
}

fn add(first: Option<Control>, read: impl Fn() -> Option<Control>, current: impl Fn() -> bool, at: Instant) -> Status {
    let Some(button) = first else { return Status::Unavailable };
    let invoke = match button {
        Control::Saved => return Status::Saved,
        Control::Playlist(window, pid) => return Status::Playlist(window, pid),
        Control::Add(invoke) => invoke,
    };
    if !current() || at.elapsed() > Duration::from_millis(2200) {
        return Status::Unavailable;
    }
    if unsafe { invoke.Invoke() }.is_err() {
        return Status::Unconfirmed;
    }
    // A change from an explicit Add to the playlist editor after our click
    // is different from finding that editor on an unrelated first inspection.
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(90));
        if matches!(read(), Some(Control::Saved | Control::Playlist(..))) {
            return Status::Saved;
        }
    }
    Status::Unconfirmed
}

// Chromium can suspend the accessibility tree while minimized. Only a user's
// actual save request may wake the window, and it must not take keyboard focus.
struct Wake(HWND, u32);
impl Drop for Wake {
    fn drop(&mut self) {
        unsafe {
            if wins::pid(self.0) == self.1 && GetForegroundWindow() != self.0 && !IsIconic(self.0).as_bool() {
                let _ = ShowWindowAsync(self.0, SW_SHOWMINNOACTIVE);
            }
        }
    }
}

fn client() -> Option<(HWND, u32)> {
    let mut after = None;
    let mut found = None;
    while let Ok(h) = unsafe { FindWindowExW(None, after, w!("Chrome_WidgetWin_1"), None) } {
        after = Some(h);
        if !unsafe { IsWindowVisible(h) }.as_bool() {
            continue;
        }
        let pid = wins::pid(h);
        if util::process_path(pid).is_some_and(|p| p.rsplit('\\').next().is_some_and(|s| s.eq_ignore_ascii_case("Spotify.exe"))) {
            if found.is_some() {
                return None;
            }
            found = Some((h, pid));
        }
    }
    found
}

/// A read on opening Home is passive. Only a click carries a timestamp.
pub fn check(song: &Song, clicked: Option<Instant>) -> Status {
    let fallback = if clicked.is_some() { Status::Unavailable } else { Status::Unknown };
    if !desktop(&song.app) {
        return fallback;
    }
    let Some((h, pid)) = client() else { return fallback };
    let Ok(u) = (unsafe { CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }) else { return fallback };
    let read = || control(&u, h, pid, song);
    let Some(at) = clicked else {
        return match read() {
            Some(Control::Saved) => Status::Saved,
            Some(Control::Add(_)) => Status::Ready,
            Some(Control::Playlist(window, pid)) => Status::Playlist(window, pid),
            _ => Status::Unknown,
        };
    };
    if at.elapsed() > Duration::from_millis(1200) || !song.current() || wins::pid(h) != pid {
        return fallback;
    }
    let _wake = if unsafe { IsIconic(h) }.as_bool() {
        if !unsafe { ShowWindowAsync(h, SW_SHOWNOACTIVATE) }.as_bool() {
            return fallback;
        }
        std::thread::sleep(Duration::from_millis(300));
        Some(Wake(h, pid))
    } else {
        None
    };
    let mut first = None;
    for _ in 0..5 {
        first = read();
        if first.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(90));
    }
    add(first, read, || song.current() && wins::pid(h) == pid, at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    fn song() -> Song {
        Song { app: "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".into(), title: "Night".into(), artist: "River".into() }
    }

    #[test]
    fn exact_desktop_song_and_explicit_liked_songs_button_only() {
        let mut s = song();
        assert!(desktop(&s.app) && desktop("Spotify.exe"));
        assert!(!desktop("SpotifyHelper.exe") && !desktop("Chrome"));
        let links = ["Night".into(), "River".into(), "Sea".into()];
        assert!(same_song(&s, &links));
        s.artist = "River, Sea".into();
        assert!(same_song(&s, &links));
        s.title = "Night (live)".into();
        assert!(!same_song(&s, &links));
        assert!(!same_song(&song(), &["Night".into(), "Someone else".into()]));
        assert!(!same_song(&song(), &[]));
        assert!(action("Add to Liked Songs") == Some(Action::Add));
        for name in ["Remove from Liked Songs", "Add to playlist", "Your Library", "Add to Liked Songs mix", "Save episode"] {
            assert!(action(name) != Some(Action::Add));
        }
    }

    #[implement(IUIAutomationInvokePattern)]
    struct Save(Arc<AtomicUsize>);
    #[allow(non_snake_case)]
    impl IUIAutomationInvokePattern_Impl for Save_Impl {
        fn Invoke(&self) -> Result<()> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }

    #[test]
    fn save_never_toggles_or_retries_and_requires_readback() {
        let calls = Arc::new(AtomicUsize::new(0));
        let button = || Some(Control::Add(Save(calls.clone()).into()));
        let now = Instant::now;
        assert_eq!(add(None, button, || true, now()), Status::Unavailable);
        assert_eq!(add(Some(Control::Saved), button, || true, now()), Status::Saved);
        assert_eq!(add(Some(Control::Playlist(42, 2)), button, || true, now()), Status::Playlist(42, 2));
        assert_eq!(add(button(), button, || false, now()), Status::Unavailable);
        assert_eq!(add(button(), button, || true, now() - Duration::from_secs(5)), Status::Unavailable);
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        assert_eq!(add(button(), || Some(Control::Saved), || true, now()), Status::Saved);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(add(button(), button, || true, now()), Status::Unconfirmed);
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    #[ignore = "read-only desktop Spotify status, if available"]
    fn inspect_spotify() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        if let Ok(sessions) = Manager::RequestAsync().and_then(|a| a.join()).and_then(|m| m.GetSessions()) {
            for session in sessions {
                let app = session.SourceAppUserModelId().unwrap().to_string();
                if !desktop(&app) {
                    continue;
                }
                let props = session.TryGetMediaPropertiesAsync().unwrap().join().unwrap();
                let s = Song { app, title: props.Title().unwrap().to_string(), artist: props.Artist().unwrap().to_string() };
                println!("Current Spotify metadata match {}, passive control state {:?}", s.current(), check(&s, None));
            }
        }
    }
}
