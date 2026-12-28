//! What is let go over the button of an app goes on to its window. A program takes such things only from the loop
//! Windows has for dragging. So that loop runs once more, without a button and without anything to see. Where the
//! pointer is it learns from messages, and those say that it is in the middle of the window; the real one stays where
//! it is. A program that can be dropped on understands that, and does not have to know about us.
use crate::drop::{format, Load, Part};
use crate::jobs::{Link, Msg};
use smooth_platform::util::{hwnd, id};
use smooth_platform::wins;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, IntersectRect, MonitorFromWindow, ScreenToClient, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// How long a window may take to be there after it was called.
const ARRIVE: Duration = Duration::from_millis(2500);
/// How long a place in it may take to say yes. Browsers and what is made of them ask the page first.
const ANSWER: Duration = Duration::from_millis(400);
/// Where in the window, one after the other: its middle, and where programs with several parts have the one that is
/// written in, or read.
const SPOTS: [(f32, f32); 4] = [(0.5, 0.5), (0.6, 0.85), (0.6, 0.3), (0.3, 0.5)];

/// A program that says nothing at all for this long hangs, or is busy with itself.
const SILENCE: Duration = Duration::from_millis(1500);
/// How long to wait while something else is being dragged. A person may be holding the next thing already.
const TURN: Duration = Duration::from_secs(30);
/// Windows does one such thing at a time.
static ONE: Mutex<()> = Mutex::new(());

/// Bring a window forward and drop something on it. The answer is `Msg::Handed`.
pub fn over(link: &Link, app: String, window: isize, load: Load) {
    let (me, name) = (link.clone(), app.clone());
    let run = move || unsafe {
        let ole = OleInitialize(None);
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let done = drop_on(window, load).unwrap_or(false);
        drop(one);
        me.send(Msg::Handed(name, done));
        // Last of all, because it waits for a program that hangs until that wakes up. The next ones must not.
        if ole.is_ok() {
            OleUninitialize();
        }
    };
    if std::thread::Builder::new().name("hand".into()).spawn(run).is_err() {
        link.send(Msg::Handed(app, false));
    }
}

unsafe fn drop_on(window: isize, load: Load) -> Result<bool> {
    unsafe {
        let allowed = DROPEFFECT(load.allowed);
        let data = parcel(load.all);
        // So that a call into a program that hangs can be given up.
        let _ = CoEnableCallCancellation(None);
        let (since, mut waited) = (Instant::now(), false);
        loop {
            wins::activate(window);
            let spots = arrive(window);
            if spots.is_empty() {
                return Ok(false);
            }
            let aim = Arc::new(Aim {
                window,
                owner: wins::root_owner(window),
                on: AtomicBool::new(true),
                at: AtomicUsize::new(0),
                spots,
                asked: AtomicBool::new(false),
                covered: AtomicBool::new(false),
                dropping: AtomicBool::new(false),
                heard: Mutex::new(Instant::now()),
            });
            if !aim.clone().start() {
                // Nobody would wake that loop, and it would never end.
                return Ok(false);
            }
            let source: IDropSource = Hand { aim: aim.clone(), since: Cell::new(None), yes: Cell::new(false), astray: Cell::new(false) }.into();
            let (mut effect, mut wait) = (DROPEFFECT_NONE, false);
            let r = loop {
                let r = DoDragDrop(&data, &source, allowed, &mut effect);
                // Windows says no before it has asked about anything if something else is being dragged, here or in any other program.
                // Nobody has been offered this yet, so it cannot arrive twice.
                if r.is_ok() || aim.asked.load(Relaxed) || since.elapsed() > TURN {
                    break r;
                }
                wait = true;
                aim.hear();
                std::thread::sleep(Duration::from_millis(10));
            };
            aim.on.store(false, Relaxed);
            // Whoever took hold of the next thing has clicked on another window, and that may be in front of this one now.
            if wait && !waited && aim.covered.load(Relaxed) {
                waited = true;
                continue;
            }
            return Ok(r == DRAGDROP_S_DROP && effect != DROPEFFECT_NONE);
        }
    }
}

