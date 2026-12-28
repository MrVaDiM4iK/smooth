//! Files, text and whatever else is dragged onto the bar from other programs.
use crate::win::{push, Ev};
use smooth_platform::clipboard;
use smooth_platform::util::hwnd;
use std::cell::Cell;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::{GetClipboardFormatNameW, RegisterClipboardFormatW};
use windows::Win32::System::Memory::GlobalSize;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::*;

/// What is done with it at the place under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// It goes to the stash, if it is something to keep.
    Keep,
    /// The window of an app gets it, whatever it is.
    Give,
    /// An app is started with it, which takes files.
    Start,
    Nothing,
}
thread_local! {
    /// Windows wants to know at once, but only the interface can tell, a moment later. So this is its answer to the
    /// last move, and the point it was about. There is another one for as long as the button is held.
    static WANT: Cell<(Want, (i32, i32))> = const { Cell::new((Want::Keep, (0, 0))) };
}
pub fn want(w: Want, at: (i32, i32)) {
    WANT.set((w, at));
}

/// What is on the pointer, as far as that matters before it is let go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Freight {
    pub files: bool,
    /// The stash can keep it.
    pub keep: bool,
    /// Windows draws a picture of it on the pointer, over everything else.
    pub picture: bool,
}

/// One format of what was dropped. `index` counts files that are nowhere but in the program they come from, and is -1
/// for everything else.
#[derive(Clone, PartialEq)]
pub struct Part {
    pub format: u16,
    pub index: i32,
    pub data: Vec<u8>,
}
impl std::fmt::Debug for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}[{}]: {} bytes", self.format, self.index, self.data.len())
    }
}

/// What was dropped, copied out of the program it came from: some forget it as soon as the button is up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Load {
    pub files: Vec<String>,
    pub text: Option<String>,
    /// Everything there is, for the window of an app.
    pub all: Vec<Part>,
    /// What the other program allows to be done with it, as Windows has it (`DROPEFFECT`).
    pub allowed: u32,
}
impl Load {
    /// Nothing of it could be copied.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.text.is_none() && self.all.is_empty()
    }
}

/// How much is copied at most, and for how long: the program it comes from waits for us, and so does the bar.
const MOST: usize = 256 << 20;
const LONGEST: Duration = Duration::from_secs(3);
struct Budget {
    left: usize,
    until: Instant,
}
impl Budget {
    fn new() -> Budget {
        Budget { left: MOST, until: Instant::now() + LONGEST }
    }
    /// What a medium holds, if there is room for it.
    fn bytes(&mut self, m: &STGMEDIUM) -> Option<Vec<u8>> {
        let v = if Instant::now() < self.until { bytes(m, self.left)? } else { return None };
        self.left -= v.len();
        Some(v)
    }
}
/// These are about the picture on the pointer, which is gone by then.
const PICTURE: [&str; 11] = [
    "DragContext",
    "DragImageBits",
    "DragSourceHelperFlags",
    "DragWindow",
    "DropDescription",
    "ComputedDragImage",
    "DisableDragText",
    "InShellDragLoop",
    "IsShowingLayered",
    "IsShowingText",
    "UsingDefaultDragImage",
];

pub fn format(cf: u16, index: i32) -> FORMATETC {
    FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: index, tymed: (TYMED_HGLOBAL.0 | TYMED_ISTREAM.0) as u32 }
}
fn has(d: &IDataObject, cf: CLIPBOARD_FORMAT) -> bool {
    // Explorer says `S_FALSE` when it has none, which is no error either.
    unsafe { d.QueryGetData(&FORMATETC { tymed: TYMED_HGLOBAL.0 as u32, ..format(cf.0, -1) }) == S_OK }
}
/// Do something with one format of it while it is there.
fn with<T>(d: &IDataObject, cf: u16, index: i32, f: impl FnOnce(&STGMEDIUM) -> Option<T>) -> Option<T> {
    unsafe {
        let mut m = d.GetData(&format(cf, index)).ok()?;
        let v = f(&m);
        ReleaseStgMedium(&mut m);
        v
    }
}
fn global(m: &STGMEDIUM) -> Option<HGLOBAL> {
    if m.tymed == TYMED_HGLOBAL.0 as u32 {
        Some(unsafe { m.u.hGlobal })
    } else {
        None
    }
}
fn bytes(m: &STGMEDIUM, most: usize) -> Option<Vec<u8>> {
    unsafe {
        if let Some(g) = global(m) {
            return if GlobalSize(g) > most { None } else { clipboard::copy(g) };
        }
        let s = if m.tymed == TYMED_ISTREAM.0 as u32 { m.u.pstm.as_ref()? } else { return None };
        // Some leave it at its end.
        let _ = s.Seek(0, STREAM_SEEK_SET, None);
        let (mut out, mut some) = (vec![], vec![0u8; 1 << 16]);
        loop {
            let mut n = 0;
            s.Read(some.as_mut_ptr() as _, some.len() as u32, Some(&mut n)).ok().ok()?;
            if n == 0 {
                return Some(out);
            }
            out.extend_from_slice(some.get(..n as usize)?);
            if out.len() > most {
                return None;
            }
        }
    }
}

