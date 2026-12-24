//! What is dropped on the window under Windows. winit takes only files that are
//! on a disk, but a browser hands over a picture as a name and its bytes. So this
//! takes winit's place, for files too.

use super::{
    BoardApp, Leaving, Notice,
    jobs::{Batch, Loose},
    lock,
};
use crate::host::Wake;
use eframe::egui_wgpu::wgpu::rwh::{HasWindowHandle, RawWindowHandle};
use refdesk_core::archive::MAX_MEDIA;
use refdesk_engine::assets::{ZIP_BYTES, ZIP_ENTRIES};
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    mem::ManuallyDrop,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
use windows::{
    Win32::{
        Foundation::{HWND, POINTL},
        Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY,
        System::{
            Com::{
                DVASPECT_CONTENT, FORMATETC, IDataObject, IStream, STGMEDIUM, STREAM_SEEK_SET,
                TYMED_HGLOBAL, TYMED_ISTREAM,
            },
            DataExchange::RegisterClipboardFormatW,
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{
                CF_DIB, CF_DIBV5, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
                DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium,
                RevokeDragDrop,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON},
            Shell::{
                CFSTR_FILECONTENTS, CFSTR_FILEDESCRIPTORW, DragQueryFileW, FD_ATTRIBUTES,
                FD_FILESIZE, FILEDESCRIPTORW, HDROP,
            },
        },
    },
    core::{HRESULT, PCWSTR, Ref, Result, implement, w},
};

/// Files are taken over on the window's thread, as the other program waits for
/// it and only that thread may ask. Nothing is decoded or written there.
#[derive(Debug, PartialEq)]
enum Found {
    Files(Vec<PathBuf>),
    Loose(Loose),
    TooMany,
    /// Only an address, text or something else that is no picture.
    Nothing,
}

/// What the window and its drop target share.
struct Door {
    /// Whether the window takes anything now.
    open: Cell<bool>,
    found: RefCell<Vec<Found>>,
    wake: Arc<Wake>,
}

pub(super) struct Drops {
    door: Rc<Door>,
    registered: bool,
}

impl Drops {
    pub(super) fn new(wake: Arc<Wake>) -> Self {
        Self {
            door: Rc::new(Door {
                open: Cell::new(false),
                found: RefCell::default(),
                wake,
            }),
            registered: false,
        }
    }

    fn target(&self) -> IDropTarget {
        let target = Target {
            door: self.door.clone(),
            effect: Cell::new(DROPEFFECT_NONE),
        };
        target.into()
    }

    /// Take winit's place, once there is a window.
    fn register(&mut self, frame: &eframe::Frame) {
        let handle = frame.window_handle().map(|h| h.as_raw());
        if !self.registered
            && let Ok(RawWindowHandle::Win32(handle)) = handle
        {
            self.registered = true;
            let window = HWND(handle.hwnd.get() as *mut _);
            // SAFETY: the live window of the frame being drawn, on its thread,
            // where winit has started OLE. winit takes the target away with it.
            let done = unsafe {
                let _ = RevokeDragDrop(window);
                RegisterDragDrop(window, &self.target())
            };
            if let Err(e) = done {
                eprintln!("Nothing can be dropped on this window: {e}");
            }
        }
    }
}

impl BoardApp {
    /// Take in what was dropped.
    pub(super) fn take_drops(&mut self, frame: &eframe::Frame) {
        self.drops.register(frame);
        let closing = matches!(self.leaving, Some(Leaving::Close)) || self.may_close;
        self.drops.door.open.set(!closing);
        let found = self.drops.door.found.take();
        for found in found {
            match found {
                Found::Files(paths) => self.dropped(paths),
                Found::Loose(loose) => {
                    let storage = lock(&self.board).storage.clone();
                    let batch = Batch {
                        loose,
                        ..Batch::of(Vec::new(), false)
                    };
                    self.add_batch(batch, storage);
                }
                Found::TooMany => self.notices.push(Notice::Text(
                    "Nothing was added. These are too many files at once.".into(),
                )),
                Found::Nothing => self
                    .toast
                    .show("Copy the picture instead and paste it here."),
            }
        }
    }
}