/// The window at a point, or the main one if it is a dialog of it.
fn owner_at((x, y): (i32, i32)) -> isize {
    wins::root_owner(id(unsafe { WindowFromPoint(POINT { x, y }) }))
}
/// Wait until the window is there, stands still and answers. Says where in it something can be dropped.
unsafe fn arrive(window: isize) -> Vec<(i32, i32)> {
    let (w, since) = (hwnd(window), Instant::now());
    let mut was = RECT::default();
    while since.elapsed() < ARRIVE {
        let mut r = RECT::default();
        let there = unsafe { !IsIconic(w).as_bool() && IsWindowVisible(w).as_bool() && GetWindowRect(w, &mut r).is_ok() };
        if there && r == was && unsafe { SendMessageTimeoutW(w, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 200, None) }.0 != 0 {
            // Of a window that hangs over the edge of the screen, the part that can be seen. Coming back for the first time one says
            // that it is there while it still lies where the minimised ones are, far off every screen: nothing can be seen of that.
            let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let mut part = RECT::default();
            let seen = unsafe { GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut screen).as_bool() && IntersectRect(&mut part, &r, &screen.rcMonitor).as_bool() };
            if seen {
                let all = SPOTS.map(|(x, y)| (part.left + ((part.right - part.left) as f32 * x) as i32, part.top + ((part.bottom - part.top) as f32 * y) as i32));
                let own = |p: &&(i32, i32)| unsafe { GetAncestor(WindowFromPoint(POINT { x: p.0, y: p.1 }), GA_ROOT) } == w;
                // A dialog may be in front of it, and that is where a person would drop it too.
                let near = |p: &&(i32, i32)| owner_at(**p) == wins::root_owner(window);
                let free: Vec<_> = all.iter().filter(own).copied().collect();
                let free = if free.is_empty() { all.iter().filter(near).copied().collect() } else { free };
                if !free.is_empty() {
                    return free;
                }
            }
        }
        was = r;
        std::thread::sleep(Duration::from_millis(10));
    }
    vec![]
}