/// What a `FILEGROUPDESCRIPTORW` names: for each whether there is something in it, which folders do not have, and how large
/// all of them say they are.
/// `one` is the size of one name: the older kind of list has them in other letters.
fn promised(b: &[u8], one: usize) -> (Vec<bool>, u64) {
    let word = |at: usize| b.get(at..at + 4).map_or(0, |x| u32::from_le_bytes(x.try_into().unwrap()));
    let n = (word(0) as usize).min(b.len().saturating_sub(4) / one);
    let size = |i: usize| (word(4 + i * one + 64) as u64) << 32 | word(4 + i * one + 68) as u64;
    let told = |i: &usize| word(4 + i * one) & FD_FILESIZE.0 as u32 != 0;
    let folder = |i: usize| word(4 + i * one) & FD_ATTRIBUTES.0 as u32 != 0 && word(4 + i * one + 36) & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    ((0..n).map(|i| !folder(i)).collect(), (0..n).filter(told).map(size).fold(0, u64::saturating_add))
}

/// All of it that can be copied.
pub fn everything(d: &IDataObject) -> Vec<Part> {
    let (mut out, mut budget): (Vec<Part>, _) = (vec![], Budget::new());
    let [names, old_names, contents] = [CFSTR_FILEDESCRIPTORW, CFSTR_FILEDESCRIPTORA, CFSTR_FILECONTENTS].map(|n| unsafe { RegisterClipboardFormatW(n) } as u16);
    // Whether what is in the promised files could be had. There may be two lists of them, but there is only one answer.
    let mut had = None;
    let real = has(d, CF_HDROP);
    let Ok(list) = (unsafe { d.EnumFormatEtc(DATADIR_GET.0 as u32) }) else { return out };
    loop {
        let (mut one, mut n) = ([FORMATETC::default()], 0);
        if unsafe { list.Next(&mut one, Some(&mut n)) }.is_err() || n == 0 {
            break;
        }
        let f = one[0];
        if !f.ptd.is_null() {
            unsafe { CoTaskMemFree(Some(f.ptd as _)) };
        }
        let mut name = [0u16; 64];
        let n = unsafe { GetClipboardFormatNameW(f.cfFormat as u32, &mut name) }.max(0) as usize;
        let known = out.iter().any(|p| p.format == f.cfFormat);
        // Files that are on the disk need no copy of what is in them.
        let promise = [names, old_names, contents].contains(&f.cfFormat);
        if known || promise && real || f.cfFormat == contents || PICTURE.contains(&String::from_utf16_lossy(&name[..n]).as_str()) || f.tymed & (TYMED_HGLOBAL.0 | TYMED_ISTREAM.0) as u32 == 0 {
            continue;
        }
        let Some(data) = with(d, f.cfFormat, -1, |m| budget.bytes(m)) else { continue };
        if f.cfFormat == names || f.cfFormat == old_names {
            // All of them or none: a file that is named and then missing looks like one that was lost.
            if had.is_none() {
                let (list, size) = promised(&data, if f.cfFormat == names { size_of::<FILEDESCRIPTORW>() } else { size_of::<FILEDESCRIPTORA>() });
                let mut one = |i| Some(Part { format: contents, index: i, data: with(d, contents, i, |m| budget.bytes(m))? });
                let full = (0..).zip(list).filter(|f| f.1).map(|f| f.0);
                let all = (size <= MOST as u64).then(|| full.map(&mut one).collect::<Option<Vec<_>>>()).flatten();
                had = Some(all.is_some());
                out.extend(all.unwrap_or_default());
            }
            if had == Some(false) {
                continue;
            }
        }
        out.push(Part { format: f.cfFormat, index: -1, data });
    }
    out
}

fn load(d: &IDataObject, all: bool, allowed: DROPEFFECT) -> Load {
    let files = with(d, CF_HDROP.0, -1, |m| Some(clipboard::dropped(HDROP(global(m)?.0)))).unwrap_or_default();
    let text = if files.is_empty() { with(d, CF_UNICODETEXT.0, -1, |m| unsafe { clipboard::text_in(global(m)?) }) } else { None };
    Load { files, text, all: if all { everything(d) } else { vec![] }, allowed: allowed.0 & (DROPEFFECT_COPY | DROPEFFECT_LINK).0 }
}