/// Not agile, so that it is only ever called on the window's thread.
#[implement(IDropTarget, Agile = false)]
struct Target {
    door: Rc<Door>,
    /// What the pointer says about the drag that is over the window.
    effect: Cell<DROPEFFECT>,
}

impl Target {
    /// Tell the other program what a drop here would do. `effect` comes with
    /// what it allows.
    ///
    /// # Safety
    /// `effect` is null or can be read and written.
    unsafe fn answer(&self, effect: *mut DROPEFFECT) -> DROPEFFECT {
        let ours = match self.door.open.get() {
            true => self.effect.get(),
            false => DROPEFFECT_NONE,
        };
        // SAFETY: as above.
        let Some(effect) = (unsafe { effect.as_mut() }) else {
            return DROPEFFECT_NONE;
        };
        // Never a move, after which the other program deletes its files.
        let allowed = [DROPEFFECT_COPY, DROPEFFECT_LINK];
        let first = allowed.into_iter().find(|e| effect.contains(*e));
        *effect = match ours {
            DROPEFFECT_NONE => DROPEFFECT_NONE,
            _ => first.unwrap_or(DROPEFFECT_NONE),
        };
        *effect
    }

    fn arrived(&self, found: Found) {
        if self.door.open.get() {
            self.door.found.borrow_mut().push(found);
            self.door.wake.now();
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.effect.set(match data.as_ref().is_some_and(offers) {
            true => DROPEFFECT_COPY,
            false => DROPEFFECT_NONE,
        });
        // SAFETY: OLE passes a place for the answer.
        unsafe { self.answer(effect) };
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        // SAFETY: as above.
        unsafe { self.answer(effect) };
        Ok(())
    }

    /// Also called in place of `Drop` when the pointer said no. Then the button
    /// is up, and without a word the person would wait for the picture.
    fn DragLeave(&self) -> Result<()> {
        // SAFETY: plain calls.
        let held = |key: i32| unsafe { GetAsyncKeyState(key) } < 0;
        if !held(VK_LBUTTON.0.into()) && !held(VK_RBUTTON.0.into()) {
            self.arrived(Found::Nothing);
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // SAFETY: as above.
        let taken = unsafe { self.answer(effect) } != DROPEFFECT_NONE;
        self.arrived(match data.as_ref() {
            Some(data) if taken => take(data),
            _ => Found::Nothing,
        });
        Ok(())
    }
}

/// A way in which programs offer things, by the number it has while Windows runs.
fn named(name: PCWSTR) -> u16 {
    // SAFETY: a text that ends in a zero.
    unsafe { RegisterClipboardFormatW(name) as u16 }
}

fn png() -> u16 {
    named(w!("PNG"))
}

fn format(format: u16, index: i32) -> FORMATETC {
    let stream = [png(), named(CFSTR_FILECONTENTS)].contains(&format);
    let tymed = match stream {
        true => TYMED_HGLOBAL.0 | TYMED_ISTREAM.0,
        false => TYMED_HGLOBAL.0,
    };
    FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: index,
        tymed: tymed as u32,
    }
}

/// Whether `take` would find something, without asking for any of the bytes.
fn offers(data: &IDataObject) -> bool {
    // SAFETY: a call to a live object with a valid format.
    let has = |f: u16| unsafe { data.QueryGetData(&format(f, -1)) } == HRESULT(0);
    has(CF_HDROP.0)
        || described(data).is_some_and(|files| !files.is_empty())
        || [png(), CF_DIBV5.0, CF_DIB.0].into_iter().any(has)
}

fn take(data: &IDataObject) -> Found {
    if let Some(files) = paths(data) {
        return Found::Files(files);
    }
    match described(data) {
        Some(files) if files.len() > ZIP_ENTRIES => return Found::TooMany,
        Some(files) if !files.is_empty() => return Found::Loose(contents(data, files)),
        _ => {}
    }
    let picture = |name: &str, bytes| Found::Loose(vec![(name.to_owned(), bytes)]);
    if let Some(medium) = Medium::get(data, png(), -1) {
        return picture("Picture.png", medium.bytes(MAX_MEDIA));
    }
    for f in [CF_DIBV5, CF_DIB] {
        if let Some(medium) = Medium::get(data, f.0, -1) {
            return picture("Picture.bmp", medium.bytes(MAX_MEDIA).and_then(bmp));
        }
    }
    Found::Nothing
}

/// Files that are on a disk.
fn paths(data: &IDataObject) -> Option<Vec<PathBuf>> {
    let medium = Medium::get(data, CF_HDROP.0, -1)?;
    if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
        return None;
    }
    // SAFETY: the medium holds the memory that its kind says, for as long as it
    // lives, and Windows reads the list.
    let files: Vec<PathBuf> = unsafe {
        let list = HDROP(medium.0.u.hGlobal.0);
        let count = DragQueryFileW(list, u32::MAX, None);
        let path = |n| {
            let mut path = vec![0; DragQueryFileW(list, n, None) as usize + 1];
            let length = DragQueryFileW(list, n, Some(&mut path)) as usize;
            OsString::from_wide(&path[..length]).into()
        };
        (0..count).map(path).collect()
    };
    (!files.is_empty()).then_some(files)
}