/// Windows only looks up from its loop when the mouse does something, and sends none of that to a thread in the background
/// without a button held down. So another thread keeps telling it where the pointer is supposed to be.
struct Aim {
    window: isize,
    owner: isize,
    on: AtomicBool,
    /// Which of the places it is at.
    at: AtomicUsize,
    spots: Vec<(i32, i32)>,
    /// The loop has begun.
    asked: AtomicBool,
    /// The window was not there any more when it did.
    covered: AtomicBool,
    /// The program has it now. What it does with it takes as long as it takes: it may have a question.
    dropping: AtomicBool,
    /// When the loop went on last.
    heard: Mutex<Instant>,
}
impl Aim {
    fn spot(&self) -> (i32, i32) {
        self.spots[self.at.load(Relaxed)]
    }
    /// Whether the window is still what is at that place. It can close or move at any time, and what is behind it must
    /// not get anything.
    fn holds(&self) -> bool {
        wins::exists(self.window) && owner_at(self.spot()) == self.owner
    }
    fn hear(&self) {
        *self.heard.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }
    fn start(self: Arc<Aim>) -> bool {
        let me = unsafe { GetCurrentThreadId() };
        let run = move || {
            while self.on.load(Relaxed) {
                let mut i = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
                unsafe {
                    // The window of that loop holds the mouse.
                    if GetGUIThreadInfo(me, &mut i).is_ok() && !i.hwndCapture.is_invalid() {
                        let (x, y) = self.spot();
                        let mut p = POINT { x, y };
                        let _ = ScreenToClient(i.hwndCapture, &mut p);
                        let at = (p.y as u16 as isize) << 16 | p.x as u16 as isize;
                        let _ = PostMessageW(Some(i.hwndCapture), WM_MOUSEMOVE, WPARAM(MK_LBUTTON.0 as usize), LPARAM(at));
                    }
                    let heard = *self.heard.lock().unwrap_or_else(|e| e.into_inner());
                    if heard.elapsed() > SILENCE && !self.dropping.load(Relaxed) {
                        // As long as this goes on nobody else can drag anything, anywhere.
                        let _ = CoCancelCall(me, 0);
                    }
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        };
        std::thread::Builder::new().name("aim".into()).spawn(run).is_ok()
    }
}

#[implement(IDropSource, IDropSourceNotify)]
struct Hand {
    aim: Arc<Aim>,
    /// When the program was first asked about this place.
    since: Cell<Option<Instant>>,
    /// The program takes it at this place.
    yes: Cell<bool>,
    /// Windows has found another window there than we had, in the moment between our look and its own.
    astray: Cell<bool>,
}
impl IDropSourceNotify_Impl for Hand_Impl {
    fn DragEnterTarget(&self, window: HWND) -> Result<()> {
        self.astray.set(wins::root_owner(id(window)) != self.aim.owner);
        Ok(())
    }
    fn DragLeaveTarget(&self) -> Result<()> {
        Ok(())
    }
}
impl IDropSource_Impl for Hand_Impl {
    /// Asked before every step, and only then the program is.
    fn QueryContinueDrag(&self, esc: BOOL, _: MODIFIERKEYS_FLAGS) -> HRESULT {
        let silent = self.aim.heard.lock().is_ok_and(|h| h.elapsed() > SILENCE);
        if silent {
            // Windows still tells it that this is over. The clock goes on, so that it does not wait as long again for that.
            return DRAGDROP_S_CANCEL;
        }
        self.aim.hear();
        let first = !self.aim.asked.swap(true, Relaxed);
        if !self.aim.holds() {
            self.aim.covered.store(first, Relaxed);
            return DRAGDROP_S_CANCEL;
        }
        if esc.as_bool() || self.astray.get() {
            return DRAGDROP_S_CANCEL;
        }
        if self.yes.replace(false) {
            self.aim.dropping.store(true, Relaxed);
            return DRAGDROP_S_DROP;
        }
        let since = self.since.get().unwrap_or_else(Instant::now);
        self.since.set(Some(since));
        if since.elapsed() > ANSWER {
            let next = self.aim.at.load(Relaxed) + 1;
            if next == self.aim.spots.len() {
                return DRAGDROP_S_CANCEL;
            }
            self.aim.at.store(next, Relaxed);
            self.since.set(Some(Instant::now()));
        }
        S_OK
    }
    fn GiveFeedback(&self, e: DROPEFFECT) -> HRESULT {
        self.yes.set(e != DROPEFFECT_NONE);
        S_OK
    }
}

/// The same again, as something that can be dragged. The object the shell has for this knows only one file of
/// several that are nowhere but in it.
#[implement(IDataObject)]
struct Parcel(Vec<Part>);
pub fn parcel(all: Vec<Part>) -> IDataObject {
    Parcel(all).into()
}
impl Parcel {
    fn find(&self, f: *const FORMATETC) -> Result<&Part> {
        let f = unsafe { f.as_ref() }.ok_or(E_POINTER)?;
        let part = self.0.iter().find(|p| p.format == f.cfFormat && (p.index == f.lindex || f.lindex == -1 && p.index == 0)).ok_or(DV_E_FORMATETC)?;
        if f.tymed & (TYMED_HGLOBAL.0 | TYMED_ISTREAM.0) as u32 == 0 {
            return Err(DV_E_TYMED.into());
        }
        Ok(part)
    }
}
impl IDataObject_Impl for Parcel_Impl {
    fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
        let p = self.find(f)?;
        unsafe {
            let g = GlobalAlloc(GMEM_MOVEABLE, p.data.len().max(1))?;
            let to = GlobalLock(g) as *mut u8;
            if to.is_null() {
                let _ = GlobalFree(Some(g));
                return Err(E_OUTOFMEMORY.into());
            }
            std::ptr::copy_nonoverlapping(p.data.as_ptr(), to, p.data.len());
            let _ = GlobalUnlock(g);
            if (*f).tymed & TYMED_HGLOBAL.0 as u32 != 0 {
                return Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: g }, ..Default::default() });
            }
            // The stream owns the memory from here on.
            let s = CreateStreamOnHGlobal(g, true).inspect_err(|_| {
                let _ = GlobalFree(Some(g));
            })?;
            s.SetSize(p.data.len() as u64)?;
            Ok(STGMEDIUM { tymed: TYMED_ISTREAM.0 as u32, u: STGMEDIUM_0 { pstm: std::mem::ManuallyDrop::new(Some(s)) }, ..Default::default() })
        }
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
        self.find(f).map_or_else(|e| e.code(), |_| S_OK)
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        if let Some(out) = unsafe { out.as_mut() } {
            out.ptd = std::ptr::null_mut();
        }
        DATA_S_SAMEFORMATETC
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumFormatEtc(&self, way: u32) -> Result<IEnumFORMATETC> {
        if way != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        // Of several files the first with anything in it stands for all; before it there may be folders.
        let first = |(i, p): &(usize, &Part)| self.0[..*i].iter().all(|q| q.format != p.format);
        let all: Vec<_> = self.0.iter().enumerate().filter(first).map(|(_, p)| format(p.format, -1)).collect();
        unsafe { SHCreateStdEnumFmtEtc(&all) }
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drop::everything;
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    #[test]
    fn what_was_dropped_is_the_same_when_it_arrives() {
        unsafe {
            let _ = OleInitialize(None);
            let names = RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORW) as u16;
            let contents = RegisterClipboardFormatW(CFSTR_FILECONTENTS) as u16;
            let part = |format: u16, index: i32, data: &[u8]| Part { format, index, data: data.to_vec() };
            // Two files that are nowhere but in the program they come from.
            let mut two = 2u32.to_le_bytes().to_vec();
            two.resize(4 + 2 * size_of::<FILEDESCRIPTORW>(), 0);
            let all = vec![part(CF_UNICODETEXT.0, -1, b"h\0i\0\0\0"), part(contents, 0, b"first"), part(contents, 1, b"second"), part(names, -1, &two)];
            let data = parcel(all.clone());
            assert_eq!(everything(&data), all);
            // Some ask only for a stream.
            let mut m = data.GetData(&FORMATETC { tymed: TYMED_ISTREAM.0 as u32, ..format(contents, 1) }).unwrap();
            let (mut b, mut n) = ([0u8; 16], 0);
            m.u.pstm.as_ref().unwrap().Read(b.as_mut_ptr() as _, 16, Some(&mut n)).unwrap();
            assert_eq!(&b[..n as usize], b"second");
            ReleaseStgMedium(&mut m);
            assert!(data.QueryGetData(&format(CF_HDROP.0, -1)).is_err());
            // A folder comes first and has nothing in it, but what is in the files is announced all the same.
            let mut names_of = two.clone();
            names_of[4] = FD_ATTRIBUTES.0 as u8;
            names_of[40] = 0x10;
            let with_folder = vec![part(contents, 1, b"second"), part(names, -1, &names_of)];
            assert_eq!(everything(&parcel(with_folder.clone())), with_folder);
            let list = parcel(with_folder).EnumFormatEtc(DATADIR_GET.0 as u32).unwrap();
            let (mut f, mut n) = ([FORMATETC::default(); 4], 0);
            let _ = list.Next(&mut f, Some(&mut n));
            assert_eq!(f[..n as usize].iter().map(|f| f.cfFormat).collect::<Vec<_>>(), [contents, names]);
            // One of the two cannot be had: then neither is named.
            let data = parcel(all.iter().filter(|p| p.index != 1).cloned().collect());
            assert_eq!(everything(&data), all[..1]);
        }
    }
}
