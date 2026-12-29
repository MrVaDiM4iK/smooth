//! Native Discord voice controls. Only inspect the self panel in the Windows
//! desktop client. Never guess from a window title, a button label or mic use.
use crate::{util, wins, Post};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Discord {
    pub window: isize,
    pub pid: u32,
    pub muted: bool,
    pub deafened: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Mic,
    Deafen,
}
impl Discord {
    pub fn on(self, button: Button) -> bool {
        match button {
            Button::Mic => self.muted,
            Button::Deafen => self.deafened,
        }
    }
    fn changed(self, next: Self, button: Button) -> bool {
        self.window == next.window && self.pid == next.pid && self.on(button) != next.on(button)
    }
}
pub enum Cmd {
    Enabled(bool),
    Refresh,
    /// The exact state displayed at click time. Discard delayed or stale clicks.
    Toggle(Discord, Button, Instant),
}
pub struct Update {
    pub call: Option<Discord>,
    pub failed: bool,
}

struct Panel {
    call: Discord,
    mic: IUIAutomationTogglePattern,
    deafen: IUIAutomationTogglePattern,
}

fn client(path: &str) -> bool {
    let exe = path.rsplit('\\').next().unwrap_or("");
    ["Discord.exe", "DiscordPTB.exe", "DiscordCanary.exe"].iter().any(|name| exe.eq_ignore_ascii_case(name))
}

/// By default UI Automation can focus the target before Toggle runs.
/// Use a dedicated client for voice controls and never fall back to a
/// focus-taking client, even if Windows cannot apply the setting.
fn background_client() -> Option<IUIAutomation2> {
    unsafe {
        let u: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        u.SetAutoSetFocus(false).ok()?;
        (!u.AutoSetFocus().ok()?.as_bool()).then_some(u)
    }
}

/// Exact child paths keep the search out of conversations and other people's
/// controls. A change to Discord's control tree makes these buttons disappear.
fn panel(u: &IUIAutomation, h: HWND, pid: u32) -> Option<Panel> {
    unsafe {
        let child = |parent: &IUIAutomationElement, id: &str| {
            let filter = u.CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(id)).ok()?;
            let el = parent.FindFirst(TreeScope_Children, &filter).ok()?;
            (el.CurrentProcessId().ok()? as u32 == pid && el.CurrentIsEnabled().ok()?.as_bool()).then_some(el)
        };
        let root = u.ElementFromHandle(h).ok()?;
        let filter = u.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_PaneControlTypeId.0)).ok()?;
        let pane = root.FindFirst(TreeScope_Children, &filter).ok()?;
        let group = child(&pane, "user-panels")?;
        // The two toggles also exist outside a call. Only offer them when connected.
        if child(&group, "rtc-disconnect")?.CurrentControlType().ok()? != UIA_ButtonControlTypeId {
            return None;
        }
        let read = |id| {
            let el = child(&group, id)?;
            if el.CurrentControlType().ok()? != UIA_ButtonControlTypeId {
                return None;
            }
            let toggle: IUIAutomationTogglePattern = el.GetCurrentPatternAs(UIA_TogglePatternId).ok()?;
            let state = toggle.CurrentToggleState().ok()?;
            if state != ToggleState_On && state != ToggleState_Off {
                return None;
            }
            let on = state == ToggleState_On;
            Some((toggle, on))
        };
        let (mic, muted) = read("user-panel-mute")?;
        let (deafen, deafened) = read("user-panel-deafen")?;
        let call = Discord { window: util::id(h), pid, muted, deafened };
        Some(Panel { call, mic, deafen })
    }
}

fn current(u: &IUIAutomation2) -> Option<Panel> {
    let mut after = None;
    while let Ok(h) = unsafe { FindWindowExW(None, after, w!("Zed::Window"), None) } {
        after = Some(h);
        let pid = wins::pid(h);
        if util::process_path(pid).is_some_and(|p| client(&p)) {
            if let Some(p) = panel(u, h, pid) {
                return Some(p);
            }
        }
    }
    None
}

fn toggle(read: impl Fn() -> Option<Panel>, expected: Discord, button: Button, at: Instant) -> bool {
    let Some(p) = read() else { return false };
    if p.call != expected || at.elapsed() > Duration::from_millis(900) {
        return false;
    }
    let control = match button {
        Button::Mic => p.mic,
        Button::Deafen => p.deafen,
    };
    if unsafe { control.Toggle() }.is_err() {
        return false;
    }
    // Read back before indicating success. Never retry a toggle.
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(75));
        if read().is_some_and(|now| expected.changed(now.call, button)) {
            return true;
        }
    }
    false
}