/// A file that is not on a disk, as the other program describes it.
struct Described {
    /// Its place among the others.
    index: i32,
    name: String,
    size: Option<u64>,
}

/// The files that come as names and bytes, without folders and links: browsers
/// describe a dragged address as a file with a link in it.
fn described(data: &IDataObject) -> Option<Vec<Described>> {
    const ONE: usize = size_of::<FILEDESCRIPTORW>();
    let list = Medium::get(data, named(CFSTR_FILEDESCRIPTORW), -1)?;
    let list = list.bytes(MAX_MEDIA).ok()?;
    let (count, list) = list.split_first_chunk::<4>()?;
    let count = u32::from_le_bytes(*count) as usize;
    let mut files = Vec::new();
    for (index, one) in list.chunks_exact(ONE).take(count).enumerate() {
        // SAFETY: as many bytes as it has, all of them numbers, at any address.
        let one: FILEDESCRIPTORW =
            unsafe { one.as_ptr().cast::<FILEDESCRIPTORW>().read_unaligned() };
        let says = |flag: i32| one.dwFlags & flag as u32 != 0;
        let folder = one.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        let name = one.cFileName;
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let name = String::from_utf16_lossy(&name[..end]);
        let link = Path::new(&name).extension();
        let link = link.is_some_and(|e| e.eq_ignore_ascii_case("url"));
        if link || says(FD_ATTRIBUTES.0) && folder {
            continue;
        }
        files.push(Described {
            index: index as i32,
            name,
            size: says(FD_FILESIZE.0)
                .then_some(u64::from(one.nFileSizeHigh) << 32 | u64::from(one.nFileSizeLow)),
        });
    }
    Some(files)
}

fn contents(data: &IDataObject, files: Vec<Described>) -> Loose {
    let kind = named(CFSTR_FILECONTENTS);
    let mut left = ZIP_BYTES;
    let mut read = |file: &Described| {
        let most = left.min(MAX_MEDIA);
        if file.size.is_some_and(|size| size > most) {
            return Err(TOO_LARGE.to_owned());
        }
        let medium = Medium::get(data, kind, file.index).ok_or(UNREAD)?;
        let mut bytes = medium.bytes(most)?;
        // Memory can be a little larger than what was put there.
        if let Some(size) = file.size
            && medium.0.tymed == TYMED_HGLOBAL.0 as u32
        {
            bytes.truncate(size as usize);
        }
        left -= bytes.len() as u64;
        Ok(bytes)
    };
    files
        .into_iter()
        .map(|file| {
            let bytes = read(&file);
            (file.name, bytes)
        })
        .collect()
}

const TOO_LARGE: &str = "it is too large";
const UNREAD: &str = "it could not be read";