#[implement(IDropTarget)]
struct Target {
    win: isize,
    freight: Cell<Freight>,
    /// Draws the dragged picture under the pointer, as Explorer does.
    helper: Option<IDropTargetHelper>,
}
impl Target {
    /// Of what the other program allows. Never to move it: nobody could tell it when that is done.
    fn effect(&self, allowed: DROPEFFECT) -> DROPEFFECT {
        let yes = match WANT.get().0 {
            Want::Keep => self.freight.get().keep,
            Want::Give => true,
            Want::Start => self.freight.get().files,
            Want::Nothing => false,
        };
        [DROPEFFECT_COPY, DROPEFFECT_LINK].into_iter().find(|e| yes && allowed.0 & e.0 != 0).unwrap_or(DROPEFFECT_NONE)
    }
    fn over(&self, pt: &POINTL) {
        push(Ev::Drag(self.win, Some((pt.x, pt.y)), self.freight.get()));
    }
}
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, out: *mut DROPEFFECT) -> Result<()> {
        let files = d.as_ref().is_some_and(|d| has(d, CF_HDROP));
        // What comes out of the stash is in there already.
        let keep = !crate::take::OURS.load(Relaxed) && (files || d.as_ref().is_some_and(|d| has(d, CF_UNICODETEXT)));
        let bits = CLIPBOARD_FORMAT(unsafe { RegisterClipboardFormatW(w!("DragImageBits")) } as u16);
        self.freight.set(Freight { files, keep, picture: d.as_ref().is_some_and(|d| has(d, bits)) });
        want(Want::Keep, (pt.x, pt.y));
        unsafe {
            *out = self.effect(*out);
            if let (Some(h), Some(d)) = (&self.helper, d.as_ref()) {
                let _ = h.DragEnter(hwnd(self.win), d, &POINT { x: pt.x, y: pt.y }, *out);
            }
        }
        self.over(pt);
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, out: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *out = self.effect(*out);
            if let Some(h) = &self.helper {
                let _ = h.DragOver(&POINT { x: pt.x, y: pt.y }, *out);
            }
        }
        self.over(pt);
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        if let Some(h) = &self.helper {
            unsafe {
                let _ = h.DragLeave();
            }
        }
        push(Ev::Drag(self.win, None, self.freight.get()));
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, out: *mut DROPEFFECT) -> Result<()> {
        let allowed = unsafe { *out };
        let mut effect = self.effect(allowed);
        if let (Some(h), Some(d)) = (&self.helper, d.as_ref()) {
            unsafe {
                let _ = h.Drop(d, &POINT { x: pt.x, y: pt.y }, effect);
            }
        }
        push(match d.as_ref().filter(|_| effect != DROPEFFECT_NONE) {
            Some(d) => {
                // Let go in the middle of a quick movement, it may be over something else than at the last answer.
                let (w, at) = WANT.get();
                let l = load(d, w == Want::Give || at != (pt.x, pt.y), allowed);
                if l.is_empty() {
                    effect = DROPEFFECT_NONE;
                }
                Ev::Drop(self.win, (pt.x, pt.y), l)
            }
            None => Ev::Drag(self.win, None, self.freight.get()),
        });
        unsafe { *out = effect };
        Ok(())
    }
}

/// Let things be dropped on a window.
pub fn accept(win: isize) {
    unsafe {
        let helper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
        let t: IDropTarget = Target { win, freight: Default::default(), helper }.into();
        let _ = RegisterDragDrop(hwnd(win), &t);
    }
}
pub fn refuse(win: isize) {
    unsafe {
        let _ = RevokeDragDrop(hwnd(win));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn promised_files_are_counted_and_measured() {
        assert_eq!(size_of::<FILEDESCRIPTORW>(), 592);
        use std::mem::offset_of;
        const W: usize = size_of::<FILEDESCRIPTORW>();
        assert_eq!((size_of::<FILEDESCRIPTORA>(), offset_of!(FILEDESCRIPTORA, dwFileAttributes), offset_of!(FILEDESCRIPTORA, nFileSizeLow)), (332, 36, 68));
        assert_eq!((offset_of!(FILEDESCRIPTORW, dwFileAttributes), offset_of!(FILEDESCRIPTORW, nFileSizeHigh), offset_of!(FILEDESCRIPTORW, nFileSizeLow)), (36, 64, 68));
        let mut b = 2u32.to_le_bytes().to_vec();
        for (flags, size) in [((FD_FILESIZE.0 | FD_ATTRIBUTES.0) as u32, 5u32), (0, 7)] {
            let at = b.len();
            b.resize(at + 592, 0);
            b[at..at + 4].copy_from_slice(&flags.to_le_bytes());
            b[at + 68..at + 72].copy_from_slice(&size.to_le_bytes());
        }
        assert_eq!(promised(&b, W), (vec![true, true], 5), "a size counts only if it is said to be one");
        assert_eq!(promised(&b[..700], W), (vec![true], 5), "cut off");
        b[40] = FILE_ATTRIBUTE_DIRECTORY.0 as u8;
        assert_eq!(promised(&b, W).0, [false, true], "there is nothing in a folder itself");
        assert_eq!((promised(&[], W), promised(&[255; 6], W)), ((vec![], 0), (vec![], 0)));
    }
}
