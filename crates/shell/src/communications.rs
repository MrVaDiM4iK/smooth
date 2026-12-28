//! Shortcuts to native calling clients. Capture is a hint to offer a shortcut,
//! never proof of a call or of a mute state. Discord has its own live controls.
use crate::state::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    Fluxer,
    Teams,
    TeamSpeak,
    Zoom,
    Webex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Tray(usize),
    /// Window handle and owner PID at the time the button was drawn.
    Window(isize, u32),
}

fn basename(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or_default()
}

// The privacy store can return a package family instead of an executable.
// Window records may carry its application ID. Never guess from a title,
// a tray tooltip, a browser or a shared WebView process.
fn teams_package(id: &str) -> bool {
    id.eq_ignore_ascii_case("MSTeams_8wekyb3d8bbwe") || id.eq_ignore_ascii_case("MSTeams_8wekyb3d8bbwe!MSTeams")
}

impl Client {
    pub fn name(self) -> &'static str {
        match self {
            Self::Fluxer => "Fluxer",
            Self::Teams => "Microsoft Teams",
            Self::TeamSpeak => "TeamSpeak",
            Self::Zoom => "Zoom",
            Self::Webex => "Webex",
        }
    }

    fn programs(self) -> &'static [&'static str] {
        match self {
            Self::Fluxer => &["Fluxer.exe"],
            Self::Teams => &["ms-teams.exe", "Teams.exe"],
            Self::TeamSpeak => &["TeamSpeak.exe", "ts3client_win64.exe", "ts3client_win32.exe"],
            Self::Zoom => &["Zoom.exe"],
            Self::Webex => &["CiscoCollabHost.exe"],
        }
    }

    /// Check the live tray owner's process path again before opening its menu.
    pub fn owns(self, path: &str) -> bool {
        let file = basename(path);
        self.programs().iter().any(|name| file.eq_ignore_ascii_case(name))
    }

    /// The existing Fluxer tray shortcut stays in Quick settings even after a
    /// mute ends its capture session. The bar shows active clients only.
    pub fn shortcut(self, st: &State, quick: bool) -> Option<Target> {
        if quick && self == Self::Fluxer && st.cfg.bar.call_controls {
            if let Some(i) = st.tray.iter().position(|t| t.available() && self.owns(&t.program)) {
                return Some(Target::Tray(i));
            }
        }
        self.target(st)
    }

    /// Use only existing snapshots, both for layout and to reject stale clicks.
    /// Match the same executable on both sides so a running TeamSpeak 3 does
    /// not receive a click intended for TeamSpeak 6, or vice versa.
    pub fn target(self, st: &State) -> Option<Target> {
        if !st.cfg.bar.call_controls {
            return None;
        }
        let sources = st.in_use.microphone.iter().chain(&st.in_use.camera);
        let mut window = None;
        for &program in self.programs() {
            let packaged = program == "ms-teams.exe";
            let matches = |path: &str| basename(path).eq_ignore_ascii_case(program);
            if !sources.clone().any(|id| matches(id) || packaged && teams_package(id)) {
                continue;
            }
            if let Some(index) = st.tray.iter().position(|icon| icon.available() && matches(&icon.program)) {
                return Some(Target::Tray(index));
            }
            if window.is_none() {
                window = st.wins.iter().find_map(|w| {
                    let owner = matches(&w.exe) || packaged && w.exe.is_empty() && teams_package(&w.aumid);
                    (w.hwnd != 0 && w.pid != 0 && owner).then_some(Target::Window(w.hwnd, w.pid))
                });
            }
        }
        window
    }
}