/// Something handed over, which is given back when this is dropped.
struct Medium(STGMEDIUM);

impl Drop for Medium {
    fn drop(&mut self) {
        // SAFETY: it is ours, and nobody uses it after this.
        unsafe { ReleaseStgMedium(&mut self.0) }
    }
}

impl Medium {
    fn get(data: &IDataObject, kind: u16, index: i32) -> Option<Self> {
        // SAFETY: a call to a live object with a valid format.
        unsafe { data.GetData(&format(kind, index)) }.ok().map(Self)
    }

    /// A copy of at most `most` bytes, or why there is none.
    fn bytes(&self, most: u64) -> std::result::Result<Vec<u8>, String> {
        // SAFETY: the medium holds what its kind says for as long as it lives.
        unsafe {
            match self.0.tymed as i32 {
                kind if kind == TYMED_HGLOBAL.0 => {
                    let memory = self.0.u.hGlobal;
                    let size = GlobalSize(memory);
                    if size as u64 > most {
                        return Err(TOO_LARGE.into());
                    }
                    let start = GlobalLock(memory);
                    if start.is_null() {
                        return Err(UNREAD.into());
                    }
                    let bytes = std::slice::from_raw_parts(start.cast::<u8>(), size).to_vec();
                    let _ = GlobalUnlock(memory);
                    Ok(bytes)
                }
                kind if kind == TYMED_ISTREAM.0 => {
                    let stream: &ManuallyDrop<Option<IStream>> = &self.0.u.pstm;
                    read(stream.as_ref().ok_or(UNREAD)?, most)
                }
                _ => Err(UNREAD.into()),
            }
        }
    }
}

fn read(stream: &IStream, most: u64) -> std::result::Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut part = vec![0_u8; 1 << 16];
    // SAFETY: a live object, and room for as many bytes as are asked for.
    unsafe {
        // Some hand it over as they left it, at its end. Others cannot go back.
        let _ = stream.Seek(0, STREAM_SEEK_SET, None);
        loop {
            let mut count = 0;
            let done = stream.Read(
                part.as_mut_ptr().cast(),
                part.len() as u32,
                Some(&mut count),
            );
            if done.is_err() {
                return Err(UNREAD.into());
            }
            if count == 0 {
                return Ok(bytes);
            }
            bytes.extend_from_slice(&part[..part.len().min(count as usize)]);
            if bytes.len() as u64 > most {
                return Err(TOO_LARGE.into());
            }
        }
    }
}

/// A bitmap from memory as a file, which has 14 more bytes at the start.
fn bmp(bitmap: Vec<u8>) -> std::result::Result<Vec<u8>, String> {
    let number = |at: usize| {
        let four = bitmap.get(at..)?.first_chunk::<4>()?;
        Some(u32::from_le_bytes(*four))
    };
    let start = || {
        let header = number(0)?;
        let bits = number(12)? >> 16;
        // Three or four masks follow the oldest header; newer ones hold them.
        let masks = match (header, number(16)?) {
            (40, 3) => 12,
            (40, 6) => 16,
            _ => 0,
        };
        let colors = match number(32)? {
            0 if bits <= 8 => 1 << bits,
            colors => colors,
        };
        header
            .checked_add(masks)?
            .checked_add(colors.checked_mul(4)?)?
            .checked_add(14)
    };
    let start = start().ok_or(UNREAD)?;
    let size = u32::try_from(bitmap.len() + 14).map_err(|_| TOO_LARGE)?;
    let mut file = b"BM".to_vec();
    file.extend(size.to_le_bytes());
    file.extend([0; 4]);
    file.extend(start.to_le_bytes());
    file.extend(bitmap);
    Ok(file)
}

#[cfg(test)]
mod tests {
    //! The whole window, and another program made here that drags things over it.

