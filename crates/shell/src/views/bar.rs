//! The bar: the islands and the pill at rest.
use crate::communications::{shortcuts, Client, Target};
use crate::state::*;
use crate::ui::*;
use smooth_compose::painter::Shared;
use smooth_compose::Align;
use smooth_core::agents::Phase;
use smooth_core::color::{Color, Palette};
use smooth_core::config::{Ai, Count, Detail, DiskShows, GpuShows, Island};
use smooth_core::date::{countdown, minutes, Date};
use smooth_core::feeds::Sky;
use smooth_core::i18n::{plural, span, tr, weekday_short};
use smooth_core::{rect, Rect};
use smooth_platform::media::Cmd;

pub const H: f32 = 40.0;
/// As tall as the islands beside it.
pub const PILL_H: f32 = H;
/// Where the first of two lines of text starts in the pill at rest; the second is `LINE` below.
const TEXT_Y: f32 = (PILL_H - 34.0) / 2.0;
const LINE: f32 = 17.0;
pub const SLOT: f32 = 42.0;
pub const COMPACT: f32 = 44.0;
/// The sprite of the mark, among those of the apps.
const START: &str = "start:";
/// The picture of a screenshot in the pill.
const SHOT_H: f32 = 30.0;
const SHOT_GAP: f32 = 6.0;
pub const SHOT_ROUND: f32 = 10.0;
/// The room for the sound wave in the pill, and for the keys that come in its place.
const WAVE: f32 = 56.0;
const KEYS: f32 = 106.0;
pub const CODE_SIZE: (f32, f32) = (400.0, 196.0);

/// Lays things out from left to right. Without a painter it only measures.
struct Flow<'u, 'a, 'p> {
    ui: Option<&'u mut Ui<'a, 'p>>,
    sh: &'u Shared,
    c: Palette,
    x: f32,
    h: f32,
}
impl<'a, 'p> Flow<'_, 'a, 'p> {
    fn add(&mut self, w: f32, f: impl FnOnce(&mut Ui<'a, 'p>, Rect)) {
        let r = rect(self.x, 0.0, w, self.h);
        if let Some(ui) = &mut self.ui {
            f(ui, r);
        }
        self.x += w;
    }
    fn gap(&mut self, w: f32) {
        self.x += w;
    }
    fn text(&mut self, s: &str, size: f32, weight: u16, col: Color) {
        self.sized(s, s, size, weight, col);
    }
    /// Text in the space `like` would take, so that the island does not twitch with every digit.
    fn sized(&mut self, s: &str, like: &str, size: f32, weight: u16, col: Color) {
        let w = self.sh.measure(s, size, weight, None).0.max(self.sh.measure(like, size, weight, None).0).ceil() + 1.0;
        self.add(w, |ui, r| ui.text(s, r, size, weight, col));
    }
    /// Text in just the space it takes, for where a hair too much would be seen.
    fn tight(&mut self, s: &str, size: f32, weight: u16, col: Color) {
        let w = self.sh.measure(s, size, weight, None).0;
        self.add(w, |ui, r| ui.text(s, rect(r.x, r.y, r.w + 2.0, r.h), size, weight, col));
    }
    fn icon(&mut self, glyph: char, size: f32, col: Color) {
        self.add(size + 2.0, |ui, r| ui.p.icon(glyph, r, size, col));
    }
}

pub fn size(st: &State, sh: &Shared, ctx: Ctx, i: Island) -> (f32, f32) {
    let h = if i == Island::Pill { pill_height(st) } else { H };
    let mut f = Flow { ui: None, sh, c: st.pal, x: 0.0, h };
    island(&mut f, st, ctx, i);
    (f.x.ceil(), h)
}
pub fn pill_height(st: &State) -> f32 {
    match st.pill() {
        Pill::Toast => 62.0,
        _ => PILL_H,
    }
}
pub fn draw(ui: &mut Ui, i: Island) {
    let (st, ctx, c, h) = (ui.st, ui.ctx, ui.c, ui.p.area().h);
    let sh = ui.p.shared();
    let a = ui.p.area();
    if i == Island::Privacy && a.w <= COMPACT + 1.0 {
        // A single shortcut fits in full. On a narrow screen keep
        // every control reachable from one Quick settings button.
        if call_width(st, false) <= 32.0 {
            draw_calls(ui, a.center(32.0, 32.0), false);
        } else {
            ui.p.icon(g::HEADPHONES, a, 17.0, c.accent);
            let s = ui.spot(a, tr("Call controls"), a.h / 2.0, Act::Toggle(What::Quick(Quick::Main)));
            s.tip = Some(tr("Call controls").into());
            s.alt = Act::Open(What::Menu(Menu::Bar));
        }
        return;
    }
    if let Some(whole) = whole(st, i) {
        let a = ui.p.area();
        let s = ui.spot(a, &whole.0, a.h / 2.0, whole.1);
        s.alt = Act::Open(What::Menu(Menu::Bar));
        s.detail = detail(st, i);
        s.take = st.shot.map(|s| s.id).filter(|_| i == Island::Pill && st.pill() == Pill::Shot);
        // Without words on it, it says them when pointed at.
        s.tip = match i {
            Island::Ai if st.cfg.ai.detail == Detail::Rings => Some(s.detail.clone()),
            // Which device it is does not show on the bar.
            Island::Batteries if !s.detail.is_empty() => Some(s.detail.clone()),
            Island::Batteries | Island::ShowDesktop => Some(s.label.clone()),
            _ => None,
        };
    }
    island(&mut Flow { ui: Some(ui), sh, c, x: 0.0, h }, st, ctx, i);
}

/// What an island says, in words.
fn detail(st: &State, i: Island) -> String {
    let s = &st.stats;
    match i {
        Island::Memory if s.mem_total > 0 => format!("{}, {}", percent(s.mem_used as f32 / s.mem_total as f32), bytes(s.mem_used)),
        Island::Cpu => percent(s.cpu),
        Island::Gpu => s.gpu.shown(st.cfg.bar.gpu, st.cfg.weather.units == smooth_core::config::Units::Fahrenheit),
        Island::Disk => s.disks.first().map_or(String::new(), |d| match st.cfg.bar.disk {
            DiskShows::Free => format!("{}: {}", d.letter, tr("{} free").replace("{}", &bytes(d.free))),
            DiskShows::Activity => format!("{}: {}", d.letter, tr("{} active").replace("{}", &percent(d.busy))),
        }),
        Island::Network => format!("{} {}, {} {}", tr("Download"), speed(s.down), tr("Upload"), speed(s.up)),
        Island::Ai => {
            let all: Vec<_> = on_bar(st).map(|(p, w)| format!("{} {}", p.name, percent(st.cfg.ai.shown(w.used / 100.0)))).collect();
            let what = if st.cfg.ai.count == Count::Left && !all.is_empty() { format!("{} ", tr("Left:")) } else { String::new() };
            what + &all.join(", ")
        }
        Island::ScreenTime => span(st.screen.total(Date::of(st.now))),
        Island::Batteries => {
            let one = |c: &smooth_core::cells::Cell| format!("{} {}{}", c.name, smooth_core::i18n::percent(c.percent), if c.charging { format!(" · {}", tr("Charging")) } else { String::new() });
            st.cells.iter().map(one).collect::<Vec<_>>().join(", ")
        }
        _ => String::new(),
    }
}