/// One button per client in a stable order even if several devices are active.
pub fn shortcuts(st: &State, quick: bool) -> impl Iterator<Item = (Client, Target)> + '_ {
    [Client::Fluxer, Client::Teams, Client::TeamSpeak, Client::Zoom, Client::Webex].into_iter().filter_map(move |client| client.shortcut(st, quick).map(|target| (client, target)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_platform::{image::Pixels, tray::Icon, util::SystemLook, wins::Win};

    fn state() -> State {
        State::new(Default::default(), SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None })
    }

    fn active(st: &State) -> impl Iterator<Item = (Client, Target)> + '_ {
        shortcuts(st, false)
    }

    fn tray(program: &str) -> Icon {
        let mut icon = Icon::default();
        icon.program = program.into();
        icon.image = Some(std::sync::Arc::new(Pixels { w: 1, h: 1, bgra: vec![0; 4] }));
        icon
    }

    fn window(exe: &str, aumid: &str) -> Win {
        Win { hwnd: 7, pid: 42, exe: exe.into(), aumid: aumid.into(), title: "Microsoft Teams".into(), minimized: true, monitor: 1 }
    }

    #[test]
    fn packaged_teams_prefers_a_native_menu_and_falls_back_to_a_window() {
        let mut st = state();
        st.in_use.camera.push("MSTeams_8wekyb3d8bbwe".into());
        st.wins.push(window("", "MSTeams_8wekyb3d8bbwe!MSTeams"));
        assert_eq!(Client::Teams.target(&st), Some(Target::Window(7, 42)));
        st.tray.push(tray("ms-teams.exe"));
        st.in_use.microphone.push(r"C:\WindowsApps\MS-TEAMS.EXE".into());
        assert_eq!(active(&st).collect::<Vec<_>>(), [(Client::Teams, Target::Tray(0))]);
        st.tray[0].hidden = true;
        assert_eq!(Client::Teams.target(&st), Some(Target::Window(7, 42)));
        st.wins.clear();
        assert_eq!(active(&st).next(), None);
    }

    #[test]
    fn a_device_must_belong_to_the_client_that_gets_the_button() {
        let mut st = state();
        st.wins.push(window("ms-teams.exe", ""));
        st.tray.push(tray("Zoom.exe"));
        st.tray[0].tip = "Microsoft Teams".into();
        st.in_use.microphone.extend(["recorder.exe", "msedgewebview2.exe", "FakeZoom.exe", "MSTeams_8wekyb3d8bbwe.test"].map(String::from));
        assert_eq!(active(&st).next(), None);
        st.in_use.microphone.push("Zoom.exe".into());
        assert_eq!(active(&st).next(), Some((Client::Zoom, Target::Tray(0))));
        st.cfg.bar.call_controls = false;
        assert_eq!(Client::Zoom.target(&st), None);
        st.cfg.bar.call_controls = true;
        st.in_use.microphone.pop();
        assert_eq!(Client::Zoom.target(&st), None);
    }

    #[test]
    fn exact_native_owners_and_distinct_teamspeak_versions() {
        let mut st = state();
        st.tray.extend([tray("ts3client_win64.exe"), tray("CiscoCollabHost.exe"), tray("Fluxer.exe")]);
        st.wins.push(window(r"C:\Apps\TeamSpeak.exe", ""));
        st.in_use.microphone.extend(["teamspeak.exe", "CISCOcollabhost.exe", "Fluxer.exe"].map(String::from));
        assert_eq!(active(&st).collect::<Vec<_>>(), [(Client::Fluxer, Target::Tray(2)), (Client::TeamSpeak, Target::Window(7, 42)), (Client::Webex, Target::Tray(1))]);
        st.in_use.microphone[0] = r"C:\TeamSpeak 3 Client\ts3client_win64.exe".into();
        assert_eq!(Client::TeamSpeak.target(&st), Some(Target::Tray(0)));
        assert!(Client::TeamSpeak.owns(r"C:\Apps\TS3CLIENT_WIN32.EXE"));
        assert!(!Client::Teams.owns("MSTeams_8wekyb3d8bbwe"));
        assert!(!Client::Teams.owns(r"C:\ms-teams.exe\helper.exe"));
        assert!(!Client::Zoom.owns("FakeZoom.exe"));
    }
}