    use super::super::{
        lock,
        tests::{app, board},
    };
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_core::{AssetKind, Assets, Shape};
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };
    use windows::{
        Win32::{
            Foundation::{DV_E_FORMATETC, E_NOTIMPL, HGLOBAL, S_FALSE, S_OK},
            System::{
                Com::{
                    IAdviseSink, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM_0,
                    StructuredStorage::CreateStreamOnHGlobal,
                },
                Memory::{GMEM_MOVEABLE, GlobalAlloc},
                Ole::{CF_UNICODETEXT, DROPEFFECT_MOVE},
            },
        },
        core::BOOL,
    };

    enum Thing {
        Memory(Vec<u8>),
        Stream(IStream),
    }

    /// What another program offers: format, place among the files, and data.
    #[implement(IDataObject)]
    struct Made(Vec<(u16, i32, Thing)>);

    impl Made {
        fn find(&self, asked: *const FORMATETC) -> Option<&Thing> {
            // SAFETY: only called with the formats above.
            let asked = unsafe { &*asked };
            let kind = |thing: &Thing| match thing {
                Thing::Memory(_) => TYMED_HGLOBAL.0 as u32,
                Thing::Stream(_) => TYMED_ISTREAM.0 as u32,
            };
            let fits = |(format, index, thing): &&(u16, i32, Thing)| {
                (*format, *index) == (asked.cfFormat, asked.lindex)
                    && asked.tymed & kind(thing) != 0
            };
            self.0.iter().find(fits).map(|(_, _, thing)| thing)
        }
    }

    impl IDataObject_Impl for Made_Impl {
        fn GetData(&self, asked: *const FORMATETC) -> Result<STGMEDIUM> {
            let (kind, u) = match self.find(asked).ok_or(DV_E_FORMATETC)? {
                Thing::Memory(bytes) => (
                    TYMED_HGLOBAL,
                    STGMEDIUM_0 {
                        hGlobal: memory(bytes),
                    },
                ),
                Thing::Stream(stream) => (
                    TYMED_ISTREAM,
                    STGMEDIUM_0 {
                        pstm: ManuallyDrop::new(Some(stream.clone())),
                    },
                ),
            };
            Ok(STGMEDIUM {
                tymed: kind.0 as u32,
                u,
                pUnkForRelease: ManuallyDrop::new(None),
            })
        }
        fn QueryGetData(&self, asked: *const FORMATETC) -> HRESULT {
            match self.find(asked) {
                Some(_) => S_OK,
                None => S_FALSE,
            }
        }
        fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
            E_NOTIMPL
        }
        fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumFormatEtc(&self, _: u32) -> Result<IEnumFORMATETC> {
            Err(E_NOTIMPL.into())
        }
        fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
            Err(E_NOTIMPL.into())
        }
        fn DUnadvise(&self, _: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
            Err(E_NOTIMPL.into())
        }
    }

    fn memory(bytes: &[u8]) -> HGLOBAL {
        // SAFETY: as many bytes as were asked for are written to it.
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
            let start = GlobalLock(memory).cast::<u8>();
            start.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            let _ = GlobalUnlock(memory);
            memory
        }
    }

    /// Left at its end, as some programs do.
    fn stream(bytes: &[u8]) -> Thing {
        // SAFETY: plain calls; the stream has memory of its own.
        unsafe {
            let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).unwrap();
            let mut count = 0;
            let done = stream.Write(bytes.as_ptr().cast(), bytes.len() as u32, Some(&mut count));
            assert_eq!((done, count as usize), (S_OK, bytes.len()));
            Thing::Stream(stream)
        }
    }

    fn in_memory(bytes: &[u8]) -> Thing {
        Thing::Memory(bytes.to_vec())
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// The list of files that comes with their contents.
    fn list(files: &[(&str, Option<u64>)]) -> (u16, i32, Thing) {
        let mut bytes = (files.len() as u32).to_le_bytes().to_vec();
        for (name, size) in files {
            let mut one = FILEDESCRIPTORW::default();
            let mut letters = [0; 260];
            letters[..name.encode_utf16().count() + 1].copy_from_slice(&wide(name));
            one.cFileName = letters;
            if let Some(size) = size {
                one.dwFlags = FD_FILESIZE.0 as u32;
                one.nFileSizeHigh = (size >> 32) as u32;
                one.nFileSizeLow = *size as u32;
            }
            // SAFETY: it is made of numbers without gaps.
            bytes.extend(unsafe {
                std::slice::from_raw_parts((&raw const one).cast::<u8>(), size_of_val(&one))
            });
        }
        (named(CFSTR_FILEDESCRIPTORW), -1, Thing::Memory(bytes))
    }

    fn content(index: i32, thing: Thing) -> (u16, i32, Thing) {
        (named(CFSTR_FILECONTENTS), index, thing)
    }

    fn files(paths: &[&Path]) -> (u16, i32, Thing) {
        // Where the names start, a point, a flag, and that letters are wide.
        let mut bytes: Vec<u8> = [20_u32, 0, 0, 0, 1].map(u32::to_le_bytes).concat();
        for path in paths {
            bytes.extend(
                wide(path.to_str().unwrap())
                    .iter()
                    .flat_map(|c| c.to_le_bytes()),
            );
        }
        bytes.extend([0, 0]);
        (CF_HDROP.0, -1, Thing::Memory(bytes))
    }

    fn address() -> (u16, i32, Thing) {
        let address = wide("https://example.com/a.png");
        let bytes = address.iter().flat_map(|c| c.to_le_bytes()).collect();
        (CF_UNICODETEXT.0, -1, Thing::Memory(bytes))
    }

    /// A PNG that is not like any other of these.
    fn picture(shade: u8) -> Vec<u8> {
        let picture = image::RgbaImage::from_pixel(8, 6, image::Rgba([shade, 0, 0, 255]));
        refdesk_render::png(&picture).unwrap()
    }

    const ANY: DROPEFFECT = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);
    const HINT: &str = "Copy the picture instead and paste it here.";

    struct Window {
        h: Harness<'static, BoardApp>,
        dir: tempfile::TempDir,
    }

    impl Window {
        fn new() -> Self {
            let (board, dir) = board();
            let mut h = app(board, &dir.path().join("live.sock"));
            h.step();
            Self { h, dir }
        }

        /// Drag it here and let go, as Windows does it, from a program that allows
        /// `effect`. What the pointer said.
        fn drag(&mut self, things: Vec<(u16, i32, Thing)>, allowed: DROPEFFECT) -> DROPEFFECT {
            let target = self.h.state().drops.target();
            let data: IDataObject = Made(things).into();
            let (keys, at) = (MODIFIERKEYS_FLAGS(0), POINTL::default());
            let (mut entered, mut over, mut dropped) = (allowed, allowed, allowed);
            // SAFETY: live objects, and places for the answers.
            unsafe {
                target.DragEnter(&data, keys, at, &mut entered).unwrap();
                target.DragOver(keys, at, &mut over).unwrap();
                assert_eq!(over, entered);
                match over {
                    DROPEFFECT_NONE => target.DragLeave().unwrap(),
                    _ => {
                        target.Drop(&data, keys, at, &mut dropped).unwrap();
                        assert_eq!(dropped, entered);
                    }
                }
            }
            self.h.step();
            self.settle();
            entered
        }

        fn settle(&mut self) {
            let limit = Instant::now() + Duration::from_secs(30);
            while self.h.state().adding.is_some() || !self.h.state().queued.is_empty() {
                assert!(Instant::now() < limit, "never added");
                thread::sleep(Duration::from_millis(1));
                self.h.step();
            }
            self.h.step();
        }

        /// The pictures that were added, as their names and files.
        fn added(&self) -> Vec<(String, Vec<u8>)> {
            let board = lock(&self.h.state().board);
            let pictures = board.doc.items.iter().filter_map(|i| match &i.shape {
                Shape::Image(p) => Some(p),
                _ => None,
            });
            let file = |key: &str| board.storage.bytes(AssetKind::Image, key).unwrap();
            pictures.map(|p| (p.name.clone(), file(&p.asset))).collect()
        }

        fn shows(&self, text: &str) -> bool {
            self.h.query_all_by_label_contains(text).next().is_some()
        }

        fn undo(&self) {
            lock(&self.h.state().board).history(false).unwrap();
        }
    }

    #[test]
    fn a_picture_dragged_out_of_a_browser_is_added() {
        let mut w = Window::new();
        let png = picture(1);
        // Chrome adds a link beside the picture, and Windows some room behind it.
        let longer = [&png[..], &[0; 5]].concat();
        for thing in [stream(&png), in_memory(&longer)] {
            let size = matches!(thing, Thing::Memory(_)).then_some(png.len() as u64);
            let things = vec![address(), list(&[("rose.png", size)]), content(0, thing)];
            assert_eq!(w.drag(things, ANY), DROPEFFECT_COPY);
            assert_eq!(w.added(), [("rose.png".to_owned(), png.clone())]);
            w.undo();
            assert_eq!(w.added(), []);
        }
        assert!(!w.shows(HINT) && !w.shows("Not added"));
    }

    #[test]
    fn several_files_are_one_step_and_their_names_lead_nowhere() {
        let mut w = Window::new();
        let names = [
            r"..\..\x.png",
            r"C:\x",
            "../x.png",
            "NUL.png",
            "a:b?.png",
            "..",
        ];
        let mut things = vec![list(&names.map(|n| (n, None)))];
        for n in 0..names.len() {
            things.push(content(n as i32, stream(&picture(n as u8))));
        }
        w.drag(things, ANY);
        let mut added = w.added();
        added.sort_by_key(|(_, file)| (0..6).position(|n| *file == picture(n)));
        let names: Vec<_> = added.iter().map(|(name, _)| name.as_str()).collect();
        let safe = ["x.png", "x", "x.png", "NUL.png", "a_b_.png", "Picture"];
        assert_eq!(names, safe);
        assert!(!w.shows("Not added"));
        w.undo();
        assert_eq!(w.added(), []);
    }

    #[test]
    fn files_from_the_explorer_come_first() {
        let mut w = Window::new();
        let (a, b) = (w.dir.path().join("a.png"), w.dir.path().join("é b.png"));
        fs::write(&a, picture(1)).unwrap();
        fs::write(&b, picture(2)).unwrap();
        let things = vec![
            list(&[("c.png", None)]),
            content(0, stream(&picture(3))),
            files(&[&a, &b]),
        ];
        assert_eq!(w.drag(things, ANY), DROPEFFECT_COPY);
        let expected = [("a.png", 1), ("é b.png", 2)];
        assert_eq!(w.added(), expected.map(|(n, s)| (n.to_owned(), picture(s))));
        assert!(a.exists() && b.exists());
    }

    #[test]
    fn an_address_is_refused_with_what_to_do_instead() {
        for link in [false, true] {
            let mut w = Window::new();
            let mut things = vec![address()];
            if link {
                things.push(list(&[("Roses.url", None)]));
                things.push(content(
                    0,
                    in_memory(b"[InternetShortcut]\r\nURL=https://a.b"),
                ));
            }
            assert_eq!(w.drag(things, ANY), DROPEFFECT_NONE);
            assert!(w.shows(HINT));
            assert_eq!(w.added(), []);
        }
    }

    #[test]
    fn what_is_too_large_or_too_many_is_left_out() {
        let mut w = Window::new();
        let endless = stream(b"");
        let Thing::Stream(long) = &endless else {
            unreachable!()
        };
        // SAFETY: a live object.
        unsafe { long.SetSize(MAX_MEDIA + 1) }.unwrap();
        let things = vec![
            list(&[
                ("says.png", Some(MAX_MEDIA + 1)),
                ("is.png", None),
                ("fine.png", None),
            ]),
            content(0, stream(&picture(1))),
            content(1, endless),
            content(2, stream(&picture(2))),
        ];
        w.drag(things, ANY);
        assert_eq!(w.added(), [("fine.png".to_owned(), picture(2))]);
        assert!(w.shows("says.png (it is too large); is.png (it is too large)"));

        let mut w = Window::new();
        w.drag(vec![list(&vec![("a.png", None); ZIP_ENTRIES + 1])], ANY);
        assert!(w.shows("These are too many files at once."));
        // A list that says it is longer than it is, and a file that is not there.
        let (format, index, Thing::Memory(mut short)) = list(&[("a.png", None)]) else {
            unreachable!()
        };
        short[..4].fill(0xff);
        w.drag(vec![(format, index, Thing::Memory(short))], ANY);
        assert!(w.shows("Not added: a.png (it could not be read)"));
        assert_eq!(w.added(), []);
    }

    #[test]
    fn a_picture_without_a_file_is_added() {
        // Two pixels side by side: red, and green that is half see-through.
        let mut newest = [124_u32, 2, 1].map(u32::to_le_bytes).concat();
        newest.extend([1, 0, 32, 0]);
        let masks = [0xff_0000_u32, 0xff00, 0xff, 0xff00_0000];
        newest.extend([3_u32, 8, 0, 0, 0, 0].map(u32::to_le_bytes).concat());
        newest.extend(masks.map(u32::to_le_bytes).concat());
        newest.resize(124, 0);
        newest.extend([0, 0, 255, 255, 0, 255, 0, 128]);
        // The same without transparency, in the oldest form, with and without masks.
        let mut plain = [40_u32, 2, 1].map(u32::to_le_bytes).concat();
        plain.extend([1, 0, 24, 0]);
        plain.resize(40, 0);
        plain.extend([0, 0, 255, 0, 255, 0, 0, 0]);
        let mut masked = newest[..40].to_vec();
        masked[0] = 40;
        masked.extend(masks[..3].iter().flat_map(|m| m.to_le_bytes()));
        masked.extend([0, 0, 255, 0, 0, 255, 0, 0]);
        // And as numbers of colors.
        let mut indexed = [40_u32, 2, 1].map(u32::to_le_bytes).concat();
        indexed.extend([1, 0, 8, 0]);
        indexed.resize(40, 0);
        for n in 0..256_u32 {
            indexed.extend(if n == 7 {
                [0, 0, 255, 0]
            } else {
                [0, 255, 0, 0]
            });
        }
        indexed.extend([7, 1, 0, 0]);
        for (format, bitmap, alpha) in [
            (CF_DIBV5, newest, 128),
            (CF_DIB, plain, 255),
            (CF_DIB, masked, 255),
            (CF_DIB, indexed, 255),
        ] {
            let mut w = Window::new();
            assert_eq!(
                w.drag(vec![(format.0, -1, Thing::Memory(bitmap))], ANY),
                DROPEFFECT_COPY
            );
            let added = w.added();
            assert_eq!(added.len(), 1);
            assert_eq!(added[0].0, "Picture.bmp");
            let drawn = image::load_from_memory(&added[0].1).unwrap().into_rgba8();
            assert_eq!(drawn.into_raw(), [255, 0, 0, 255, 0, 255, 0, alpha]);
        }
        let mut w = Window::new();
        w.drag(vec![(png(), -1, stream(&picture(4)))], ANY);
        assert_eq!(w.added(), [("Picture.png".to_owned(), picture(4))]);
        // Nonsense is a message, not the end of the window.
        w.drag(vec![(CF_DIB.0, -1, in_memory(&[255; 40]))], ANY);
        assert!(w.shows("Not added: Picture.bmp"));
    }

    #[test]
    fn nothing_is_taken_while_closing_or_by_a_move() {
        let mut w = Window::new();
        let things = || vec![list(&[("a.png", None)]), content(0, stream(&picture(1)))];
        assert_eq!(w.drag(things(), DROPEFFECT_MOVE), DROPEFFECT_NONE);
        assert!(w.shows(HINT));
        assert_eq!(w.drag(things(), DROPEFFECT_LINK), DROPEFFECT_LINK);
        assert_eq!(w.added().len(), 1);

        let mut w = Window::new();
        w.h.state_mut().may_close = true;
        w.h.step();
        assert_eq!(w.drag(things(), ANY), DROPEFFECT_NONE);
        assert!(w.added().is_empty() && !w.shows(HINT));
    }
}