/// Islands that are one big button: what they are called and what they open.
fn whole(st: &State, i: Island) -> Option<(String, Act)> {
    let w = |s: &'static str| Some((tr(s).to_string(), Act::Toggle(What::Widget(i))));
    match i {
        Island::Pill => Some(match st.pill() {
            Pill::Toast => {
                let t = st.toast.as_ref()?;
                (
                    format!("{}: {}. {}", t.note.app, t.note.title, t.note.body),
                    match &t.to {
                        To::Sender => Act::NoteOpen(t.note.id),
                        To::Thread(id) => Act::Agent(id.clone()),
                        To::Update => Act::Open(What::Update),
                    },
                )
            }
            Pill::Agents => match st.busy_agents()[..] {
                [a] => (format!("{}: {}", a.title, doing(a.phase)), Act::Agent(a.id.clone())),
                _ => ("T3 Code".into(), st.t3().map_or(Act::Toggle(What::Home), |a| Act::App(a.id.clone()))),
            },
            Pill::Shot => (tr("Screenshot").into(), Act::Open(What::Shot)),
            Pill::Code => (format!("{}: {}", tr("Copy"), st.code.as_ref()?.digits), Act::CopyCode),
            Pill::Media => (st.track.as_ref().map(|t| format!("{} – {}", t.title, t.artist))?, Act::Toggle(What::Home)),
            _ => (tr("Home").to_string(), Act::Toggle(What::Home)),
        }),
        Island::Memory => w("Memory"),
        Island::Cpu => w("Processor"),
        Island::Gpu => w("GPU"),
        Island::Disk => w("Disks"),
        Island::Network => w("Network"),
        Island::Ai => w("AI limits"),
        Island::Batteries => w("Batteries"),
        Island::Github => w("GitHub"),
        Island::ScreenTime => w("Screen time"),
        Island::Wallpaper => w("Wallpaper"),
        Island::ShowDesktop => Some((super::settings::island_name(i).into(), Act::ShowDesktop)),
        Island::Status | Island::Apps | Island::Tray | Island::Privacy => None,
    }
}

/// The AI accounts on the bar, each with the limit that stands for it.
fn on_bar(st: &State) -> impl Iterator<Item = (&smooth_core::usage::Plan, smooth_core::usage::Window)> {
    let seats = smooth_core::usage::seats(&st.cfg.ai, &st.accounts);
    st.accounts.iter().zip(seats).filter(|x| x.1 == smooth_core::config::Seat::Bar).filter_map(|(p, _)| Some((p, p.main(st.cfg.ai.number, utc(st))?)))
}

pub fn percent(v: f32) -> String {
    smooth_core::i18n::percent((v.clamp(0.0, 1.0) * 100.0).round() as u32)
}
/// The colour of a battery that is running low; `None` while there is enough in it.
pub fn cell_color(c: &Palette, percent: u8) -> Option<Color> {
    match percent {
        0..20 => Some(c.bad),
        20..=30 => Some(c.warn),
        _ => None,
    }
}
pub fn load_color(c: &Palette, v: f32) -> Color {
    if v > 0.92 {
        c.bad
    } else if v > 0.8 {
        c.warn
    } else {
        c.accent
    }
}
/// The empty part next to it. That is all there is to see of a limit with nothing left, so it has to say so.
pub fn load_track(c: &Palette, v: f32) -> Color {
    if v > 0.8 {
        load_color(c, v).alpha(0.3)
    } else {
        c.track
    }
}
/// How far a limit is used, in words.
pub fn limit(ai: &Ai, used: f32) -> String {
    let p = percent(ai.shown(used / 100.0));
    match ai.count {
        Count::Left => tr("{} left").replace("{}", &p),
        Count::Used => p,
    }
}
pub fn speed(v: f64) -> String {
    format!("{}{}", bytes(v as u64), tr("/s"))
}

fn gauge(f: &mut Flow, v: f32, glyph: char) {
    gauge_draw(f, v, |ui, r| ui.p.icon(glyph, r, 10.0, ui.c.dim));
}
fn gauge_draw(f: &mut Flow, v: f32, draw: impl FnOnce(&mut Ui, Rect)) {
    let c = f.c;
    f.add(24.0, |ui, r| {
        ui.p.ring(r.cx(), r.cy(), 11.0, 2.4, v, load_color(&c, v), c.track);
        draw(ui, r);
    });
}

/// A graphics card, drawn plain at `w` wide: the board, its fan, and the
/// fingers along the slot. Inside a gauge ring it is sized like the chip
/// glyphs next to it, with air between the card and the ring.
fn gpu_icon(ui: &mut Ui, r: Rect, w: f32) {
    let c = ui.c;
    let (h, finger) = (w * 0.58, w * 0.15);
    let card = rect(r.cx() - w / 2.0, r.cy() - (h + finger) / 2.0, w, h);
    ui.p.stroke(card, 2.0, (w * 0.1).max(1.0), c.dim);
    let fan = (card.x + w * 0.3, card.cy());
    ui.p.ring(fan.0, fan.1, w * 0.14, (w * 0.1).max(1.0), 1.0, c.dim, c.dim);
    ui.p.circle(fan.0, fan.1, w * 0.06, c.dim);
    ui.p.fill(rect(card.right() - w * 0.34, card.bottom(), w * 0.24, finger), finger / 2.0, c.dim);
}

pub fn sky_glyph(s: Sky, day: bool) -> &'static str {
    match s {
        Sky::Clear if day => "☀️",
        Sky::Clear => "🌙",
        Sky::Partly if day => "⛅",
        Sky::Partly | Sky::Cloudy => "☁️",
        Sky::Fog => "🌫️",
        Sky::Rain => "🌧️",
        Sky::Snow => "🌨️",
        Sky::Storm => "⛈️",
    }
}
pub fn degrees(st: &State, t: f32) -> String {
    let t = if st.cfg.weather.units == smooth_core::config::Units::Fahrenheit { t * 1.8 + 32.0 } else { t };
    format!("{}°", t.round() as i32)
}
pub fn net_glyph(st: &State) -> char {
    let n = &st.net;
    if n.name.is_empty() {
        g::OFFLINE
    } else if n.wireless {
        g::WIFI[n.bars.min(4) as usize]
    } else {
        g::ETHERNET
    }
}
pub fn volume_glyph(st: &State) -> char {
    let s = &st.sound;
    match (s.volume * 100.0) as u32 {
        _ if s.muted => g::MUTE,
        0 => g::VOLUME[0],
        1..=33 => g::VOLUME[1],
        34..=66 => g::VOLUME[2],
        _ => g::VOLUME[3],
    }
}
pub fn battery_glyph(b: &smooth_platform::power::Battery) -> char {
    let i = (b.percent as usize + 5) / 10;
    if b.plugged {
        g::CHARGING[i.min(10)]
    } else {
        g::BATTERY[i.min(10)]
    }
}