/// All cross-process UI Automation calls stay off the shell thread. No global
/// keys, credentials, network connection or recording are involved.
pub fn start(mut enabled: bool, post: Post<Update>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    util::thread("voice", move || {
        let mut last = None;
        let mut automation = None;
        let mut cmd = Cmd::Refresh;
        loop {
            if let Cmd::Enabled(on) = cmd {
                enabled = on;
            }
            let mut failed = false;
            let call = if enabled {
                if automation.is_none() {
                    automation = background_client();
                }
                if let Cmd::Toggle(expected, button, at) = cmd {
                    failed = !automation.as_ref().is_some_and(|u| toggle(|| current(u), expected, button, at));
                }
                automation.as_ref().and_then(current).map(|p| p.call)
            } else {
                automation = None;
                None
            };
            if call != last || failed {
                post(Update { call, failed });
                last = call;
            }
            let delay = if call.is_some() { 950 } else { 4000 };
            cmd = match if enabled { rx.recv_timeout(Duration::from_millis(delay)) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } {
                Ok(c) => c,
                Err(RecvTimeoutError::Timeout) => Cmd::Refresh,
                Err(RecvTimeoutError::Disconnected) => break,
            };
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    // Exercise the exact COM Toggle path without touching any real call.
    #[implement(IUIAutomationTogglePattern)]
    struct TestSwitch(Arc<AtomicBool>);
    #[allow(non_snake_case)]
    impl IUIAutomationTogglePattern_Impl for TestSwitch_Impl {
        fn Toggle(&self) -> Result<()> {
            self.0.fetch_xor(true, Ordering::Relaxed);
            Ok(())
        }
        fn CurrentToggleState(&self) -> Result<ToggleState> {
            Ok(if self.0.load(Ordering::Relaxed) { ToggleState_On } else { ToggleState_Off })
        }
        fn CachedToggleState(&self) -> Result<ToggleState> {
            self.CurrentToggleState()
        }
    }
    #[test]
    fn voice_clicks_target_the_requested_control_once_and_reject_stale_actions() {
        let mic = Arc::new(AtomicBool::new(false));
        let deafen = Arc::new(AtomicBool::new(false));
        let read = || {
            let call = Discord { window: 1, pid: 2, muted: mic.load(Ordering::Relaxed), deafened: deafen.load(Ordering::Relaxed) };
            Some(Panel { call, mic: TestSwitch(mic.clone()).into(), deafen: TestSwitch(deafen.clone()).into() })
        };
        let first = read().unwrap().call;
        assert!(!toggle(|| None, first, Button::Mic, Instant::now()));
        assert!(!toggle(read, first, Button::Mic, Instant::now() - Duration::from_secs(2)));
        assert!(toggle(read, first, Button::Mic, Instant::now()));
        assert_eq!(read().unwrap().call, Discord { muted: true, ..first });
        assert!(!toggle(read, first, Button::Mic, Instant::now()));
        let muted = read().unwrap().call;
        assert!(toggle(read, muted, Button::Deafen, Instant::now()));
        let both = read().unwrap().call;
        assert!(both.deafened && both.muted);
        assert!(toggle(read, both, Button::Deafen, Instant::now()));
        assert_eq!(read().unwrap().call, muted);
        assert!(toggle(read, muted, Button::Mic, Instant::now()));
        assert_eq!(read().unwrap().call, first);
    }
    #[test]
    fn only_the_exact_discord_client_and_requested_state_count() {
        assert!(client(r"C:\Discord\phoenix\DISCORD.exe"));
        assert!(!client(r"C:\Discord\discord_media.exe"));
        assert!(!client(r"C:\test\NotDiscord.exe"));
        let start = Discord { window: 19, pid: 10, muted: false, deafened: false };
        let muted = Discord { muted: true, ..start };
        assert!(!start.changed(muted, Button::Deafen));
        assert!(start.changed(muted, Button::Mic));
        assert!(!start.changed(Discord { pid: 11, ..muted }, Button::Mic));
        assert!(!start.changed(Discord { window: 18, ..muted }, Button::Mic));
        assert!(muted.changed(Discord { deafened: true, ..muted }, Button::Deafen));
    }
    #[test]
    fn voice_client_never_requests_focus_for_control_actions() {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
            {
                let u = background_client().expect("a background UI Automation client");
                assert!(!u.AutoSetFocus().unwrap().as_bool());
            }
            CoUninitialize();
        }
    }
    #[test]
    #[ignore = "reads native control state if Discord is connected, never toggles"]
    fn read_current_voice_panel() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let u = background_client().unwrap();
            if let Some(p) = current(&u) {
                assert!(p.call.pid > 0 && p.call.window != 0);
                println!("Connected Discord self panel and both toggle patterns verified");
            } else {
                println!("No supported connected Discord panel");
            }
        }
    }
}