fn pinned_tray(st: &State) -> impl Iterator<Item = usize> + '_ {
    st.cfg.bar.tray_pins.iter().filter_map(|key| st.tray.iter().position(|t| t.available() && t.pin_key == *key))
}

fn tray(f: &mut Flow, st: &State, ctx: Ctx) {
    let pins: Vec<_> = pinned_tray(st).collect();
    if pins.is_empty() {
        return;
    }
    let slots = ((ctx.w * 0.18 / 32.0) as usize).max(2);
    let visible = if pins.len() > slots { slots - 1 } else { pins.len() };
    f.gap(5.0);
    for &i in &pins[..visible] {
        f.add(32.0, |ui, r| super::quick::tray_icon(ui, i, r.center(32.0, 32.0)));
    }
    if visible < pins.len() {
        f.add(36.0, |ui, r| {
            let q = r.center(36.0, 32.0);
            ui.center(&format!("+{}", pins.len() - visible), q, 12.0, 600, ui.c.dim);
            ui.spot(q, tr("In the background"), 11.0, Act::Open(What::Quick(Quick::Main)));
        });
    }
    f.gap(5.0);
}

const VOICE_WIDTH: f32 = 96.0;

/// Shared with Quick settings, including when only a compact status button fits.
fn voice_controls(ui: &mut Ui, mut r: Rect, call: smooth_platform::voice::Discord) {
    use smooth_platform::voice::Button;
    let (st, c) = (ui.st, ui.c);
    ui.p.fill(r, 14.0, c.accent.alpha(0.13));
    let logo = r.cut_left(32.0);
    let id = st.owner.get(&call.window).map(String::as_str).unwrap_or("com.squirrel.Discord.Discord");
    if let Some(icon) = st.icon(id) {
        ui.p.image_fit(&icon, logo.center(18.0, 18.0), 1.0);
    } else {
        ui.center("D", logo, 13.0, 600, c.text);
    }
    let spot = ui.spot(logo, "Discord", 12.0, Act::ShowDiscord);
    spot.tip = Some(tr("Discord voice chat").into());
    spot.alt = Act::Open(What::Quick(Quick::Sound));
    for (button, glyph) in [(Button::Mic, g::MIC), (Button::Deafen, g::HEADPHONES)] {
        let b = r.cut_left(32.0);
        let on = call.on(button);
        let name = match (button, on) {
            (Button::Mic, false) => tr("Mute in Discord"),
            (Button::Mic, true) => tr("Unmute in Discord"),
            (Button::Deafen, false) => tr("Deafen in Discord"),
            (Button::Deafen, true) => tr("Undeafen in Discord"),
        };
        if on {
            ui.p.fill(b.inset(1.0, 1.0), 12.0, c.bad.alpha(0.16));
        }
        ui.p.icon(glyph, b, 15.0, if on { c.bad } else { c.text });
        if on {
            let (x, y) = (b.cx(), b.cy());
            ui.p.line((x - 7.5, y - 7.5), (x + 7.5, y + 7.5), 1.8, c.bad);
        }
        let s = ui.spot(b, name, 12.0, Act::Voice(call, button));
        s.role = Role::Toggle(on);
        s.tip = Some(name.into());
        s.alt = Act::Open(What::Quick(Quick::Sound));
    }
}

fn client_button(ui: &mut Ui, r: Rect, client: Client, target: Target, quick: bool) {
    let st = ui.st;
    let (key, tip) = match target {
        Target::Tray(i) => {
            let tip = if client == Client::Fluxer { tr("Fluxer menu · Mute and deafen in voice chat").into() } else { format!("{} · {}", client.name(), tr("Menu")) };
            (Some(format!("tray:{i}")), tip)
        }
        Target::Window(h, _) => {
            let key = st.owner.get(&h).cloned().or_else(|| st.wins.iter().find(|w| w.hwnd == h && !w.exe.is_empty()).map(|w| w.exe.clone()));
            (key, format!("{} · {}", client.name(), tr("Open")))
        }
    };
    let icon = r.center(18.0, 18.0);
    if let Some(image) = key.and_then(|k| st.icon(&k)) {
        ui.p.image_fit(&image, icon, 1.0);
    } else {
        let label = match client {
            Client::Teams => "T",
            Client::TeamSpeak => "TS",
            Client::Zoom => "Z",
            Client::Webex => "W",
            Client::Fluxer => "F",
        };
        ui.center(label, r, 12.0, 600, ui.c.text);
    }
    let act = Act::Communication(client, target, quick);
    let s = ui.spot(r, &tip, 12.0, act.clone());
    s.alt = act;
    s.tip = Some(tip);
}

pub(super) fn call_width(st: &State, quick: bool) -> f32 {
    let count = shortcuts(st, quick).count();
    let discord = st.cfg.bar.call_controls && st.discord.is_some();
    let gap = if discord && count > 0 { 4.0 } else { 0.0 };
    gap + count as f32 * 32.0 + if discord { VOICE_WIDTH } else { 0.0 }
}

pub(super) fn draw_calls(ui: &mut Ui, mut r: Rect, quick: bool) {
    let st = ui.st;
    if let Some(call) = st.discord.filter(|_| st.cfg.bar.call_controls) {
        voice_controls(ui, r.cut_left(VOICE_WIDTH), call);
        if r.w > 0.0 {
            r.cut_left(4.0);
        }
    }
    for (client, target) in shortcuts(st, quick) {
        client_button(ui, r.cut_left(32.0), client, target, quick);
    }
}

fn island(f: &mut Flow, st: &State, ctx: Ctx, i: Island) {
    let c = f.c;
    let day = Date::of(st.now);
    match i {
        Island::Pill => return pill(f, st, ctx),
        Island::Apps => return apps(f, st, ctx),
        Island::Tray => return tray(f, st, ctx),
        Island::ShowDesktop => return f.add(H, |ui, r| ui.p.icon(g::SCREEN, r, 18.0, c.text)),
        Island::Privacy => {
            let w = call_width(st, false);
            if w > 0.0 {
                f.add(w + 12.0, |ui, r| draw_calls(ui, r.center(w, 32.0), false));
            }
            return;
        }
        Island::Status => {
            f.gap(6.0);
            let chunk = |f: &mut Flow, label: &str, detail: String, act: Act, draw: &mut dyn FnMut(&mut Flow)| {
                let from = f.x;
                // The clickable area goes under what is drawn, so reserve it first.
                f.gap(9.0);
                draw(f);
                f.gap(9.0);
                let r = rect(from, 4.0, f.x - from, f.h - 8.0);
                if let Some(ui) = &mut f.ui {
                    let s = ui.spot(r, label, 16.0, act);
                    s.alt = Act::Open(What::Menu(Menu::Bar));
                    s.detail = detail;
                }
            };
            if let Some(w) = &st.weather {
                chunk(f, tr("Weather"), degrees(st, w.temp), Act::Toggle(What::Weather), &mut |f| {
                    f.text(sky_glyph(w.sky, w.day), 14.0, 400, c.text);
                    f.gap(5.0);
                    f.text(&degrees(st, w.temp), 13.0, 600, c.text);
                });
            }
            let now = format!("{}, {}", if st.net.name.is_empty() { tr("Not connected") } else { &st.net.name }, percent(st.sound.volume));
            chunk(f, tr("Quick settings"), now, Act::Toggle(What::Quick(Quick::Main)), &mut |f| {
                if !st.in_use.microphone.is_empty() {
                    f.icon(g::MIC, 13.0, c.warn);
                    f.gap(7.0);
                }
                if !st.in_use.camera.is_empty() {
                    f.icon(g::CAMERA, 13.0, c.good);
                    f.gap(7.0);
                }
                f.icon(net_glyph(st), 15.0, if st.net.online { c.text } else { c.dim });
                f.gap(8.0);
                f.icon(volume_glyph(st), 15.0, if st.sound.muted { c.dim } else { c.text });
                if let Some(b) = &st.battery {
                    f.gap(8.0);
                    f.icon(battery_glyph(b), 17.0, if b.percent <= 10 && !b.plugged { c.bad } else { c.text });
                    f.gap(3.0);
                    f.sized(&smooth_core::i18n::percent(b.percent), "88%", 12.5, 400, c.dim);
                }
            });
            if let Some(l) = &st.layout {
                chunk(f, &l.name, String::new(), Act::NextLayout, &mut |f| f.sized(&l.code, "RU", 12.5, 600, c.text));
            }
            let now = smooth_core::i18n::long_date(day) + ", " + &st.clock(minutes(st.now));
            chunk(f, tr("Home"), now, Act::Toggle(What::Home), &mut |f| {
                if st.cfg.general.windows_clock {
                    f.tight(&smooth_platform::util::day_month(day.y, day.m, day.d), 13.5, 600, c.text);
                    f.add(17.0, |ui, r| ui.p.divider(r, 12.0, c.dim.alpha(0.4)));
                    // The digits are all of one width, so this only changes when an hour gets a second digit.
                    return f.tight(&st.clock(minutes(st.now)), 13.5, 600, c.text);
                }
                f.text(&format!("{} {}", weekday_short(day.weekday()), day.d), 13.0, 400, c.dim);
                f.gap(7.0);
                f.sized(&st.clock(minutes(st.now)), &st.clock(20 * 60), 13.5, 600, c.text);
            });
            if let Some(clock) = f.ui.as_mut().and_then(|ui| ui.out.spots.last_mut()) {
                clock.tip = Some(smooth_core::i18n::capital(&smooth_core::i18n::full_date(day)));
            }
            f.gap(6.0);
            return;
        }
        _ => {}
    }
    f.gap(10.0);
    match i {
        Island::Memory => {
            let s = &st.stats;
            let v = if s.mem_total > 0 { s.mem_used as f32 / s.mem_total as f32 } else { 0.0 };
            gauge(f, v, g::MEMORY);
            f.gap(8.0);
            f.sized(&percent(v), "88%", 13.0, 600, c.text);
            f.gap(6.0);
            f.sized(&bytes(s.mem_used), &bytes(s.mem_total), 12.5, 400, c.dim);
        }
        Island::Cpu => {
            let v = st.stats.cpu;
            f.icon(g::CPU, 15.0, c.dim);
            f.gap(7.0);
            f.sized(&percent(v), "88%", 13.0, 600, c.text);
            f.gap(8.0);
            f.add(52.0, |ui, r| {
                let mut h: Vec<f32> = st.cpu.iter().copied().collect();
                while h.len() < 30 {
                    h.insert(0, 0.0);
                }
                ui.p.chart(rect(r.x, 11.0, r.w, r.h - 22.0), &h[h.len() - 30..], 1.6, load_color(&c, v), true);
            });
        }
        Island::Gpu => {
            let g = &st.stats.gpu;
            let fahrenheit = st.cfg.weather.units == smooth_core::config::Units::Fahrenheit;
            // The card alone, in the processor chip's slot: no ring around any of it.
            let icon = |f: &mut Flow| f.add(17.0, |ui, r| gpu_icon(ui, r, 14.0));
            match st.cfg.bar.gpu {
                GpuShows::Load => {
                    let v = g.load.unwrap_or(0.0);
                    icon(f);
                    f.gap(7.0);
                    f.sized(&g.shown(GpuShows::Load, fahrenheit), "88%", 13.0, 600, c.text);
                    f.gap(8.0);
                    f.add(52.0, |ui, r| {
                        let mut h: Vec<f32> = st.gpu_hist.iter().copied().collect();
                        while h.len() < 30 {
                            h.insert(0, 0.0);
                        }
                        ui.p.chart(rect(r.x, 11.0, r.w, r.h - 22.0), &h[h.len() - 30..], 1.6, load_color(&c, v), true);
                    });
                }
                GpuShows::Vram => {
                    icon(f);
                    f.gap(7.0);
                    let used = g.vram_used.map_or_else(|| "—".to_string(), bytes);
                    f.sized(&used, &bytes(g.vram_total.unwrap_or(8 << 30)), 13.0, 600, c.text);
                    if let Some(total) = g.vram_total.filter(|t| *t > g.vram_used.unwrap_or(0)) {
                        f.gap(5.0);
                        f.text(&format!("/ {}", bytes(total)), 12.5, 400, c.dim);
                    }
                }
                GpuShows::Temperature => {
                    icon(f);
                    f.gap(7.0);
                    f.sized(&g.shown(GpuShows::Temperature, fahrenheit), "88°", 13.0, 600, c.text);
                    if let Some(t) = g.temp_c {
                        let (label, col) = match smooth_core::gpu::thermal(t) {
                            smooth_core::gpu::Thermal::Normal => (tr("Normal"), c.good),
                            smooth_core::gpu::Thermal::Warm => (tr("Warm"), c.warn),
                            smooth_core::gpu::Thermal::Hot => (tr("Hot"), c.bad),
                        };
                        f.gap(6.0);
                        f.sized(label, "Normal", 12.5, 600, col);
                    }
                }
            }
        }
        Island::Disk => {
            let d = st.stats.disks.first().cloned().unwrap_or_default();
            match st.cfg.bar.disk {
                DiskShows::Free => {
                    let v = if d.total > 0 { 1.0 - d.free as f32 / d.total as f32 } else { 0.0 };
                    gauge(f, v, g::DISK);
                    f.gap(8.0);
                    f.text(&bytes(d.free), 13.0, 600, c.text);
                    f.gap(5.0);
                    f.text(tr("free"), 12.5, 400, c.dim);
                }
                DiskShows::Activity => {
                    gauge(f, d.busy, g::DISK);
                    f.gap(8.0);
                    f.sized(&percent(d.busy), "88%", 13.0, 600, c.text);
                }
            }
        }
        Island::Network => {
            for (glyph, v) in [('↓', st.stats.down), ('↑', st.stats.up)] {
                f.text(&glyph.to_string(), 13.0, 600, c.accent);
                f.gap(4.0);
                f.sized(&speed(v), "88.8 MB/s", 12.5, 400, c.text);
                f.gap(if glyph == '↓' { 8.0 } else { 0.0 });
            }
        }
        Island::Batteries => {
            if st.cells.is_empty() {
                f.icon(g::BATTERY[6], 16.0, c.dim);
            } else {
                for (i, cell) in st.cells.iter().take(4).enumerate() {
                    if i > 0 {
                        f.gap(10.0);
                    }
                    if cell.kind != smooth_core::cells::Kind::Other {
                        f.icon(super::widgets::kind_glyph(cell.kind), 15.0, c.text);
                        f.gap(3.0);
                    }
                    let v = cell.percent as f32 / 100.0;
                    f.add(22.0, |ui, r| ui.p.ring(r.cx(), r.cy(), 8.5, 3.0, v, cell_color(&c, cell.percent).unwrap_or(c.good), c.track));
                }
            }
        }
        Island::Ai => {
            let mut any = false;
            let cfg = &st.cfg.ai;
            if cfg.detail == Detail::Rings && on_bar(st).next().is_some() {
                // One small thing, quiet until a limit is nearly used up. The rest is a click away.
                f.x = (f.h - 24.0) / 2.0;
                f.add(24.0, |ui, r| {
                    for (i, (_, w)) in on_bar(st).take(3).enumerate() {
                        let v = w.used / 100.0;
                        ui.p.ring(r.cx(), r.cy(), 10.6 - 3.7 * i as f32, 2.3, cfg.shown(v), if v > 0.8 { load_color(&c, v) } else { c.dim }, load_track(&c, v));
                    }
                });
                f.x += (f.h - 24.0) / 2.0;
                return;
            }
            for (p, w) in on_bar(st) {
                let v = w.used / 100.0;
                let shown = cfg.shown(v);
                f.gap(if any { 12.0 } else { 0.0 });
                any = true;
                f.add(20.0, |ui, r| ui.p.ring(r.cx(), r.cy(), 8.5, 3.0, shown, load_color(&c, v), load_track(&c, v)));
                f.gap(7.0);
                if cfg.detail == Detail::Names {
                    f.text(&p.name, 12.5, 400, c.dim);
                    f.gap(5.0);
                }
                f.sized(&percent(shown), "88%", 13.0, 600, c.text);
            }
            if !any {
                f.icon(g::BOLT, 14.0, c.dim);
                f.gap(7.0);
                f.text(tr("AI limits"), 12.5, 400, c.dim);
            }
        }
        Island::Github => {
            let today = st.github.iter().find(|d| d.0 == day).map_or(0, |d| d.2);
            f.icon(g::CODE, 14.0, c.dim);
            f.gap(8.0);
            f.text(&today.to_string(), 13.0, 600, c.text);
            f.gap(5.0);
            f.text(tr("today"), 12.5, 400, c.dim);
            f.gap(9.0);
            for i in (0..7).rev() {
                let level = st.github.iter().find(|d| d.0 == day.add(-i)).map_or(0, |d| d.1);
                f.add(10.0, |ui, r| ui.p.fill(r.center(10.0, 10.0), 3.0, level_color(&c, level)));
                f.gap(if i > 0 { 3.0 } else { 0.0 });
            }
        }
        Island::ScreenTime => {
            for (id, _) in st.screen.top(day, 3) {
                f.add(20.0, |ui, r| ui.picture(&IconRef::App(id), r.center(20.0, 20.0)));
                f.gap(3.0);
            }
            f.gap(5.0);
            f.text(&span(st.screen.total(day)), 13.0, 600, c.text);
        }
        Island::Wallpaper => {
            f.x = 5.0;
            f.add(74.0, |ui, r| {
                let r = r.inset(0.0, 5.0);
                match &st.wallpaper {
                    Some(b) => ui.p.image(b, r, r.h / 2.0, 1.0),
                    None => ui.p.fill(r, r.h / 2.0, c.track),
                }
            });
            f.gap(5.0);
            return;
        }
        _ => {}
    }
    f.gap(14.0);
}

/// Seconds since 1970 in UTC; the state keeps local time.
pub fn utc(_: &State) -> i64 {
    smooth_platform::util::now()
}
pub fn level_color(c: &Palette, level: u8) -> Color {
    match level {
        0 => c.track,
        n => c.accent.alpha([0.35, 0.55, 0.78, 1.0][(n as usize - 1).min(3)]),
    }
}

fn apps(f: &mut Flow, st: &State, ctx: Ctx) {
    let c = f.c;
    let icon = st.cfg.bar.icon_size;
    f.gap(5.0);
    f.add(SLOT, |ui, r| {
        let a = r.center(36.0, 32.0);
        ui.out.sprites.push(Sprite { key: START.into(), r: a.center(icon, icon), draw: Drawn::Mark, magnify: true });
        let s = ui.spot(a, tr("Start"), 11.0, Act::Toggle(What::Start));
        s.alt = Act::Open(What::Menu(Menu::Power));
        s.pic = Some(START.into());
    });
    let badges = f.ui.as_ref().map(|_| st.app_badges()).unwrap_or_default();
    let tasks = st.tasks_on(ctx.monitor);
    let n = tasks.len().min(ctx.apps);
    for t in &tasks[..n] {
        f.add(SLOT, |ui, r| {
            let name = st.app_name(&t.id);
            let on = t.windows.contains(&st.active);
            let alert = st.alert(t);
            let open = if t.windows.is_empty() { String::new() } else { format!(", {}", plural(t.windows.len() as u64, "window", "windows")) };
            let s = ui.spot(r.center(38.0, 34.0), &format!("{name}{open}"), 11.0, Act::App(t.id.clone()));
            s.alt = Act::Open(What::Menu(Menu::App(t.id.clone())));
            let count = badges.get(&t.id).copied().unwrap_or_default();
            if count > 0 {
                s.detail = format!("{}: {count}", tr("Notifications"));
            }
            s.tip = Some(if count > 0 { format!("{name} · {}", s.detail) } else { name.clone() });
            s.drag = Some(t.id.clone());
            s.pic = s.drag.clone();
            let icon = rect(r.cx() - icon / 2.0, r.cy() - icon / 2.0 - 1.0, icon, icon);
            let key = st.cfg.bar.icons.get(&t.id).unwrap_or(&t.id);
            let draw = match ui.st.icon(key) {
                Some(b) => Drawn::Icon(b, count),
                None => Drawn::Letter(name, count),
            };
            ui.out.sprites.push(Sprite { key: t.id.clone(), r: icon, draw, magnify: true });
            if !t.windows.is_empty() {
                let w = if on {
                    16.0
                } else if t.windows.len() > 1 {
                    9.0
                } else {
                    4.0
                };
                let col = if alert {
                    c.warn
                } else if on {
                    c.accent
                } else {
                    c.faint
                };
                ui.out.sprites.push(Sprite { key: format!("dot:{}", t.id), r: rect(r.cx() - w / 2.0, r.bottom() - 6.0, w, 3.4), draw: Drawn::Dot(col), magnify: false });
            }
        });
    }
    if n < tasks.len() {
        f.add(SLOT, |ui, r| {
            let alert = tasks[n..].iter().any(|t| st.alert(t) || badges.contains_key(&t.id));
            ui.p.icon(g::MORE, r, 16.0, if alert { c.warn } else { c.dim });
            ui.spot(r.center(36.0, 32.0), tr("More apps"), 11.0, Act::Toggle(What::Widget(Island::Apps)));
        });
    }
    f.gap(5.0);
}

/// What an agent is up to.
pub fn doing(p: Phase) -> &'static str {
    match p {
        Phase::Question => tr("Waiting for your answer"),
        Phase::Approval => tr("Waiting for your permission"),
        Phase::Failed => tr("Stopped by an error"),
        Phase::Done => tr("Finished"),
        Phase::Working | Phase::Idle => tr("At work"),
    }
}
pub fn greeting(st: &State) -> String {
    let hello = match minutes(st.now) / 60 {
        5..=11 => tr("Good morning"),
        12..=17 => tr("Good afternoon"),
        18..=22 => tr("Good evening"),
        _ => tr("Good night"),
    };
    let name = if st.cfg.general.name.is_empty() { st.user.split(' ').next().unwrap_or("") } else { &st.cfg.general.name };
    if name.is_empty() {
        hello.into()
    } else {
        format!("{hello}, {name}")
    }
}
/// The colour of the album cover, if that is wanted and there is one.
pub fn music_color(st: &State) -> Color {
    st.cover.as_ref().and_then(|c| c.2).filter(|_| st.cfg.look.album_colour).unwrap_or(st.pal.accent)
}

/// Where the picture of a screenshot sits in the pill.
pub fn shot_place(st: &State) -> Option<Rect> {
    let p = st.stash.get(st.shot?.id)?.picture?;
    let w = (SHOT_H * p.w as f32 / p.h.max(1) as f32).clamp(SHOT_H, 64.0).round();
    Some(rect(SHOT_GAP, (PILL_H - SHOT_H) / 2.0, w, SHOT_H))
}

fn pill(f: &mut Flow, st: &State, ctx: Ctx) {
    let c = f.c;
    match st.pill() {
        Pill::Idle => {
            f.gap(18.0);
            f.add(8.0, |ui, r| ui.p.circle(r.cx(), r.cy(), 3.5, c.accent));
            f.gap(9.0);
            f.text(&greeting(st), 13.5, 600, c.text);
            f.gap(20.0);
        }
        Pill::Agents => {
            let list = st.busy_agents();
            let Some(a) = list.first() else { return };
            let waits = a.phase.waits();
            f.gap(11.0);
            f.add(26.0, |ui, r| match st.t3() {
                Some(a) => ui.picture(&IconRef::App(a.id.clone()), r.center(26.0, 26.0)),
                None => ui.p.icon(g::CODE, r, 16.0, c.dim),
            });
            f.gap(10.0);
            let n = list.len() as u64;
            let title = match n {
                1 => a.title.clone(),
                _ if waits => plural(n, "agent waits for you", "agents wait for you"),
                _ => plural(n, "agent at work", "agents at work"),
            };
            let w = f.sh.measure(&title, 13.0, 600, None).0.ceil() + 2.0;
            f.add(w.clamp(60.0, 230.0), |ui, r| {
                if n > 1 {
                    return ui.text(&title, r, 13.0, 600, if waits { c.warn } else { c.text });
                }
                ui.text(&title, rect(r.x, TEXT_Y, r.w, 18.0), 13.0, 600, c.text);
                ui.text(doing(a.phase), rect(r.x, TEXT_Y + LINE, r.w, 16.0), 11.5, 400, if waits { c.warn } else { c.dim });
            });
            f.gap(18.0);
        }
        Pill::Media => {
            let Some(t) = &st.track else { return };
            f.gap(8.0);
            f.add(30.0, |ui, r| {
                let r = r.center(30.0, 30.0);
                match &st.cover {
                    Some(k) => ui.p.image(&k.1, r, 9.0, 1.0),
                    None => ui.picture(&IconRef::App(t.app.clone()), r),
                }
            });
            f.gap(10.0);
            let w = f.sh.measure(&t.title, 13.0, 600, None).0.max(f.sh.measure(&t.artist, 11.5, 400, None).0).ceil() + 2.0;
            // Pointing at it brings the keys where the wave is. A long title makes room for them, so that the bar stays
            // as it is. A short one stays whole, and the pill grows a little.
            let keys = st.over_pill == Some(ctx.monitor);
            let shown = w.clamp(110.0, 210.0);
            let shown = if keys { (shown - (KEYS - WAVE)).max(w.min(130.0)) } else { shown };
            f.add(shown, |ui, r| {
                let full = ui.p.measure(&t.title, 13.0, 600);
                let (title, artist) = if t.artist.is_empty() { (r, None) } else { (rect(r.x, TEXT_Y, r.w, 18.0), Some(rect(r.x, TEXT_Y + LINE, r.w, 16.0))) };
                let style = Ui::style(13.0, 600, c.text, Align::Left);
                if full > r.w && st.cfg.look.marquee && st.look.animations {
                    ui.out.marquee = Some((title, t.title.clone(), style));
                } else {
                    ui.p.text(&t.title, title, style);
                }
                if let Some(a) = artist {
                    ui.text(&t.artist, a, 11.5, 400, c.dim);
                }
            });
            if keys {
                f.add(KEYS, |ui, r| music_keys(ui, r, t));
            } else {
                f.add(WAVE, |ui, r| ui.out.wave = Some((rect(r.x + 14.0, r.cy() - 10.0, 26.0, 20.0), music_color(st))));
            }
        }
        Pill::Timer => {
            let Some(t) = &st.timer else { return };
            let left = t.left().as_secs_f32();
            f.gap(10.0);
            f.add(28.0, |ui, r| {
                ui.p.ring(r.cx(), r.cy(), 12.0, 3.0, left / t.total.max(1) as f32, c.accent, c.track);
                ui.p.icon(if t.focus { g::FOCUS } else { g::TIMER }, r, 11.0, c.dim);
            });
            f.gap(10.0);
            f.sized(&countdown(left.ceil() as i64), &countdown(t.total), 15.0, 600, c.text);
            f.gap(8.0);
            f.text(
                if t.paused.is_some() {
                    tr("Paused")
                } else if t.focus {
                    tr("Focus")
                } else {
                    tr("Timer")
                },
                12.5,
                400,
                c.dim,
            );
            f.gap(10.0);
            f.add(30.0, |ui, r| {
                let r = r.center(30.0, 30.0);
                let (gl, l) = if t.paused.is_some() { (g::PLAY, tr("Resume")) } else { (g::PAUSE, tr("Pause")) };
                ui.icon_button(r, gl, l, Act::TimerPause);
            });
            f.gap(8.0);
        }
        Pill::Toast => {
            let Some(Toast { note: n, .. }) = &st.toast else { return };
            f.gap(16.0);
            f.add(32.0, |ui, r| match smooth_core::color::Color::parse(&n.body) {
                _ if !n.aumid.is_empty() || n.face.is_some() => ui.sender(n, r.center(34.0, 34.0)),
                Some(picked) => ui.p.fill(r.center(30.0, 30.0), 9.0, picked),
                None if n.app == smooth_core::APP => super::welcome::mark(ui, r.center(26.0, 26.0)),
                None => ui.p.icon(g::BELL, r, 20.0, c.dim),
            });
            f.gap(13.0);
            let body = n.body.replace('\n', " · ");
            let w = f.sh.measure(&n.title, 13.5, 600, None).0.max(f.sh.measure(&body, 12.5, 400, None).0).clamp(150.0, 330.0).ceil() + 2.0;
            f.add(w, |ui, r| {
                ui.text(if n.title.is_empty() { &n.app } else { &n.title }, rect(r.x, 11.0, r.w, 20.0), 13.5, 600, c.text);
                ui.text(if body.is_empty() { &n.app } else { &body }, rect(r.x, 31.0, r.w, 18.0), 12.5, 400, c.dim);
            });
            f.gap(8.0);
            f.add(30.0, |ui, r| {
                ui.icon_button(r.center(28.0, 28.0), g::CLOSE, tr("Dismiss"), Act::NoteDismiss(n.id));
            });
            f.gap(12.0);
        }
        Pill::Shot => {
            let Some((shot, item, place)) = st.shot.and_then(|s| Some((s, st.stash.get(s.id)?, shot_place(st)?))) else { return };
            f.gap(SHOT_GAP);
            f.add(place.w, |ui, r| {
                let r = r.center(place.w, place.h);
                match item.face().and_then(|p| st.icon(&format!("{}{p}", crate::icons::BIG))) {
                    Some(b) if !shot.away => {
                        ui.p.image(&b, r, SHOT_ROUND, 1.0);
                        ui.p.stroke(r, SHOT_ROUND, 1.0, c.line);
                    }
                    // Its place, until it is there.
                    _ => ui.p.fill(r, SHOT_ROUND, c.track),
                }
            });
            f.gap(11.0);
            let (title, sub) = (tr("Screenshot"), tr("Drag it anywhere"));
            let w = f.sh.measure(title, 13.0, 600, None).0.max(f.sh.measure(sub, 11.5, 400, None).0).ceil() + 2.0;
            f.add(w, |ui, r| {
                ui.text(title, rect(r.x, TEXT_Y, r.w, 18.0), 13.0, 600, c.text);
                ui.text(sub, rect(r.x, TEXT_Y + LINE, r.w, 16.0), 11.5, 400, c.dim);
            });
            f.gap(20.0);
        }
        Pill::Code => {
            let Some(k) = &st.code else { return };
            f.gap(18.0);
            f.icon(g::KEY, 14.0, c.dim);
            f.gap(9.0);
            f.text(&spaced(&k.digits), 16.0, 600, c.text);
            f.gap(10.0);
            f.icon(if k.copied { g::CHECK } else { g::COPY }, 14.0, if k.copied { c.good } else { c.dim });
            f.gap(18.0);
        }
        Pill::Volume => {
            let v = if st.sound.muted { 0.0 } else { st.sound.volume };
            f.gap(16.0);
            f.icon(volume_glyph(st), 16.0, c.text);
            f.gap(12.0);
            f.add(130.0, |ui, r| {
                let b = rect(r.x, r.cy() - 3.0, r.w, 6.0);
                ui.p.fill(b, 3.0, c.track);
                ui.p.fill(rect(b.x, b.y, (b.w * v).max(if v > 0.0 { 6.0 } else { 0.0 }), b.h), 3.0, c.accent);
            });
            f.gap(12.0);
            f.sized(&percent(v), "100%", 13.0, 600, c.text);
            f.gap(16.0);
        }
        Pill::Next(start, title) => {
            let min = (start - st.now + 59) / 60;
            f.gap(16.0);
            f.icon(g::CALENDAR, 15.0, c.accent);
            f.gap(10.0);
            let w = f.sh.measure(&title, 13.0, 600, None).0.min(210.0).ceil() + 1.0;
            f.add(w, |ui, r| ui.text(&title, r, 13.0, 600, c.text));
            f.gap(8.0);
            f.text(&if min > 0 { tr("in {}").replace("{}", &format!("{min} {}", tr("min"))) } else { tr("now").to_string() }, 12.5, 400, c.dim);
            f.gap(18.0);
        }
    }
}

/// Previous, play and next, in the see-through ink of the other marks, so that they take the colour of the glass. A
/// station has no way back, and its player says so.
fn music_keys(ui: &mut Ui, r: Rect, t: &smooth_platform::media::Track) {
    let [prev, play, next] = [8.0, 38.0, 68.0].map(|x| rect(r.x + x, r.cy() - 15.0, 30.0, 30.0));
    if t.can_prev {
        ui.icon_button(prev, g::PREV, tr("Previous"), Act::Media(Cmd::Prev));
    }
    let (glyph, label) = if t.playing { (g::PAUSE, tr("Pause")) } else { (g::PLAY, tr("Play")) };
    ui.icon_button(play, glyph, label, Act::Media(Cmd::Toggle));
    if t.can_next {
        ui.icon_button(next, g::NEXT, tr("Next"), Act::Media(Cmd::Next));
    }
}

/// `482913` → `482 913`.
pub fn spaced(d: &str) -> String {
    let n = d.chars().count();
    if n < 5 || d.contains(['-', ' ']) {
        return d.into();
    }
    d.chars().take(n / 2).chain([' ']).chain(d.chars().skip(n / 2)).collect()
}

/// A one-time code from a notification.
pub fn code(ui: &mut Ui) {
    let Some(k) = &ui.st.code else { return };
    let c = ui.c;
    let mut a = ui.p.area().inset(22.0, 20.0);
    let mut head = a.cut_top(22.0);
    ui.icon_button(head.cut_right(24.0), g::CLOSE, tr("Close"), Act::Close);
    ui.p.icon(g::KEY, head.cut_left(18.0), 14.0, c.dim);
    head.cut_left(8.0);
    ui.text(&tr("Code from {}").replace("{}", &k.from), head, 13.0, 400, c.dim);
    a.cut_top(16.0);
    let row = a.cut_top(60.0);
    let n = k.digits.chars().count();
    let half = if n >= 5 { n / 2 } else { n };
    let (w, gap, mid) = (((row.w - 16.0) / n as f32 - 6.0).min(48.0), 6.0, 14.0);
    let total = n as f32 * w + (n as f32 - 1.0) * gap + if half < n { mid - gap } else { 0.0 };
    let mut x = row.cx() - total / 2.0;
    for (i, ch) in k.digits.chars().enumerate() {
        let r = rect(x, row.y, w, row.h);
        ui.p.fill(r, 13.0, if k.copied { c.good.alpha(0.22) } else { c.card });
        ui.center(&ch.to_string(), r, 28.0, 600, if k.copied { c.good } else { c.text });
        x += w + if i + 1 == half { mid } else { gap };
    }
    let b = a.cut_bottom(38.0);
    let (gl, l) = if k.copied { (g::CHECK, tr("Copied")) } else { (g::COPY, tr("Copy")) };
    ui.button(b, Some(gl), l, if k.copied { Kind::Normal } else { Kind::Primary }, Act::CopyCode);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fluxer_requires_the_native_tray_owner_and_matches_only_its_own_capture() {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let mut icon = smooth_platform::tray::Icon::default();
        icon.tip = "Fluxer".into();
        icon.program = "FakeFluxer.exe".into();
        icon.image = Some(std::sync::Arc::new(smooth_platform::image::Pixels { w: 1, h: 1, bgra: vec![0; 4] }));
        st.tray.push(icon);
        assert_eq!(Client::Fluxer.shortcut(&st, true), None);
        st.tray[0].program = "Fluxer.exe".into();
        assert_eq!(Client::Fluxer.shortcut(&st, true), Some(Target::Tray(0)));
        st.in_use.microphone.push("recorder.exe".into());
        assert_eq!(Client::Fluxer.shortcut(&st, false), None);
        st.in_use.microphone.push(r"C:\Apps\FLUXER.exe".into());
        assert_eq!(Client::Fluxer.shortcut(&st, false), Some(Target::Tray(0)));
        assert_eq!(call_width(&st, false), 32.0);
        st.cfg.bar.call_controls = false;
        assert_eq!(Client::Fluxer.shortcut(&st, true), None);
    }

    #[test]
    fn call_controls_are_stable_and_mic_use_alone_does_not_mean_discord() {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let sh = smooth_compose::Gfx::fonts().unwrap();
        let ctx = Ctx { apps: 0, monitor: 0, w: 1920.0, h: 1080.0 };
        let privacy = |st: &State| size(st, &sh, ctx, Island::Privacy);
        assert_eq!(privacy(&st), (0.0, H));
        st.in_use.microphone.push("Recorder.exe".into());
        assert_eq!(privacy(&st), (0.0, H));
        st.discord = Some(smooth_platform::voice::Discord { window: 1, pid: 1, muted: false, deafened: false });
        let call = privacy(&st);
        assert_eq!(call, (VOICE_WIDTH + 12.0, H));
        st.discord.as_mut().unwrap().muted = true;
        st.discord.as_mut().unwrap().deafened = true;
        assert_eq!(privacy(&st), call);
        st.in_use.microphone.clear();
        assert_eq!(privacy(&st), call);
        st.cfg.bar.call_controls = false;
        assert_eq!(privacy(&st), (0.0, H));
    }

    #[test]
    fn call_targets_are_separate_even_with_concurrent_apps() {
        use smooth_platform::{voice, wins};
        use windows::Win32::System::WinRT::*;
        let _guard = crate::GRAPHICS_TEST.lock().unwrap();
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let gfx = smooth_compose::Gfx::new().unwrap();
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let ctx = Ctx { apps: 0, monitor: 0, w: 1920.0, h: 1080.0 };
        let show = |st: &State, which, compact| {
            let w = if compact { COMPACT } else { size(st, &gfx.shared, ctx, which).0 };
            let mut spots = vec![];
            gfx.offscreen(w as u32, H as u32, 1.0, |p| {
                let mut ui = Ui::new(p, st, ctx);
                draw(&mut ui, which);
                spots = ui.out.spots;
            })
            .unwrap();
            assert!(spots.iter().all(|s| s.r.x >= 0.0 && s.r.right() <= w));
            assert!(spots.windows(2).all(|a| a[0].r.right() <= a[1].r.x));
            spots
        };
        st.in_use.microphone.extend(["ms-teams.exe".into(), "Teamspeak.exe".into()]);
        st.in_use.camera.push("Camera.exe".into());
        st.discord = Some(voice::Discord { window: 1, pid: 1, muted: false, deafened: true });
        for (hwnd, exe) in [(2, "ms-teams.exe"), (3, "TeamSpeak.exe")] {
            st.wins.push(wins::Win { hwnd, pid: 42, exe: exe.into(), aumid: String::new(), title: String::new(), minimized: true, monitor: 0 });
        }
        let controls = show(&st, Island::Privacy, false);
        assert_eq!(controls.len(), 5);
        assert!(matches!(controls[0].act, Act::ShowDiscord));
        assert!(matches!(controls[1].act, Act::Voice(_, voice::Button::Mic)));
        assert!(matches!(controls[2].act, Act::Voice(_, voice::Button::Deafen)));
        assert!(matches!(controls[3].act, Act::Communication(Client::Teams, Target::Window(2, 42), false)));
        assert!(matches!(controls[4].act, Act::Communication(Client::TeamSpeak, Target::Window(3, 42), false)));
        assert!(matches!(show(&st, Island::Privacy, true)[0].act, Act::Toggle(What::Quick(Quick::Main))));
        assert!(matches!(controls[1].alt, Act::Open(What::Quick(Quick::Sound))));
    }

    #[test]
    fn show_desktop_is_a_button_without_a_panel() {
        use super::*;
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let st = State::new(Default::default(), look);
        assert!(matches!(whole(&st, Island::ShowDesktop), Some((_, Act::ShowDesktop))));
        let c = &st.pal;
        assert_eq!([0, 19, 20, 30, 31, 100].map(|p| cell_color(c, p)), [Some(c.bad), Some(c.bad), Some(c.warn), Some(c.warn), None, None]);
    }

    #[test]
    fn codes_are_split_in_half() {
        assert_eq!(super::spaced("482913"), "482 913");
        assert_eq!(super::spaced("1234"), "1234");
        assert_eq!(super::spaced("AB-12-CD"), "AB-12-CD");
    }
}
