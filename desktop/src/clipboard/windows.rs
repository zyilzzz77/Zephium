//! The Win32 side: a thread that hears of every clipboard change, reading and
//! writing the clipboard, and which program a process is.
//!
//! The listener sleeps in its message loop between changes. It copies what it
//! needs and closes the clipboard at once: every other program waits while it
//! is open.

use std::sync::mpsc;
use std::time::Duration;

use windows::core::{w, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, EnumClipboardFormats,
    GetClipboardData, GetClipboardOwner, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    OpenClipboard, RegisterClipboardFormatW, RemoveClipboardFormatListener, SetClipboardData,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::DROPEFFECT_COPY;
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, EnumChildWindows, GetClassNameW, GetForegroundWindow,
    GetMessageW, GetWindowThreadProcessId, PostThreadMessageW, HWND_MESSAGE, MSG, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLIPBOARDUPDATE, WM_QUIT,
};

use super::picture::{is_picture_file, MAX_DECODED_BYTES, MAX_PNG_BYTES};
use super::source::{is_webview_host, Skip};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;
/// Waits between tries while another program holds the clipboard.
const BACKOFF_MS: [u64; 5] = [5, 10, 20, 40, 80];
/// A bitmap's header, masks and palette, over its pixels.
const DIB_OVERHEAD: usize = 4 * 1024;
const STOP_WITHIN: Duration = Duration::from_secs(1);

// ── Listener ────────────────────────────────────────────────────────────

/// A running listener. Dropping it does not stop the thread; `stop` does.
pub(super) struct Listener {
    thread: u32,
    finished: mpsc::Receiver<()>,
}

/// A window only messages reach, owned by the thread that made it.
struct MessageWindow(HWND);

impl MessageWindow {
    fn new() -> windows::core::Result<Self> {
        // SAFETY: a plain message-only window of a system class.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .map(Self)
    }
}

impl Drop for MessageWindow {
    fn drop(&mut self) {
        // SAFETY: destroyed by the thread that created it.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

impl Listener {
    /// Starts a thread calling `changed` after each clipboard change.
    pub(super) fn start(changed: impl FnMut() + Send + 'static) -> std::io::Result<Self> {
        let (ready, started) = mpsc::sync_channel(1);
        let (done, finished) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("zephium-clipboard".into())
            .spawn(move || {
                listen(changed, &ready);
                drop(ready);
                let _ = done.send(());
            })?;
        match started.recv() {
            Ok(Ok(thread)) => Ok(Self { thread, finished }),
            Ok(Err(error)) => Err(std::io::Error::other(error)),
            Err(_) => Err(std::io::Error::other("the clipboard listener ended early")),
        }
    }

    /// Ends the thread and waits for it to let go of the clipboard.
    pub(super) fn stop(self) {
        // SAFETY: posts to the thread's own queue, which exists since `start`.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        let _ = self.finished.recv_timeout(STOP_WITHIN);
    }
}

fn listen(mut changed: impl FnMut(), ready: &mpsc::SyncSender<windows::core::Result<u32>>) {
    let window = match MessageWindow::new() {
        Ok(window) => window,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    // SAFETY: registers this thread's live window; removed below.
    if let Err(error) = unsafe { AddClipboardFormatListener(window.0) } {
        let _ = ready.send(Err(error));
        return;
    }
    // SAFETY: a plain read of this thread's id.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    let mut message = MSG::default();
    // SAFETY: this thread's own queue and a live message record. Zero is
    // WM_QUIT and -1 a failure; either ends the loop.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        if message.message == WM_CLIPBOARDUPDATE {
            changed();
        }
    }
    // SAFETY: the window registered above, still live.
    let _ = unsafe { RemoveClipboardFormatListener(window.0) };
}

// ── Reading ─────────────────────────────────────────────────────────────

/// What a copy holds, as raw as the clipboard had it.
pub(super) enum Payload {
    Text(String),
    Png(Vec<u8>),
    Dib(Vec<u8>),
    File(std::path::PathBuf),
}

/// The clipboard, open until dropped.
struct Open;

impl Open {
    fn new(window: Option<HWND>) -> Result<Self, Skip> {
        for wait in BACKOFF_MS.into_iter().map(Some).chain([None]) {
            // SAFETY: opened on this thread and closed by `drop` on it.
            if unsafe { OpenClipboard(window) }.is_ok() {
                return Ok(Self);
            }
            if let Some(wait) = wait {
                std::thread::sleep(Duration::from_millis(wait));
            }
        }
        Err(Skip::Busy)
    }

    /// Copies one format of at most `max` bytes.
    fn bytes(&self, format: u32, max: usize) -> Result<Vec<u8>, Skip> {
        // SAFETY: the clipboard is open; the handle stays the clipboard's and
        // is only read, within its own size, while locked.
        unsafe {
            let handle = HGLOBAL(GetClipboardData(format).map_err(|_| Skip::Unsupported)?.0);
            let size = GlobalSize(handle);
            if size == 0 {
                return Err(Skip::Empty);
            }
            if size > max {
                return Err(Skip::TooLarge);
            }
            let data = GlobalLock(handle);
            if data.is_null() {
                return Err(Skip::Unsupported);
            }
            let bytes = std::slice::from_raw_parts(data.cast::<u8>(), size).to_vec();
            let _ = GlobalUnlock(handle);
            Ok(bytes)
        }
    }

    /// The path of a copied file, when exactly one was copied.
    fn single_file(&self) -> Option<std::path::PathBuf> {
        use std::os::windows::ffi::OsStringExt as _;
        // SAFETY: the clipboard is open and owns the drop handle; both calls
        // only read it, the second into a buffer of the length it named.
        unsafe {
            let drop = HDROP(GetClipboardData(CF_HDROP).ok()?.0);
            if DragQueryFileW(drop, u32::MAX, None) != 1 {
                return None;
            }
            let length = DragQueryFileW(drop, 0, None) as usize;
            let mut path = vec![0_u16; length + 1];
            let copied = DragQueryFileW(drop, 0, Some(&mut path)) as usize;
            path.truncate(copied.min(length));
            Some(std::ffi::OsString::from_wide(&path).into())
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: closes what `new` opened on this thread.
        let _ = unsafe { CloseClipboard() };
    }
}

fn registered(name: PCWSTR) -> u32 {
    // SAFETY: a static name; the same name always gives the same format.
    unsafe { RegisterClipboardFormatW(name) }
}

fn available(format: u32) -> bool {
    // SAFETY: a plain query that reads no content.
    format != 0 && unsafe { IsClipboardFormatAvailable(format) }.is_ok()
}

/// The mark on what the history itself put on the clipboard.
fn own_mark() -> u32 {
    registered(w!("Zephium Clipboard History"))
}

pub(super) fn sequence() -> u32 {
    // SAFETY: a plain counter read.
    unsafe { GetClipboardSequenceNumber() }
}

/// Whether the program that copied asked not to be recorded, from the formats
/// alone. A value that cannot be read counts as asking.
fn excluded(clipboard: &Open) -> bool {
    if available(registered(w!(
        "ExcludeClipboardContentFromMonitorProcessing"
    ))) || available(registered(w!("Clipboard Viewer Ignore")))
    {
        return true;
    }
    let allowed = registered(w!("CanIncludeInClipboardHistory"));
    available(allowed)
        && clipboard
            .bytes(allowed, 64)
            .map_or(true, |value| history_forbidden(&value))
}

fn history_forbidden(value: &[u8]) -> bool {
    value
        .first_chunk::<4>()
        .is_none_or(|value| u32::from_le_bytes(*value) == 0)
}

fn text_of(bytes: &[u8]) -> Result<String, Skip> {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    let text = String::from_utf16_lossy(&units);
    if text.trim().is_empty() {
        Err(Skip::Empty)
    } else if text.len() > zephium_store::clipboard::MAX_CLIPBOARD_TEXT_BYTES {
        Err(Skip::TooLarge)
    } else {
        Ok(text)
    }
}

/// Reads the copy `expected` numbers, after checking it may be read at all.
/// Text wins over the picture some programs add of it.
///
/// With `pictures_only` text is never read.
pub(super) fn read(expected: u32, pictures_only: bool) -> Result<Payload, Skip> {
    let clipboard = Open::new(None)?;
    // What was judged is what is read: a newer copy has its own notice.
    if sequence() != expected {
        return Err(Skip::Changed);
    }
    if available(own_mark()) {
        return Err(Skip::Own);
    }
    if excluded(&clipboard) {
        return Err(Skip::Excluded);
    }
    if !pictures_only && available(CF_UNICODETEXT) {
        // Two bytes a unit, a unit at least one byte of UTF-8, and the end.
        let max = zephium_store::clipboard::MAX_CLIPBOARD_TEXT_BYTES * 2 + 64;
        return text_of(&clipboard.bytes(CF_UNICODETEXT, max)?).map(Payload::Text);
    }
    for name in [w!("PNG"), w!("image/png")] {
        let format = registered(name);
        if available(format) {
            return clipboard.bytes(format, MAX_PNG_BYTES).map(Payload::Png);
        }
    }
    let bitmap = {
        let mut format = 0;
        loop {
            // SAFETY: the clipboard is open. The first bitmap listed is the
            // one the program gave; the system adds the others after it.
            format = unsafe { EnumClipboardFormats(format) };
            if matches!(format, 0 | CF_DIB | CF_DIBV5) {
                break format;
            }
        }
    };
    if bitmap != 0 {
        return clipboard
            .bytes(bitmap, MAX_DECODED_BYTES as usize + DIB_OVERHEAD)
            .map(Payload::Dib);
    }
    if available(CF_HDROP) {
        return clipboard
            .single_file()
            .filter(|path| is_picture_file(path))
            .map(Payload::File)
            .ok_or(Skip::Unsupported);
    }
    Err(Skip::Unsupported)
}

// ── Writing ─────────────────────────────────────────────────────────────

pub(super) enum Content<'a> {
    Text(&'a str),
    Picture {
        png: &'a [u8],
        dib: &'a [u8],
    },
    /// A file, as Explorer copies one: the list of its path alone.
    File(&'a [u8]),
}

/// Asks every clipboard history, this one and Windows' own, to leave the copy
/// out, and Windows not to send it to the person's other devices.
fn give_private() -> bool {
    let no = 0_u32.to_le_bytes();
    let excluded = give(
        registered(w!("ExcludeClipboardContentFromMonitorProcessing")),
        &[1],
    );
    let kept_out = give(registered(w!("CanIncludeInClipboardHistory")), &no);
    let kept_here = give(registered(w!("CanUploadToCloudClipboard")), &no);
    excluded && kept_out && kept_here
}

fn give(format: u32, bytes: &[u8]) -> bool {
    // SAFETY: fills a fresh block of exactly this size. The clipboard owns it
    // once SetClipboardData succeeds; until then it is freed here.
    unsafe {
        let Ok(block) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) else {
            return false;
        };
        let data = GlobalLock(block).cast::<u8>();
        if data.is_null() {
            let _ = GlobalFree(Some(block));
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
        let _ = GlobalUnlock(block);
        let given = SetClipboardData(format, Some(HANDLE(block.0))).is_ok();
        if !given {
            let _ = GlobalFree(Some(block));
        }
        given
    }
}

/// Replaces the clipboard with an entry, marked as the history's own. A
/// `private` one is on no history's record.
pub(super) fn write(content: &Content<'_>, private: bool) -> Result<(), Skip> {
    // The clipboard needs an owner to be filled.
    let window = MessageWindow::new().map_err(|_| Skip::Busy)?;
    let clipboard = Open::new(Some(window.0))?;
    // SAFETY: the clipboard is open for this thread's window.
    unsafe { EmptyClipboard() }.map_err(|_| Skip::Busy)?;
    // The mark goes first: a monitor must never see the content without it.
    let marked = give(own_mark(), &[1]) && (!private || give_private());
    if !marked {
        // SAFETY: as above. Nothing is offered that could be recorded.
        let _ = unsafe { EmptyClipboard() };
        return Err(Skip::Busy);
    }
    let given = match content {
        Content::Text(text) => {
            let units: Vec<u8> = text
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            give(CF_UNICODETEXT, &units)
        }
        // Pages take the PNG, desktop programs the bitmap.
        Content::Picture { png, dib } => {
            let png = give(registered(w!("PNG")), png);
            give(CF_DIB, dib) || png
        }
        Content::File(list) => {
            // Pasting copies the file; it is never moved from where it is.
            let copy = DROPEFFECT_COPY.0.to_le_bytes();
            give(CF_HDROP, list) && give(registered(w!("Preferred DropEffect")), &copy)
        }
    };
    drop(clipboard);
    given.then_some(()).ok_or(Skip::Busy)
}

// ── Programs ────────────────────────────────────────────────────────────

/// The program behind a window or process.
#[derive(Clone, Debug, Default)]
pub(super) struct Program {
    pub id: u32,
    /// The process of the application itself, which `id` may only work for.
    pub app: u32,
    pub path: Option<String>,
    /// It runs WebView2 pages, of this program or another.
    pub webview: bool,
    /// It was started by this program.
    pub child_of_ours: bool,
}

impl Program {
    pub(super) fn exe(&self) -> Option<String> {
        self.path.as_deref().and_then(super::source::file_name)
    }
}

fn process_of(window: HWND) -> Option<u32> {
    let mut id = 0;
    // SAFETY: reads which process owns a window; a gone window gives zero.
    unsafe { GetWindowThreadProcessId(window, Some(&mut id)) };
    (id != 0).then_some(id)
}

/// The process that made the current copy, and whether the clipboard named it
/// or it is only the one in front.
pub(super) fn owner() -> (Option<u32>, bool) {
    // SAFETY: plain reads of window handles.
    let (owner, front) = unsafe { (GetClipboardOwner().ok(), GetForegroundWindow()) };
    super::source::maker(&Screen, owner, (!front.is_invalid()).then_some(front))
}

/// The windows on this screen.
struct Screen;

impl super::source::Desktop for Screen {
    type Window = HWND;

    fn process_of(&self, window: HWND) -> Option<u32> {
        process_of(window)
    }

    fn exe_of(&self, process: u32) -> Option<String> {
        path_of(process).and_then(|path| super::source::file_name(&path))
    }

    fn inside(&self, window: HWND) -> Vec<(HWND, String)> {
        /// A frame has a handful; this only bounds what a program could add.
        const MOST: usize = 256;
        unsafe extern "system" fn visit(child: HWND, state: LPARAM) -> BOOL {
            // SAFETY: `state` is the live list below for the whole call.
            let found = unsafe { &mut *(state.0 as *mut Vec<(HWND, String)>) };
            let mut class = [0; 256];
            // SAFETY: the buffer's own length is passed along.
            let length = unsafe { GetClassNameW(child, &mut class) };
            let class = usize::try_from(length)
                .ok()
                .and_then(|length| class.get(..length))
                .map(String::from_utf16_lossy)
                .unwrap_or_default();
            found.push((child, class));
            BOOL::from(found.len() < MOST)
        }
        let mut found = Vec::new();
        // SAFETY: the callback and its list live until the call returns.
        let _ = unsafe {
            EnumChildWindows(
                Some(window),
                Some(visit),
                LPARAM(std::ptr::from_mut(&mut found) as isize),
            )
        };
        found
    }
}

fn path_of(id: u32) -> Option<String> {
    // SAFETY: a query-only handle, closed right after; the buffer's length is
    // passed in and the written length comes back.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let mut path = [0_u16; 1024];
        let mut length = path.len() as u32;
        let read = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        read.ok()?;
        String::from_utf16(path.get(..length as usize)?).ok()
    }
}

/// Every running process's parent.
fn parents() -> std::collections::HashMap<u32, u32> {
    let mut parents = std::collections::HashMap::new();
    // SAFETY: walks a private snapshot with a correctly sized record, then
    // closes it.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return parents;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut next = Process32FirstW(snapshot, &mut entry);
        while next.is_ok() {
            parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            next = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }
    parents
}

/// The program a process is. A page process of another application stands for
/// that application, which started it.
pub(super) fn program(id: u32) -> Program {
    let own = std::process::id();
    let path = path_of(id);
    let webview = |path: &Option<String>| {
        path.as_deref()
            .and_then(super::source::file_name)
            .is_some_and(|exe| is_webview_host(&exe))
    };
    if !webview(&path) {
        return Program {
            id,
            app: id,
            path,
            ..Program::default()
        };
    }
    let parents = parents();
    let mut at = id;
    for _ in 0..4 {
        let Some(parent) = parents.get(&at).copied().filter(|parent| *parent != 0) else {
            break;
        };
        if parent == own {
            return Program {
                id,
                app: id,
                path,
                webview: true,
                child_of_ours: true,
            };
        }
        at = parent;
        let parent_path = path_of(parent);
        if !webview(&parent_path) {
            return Program {
                id,
                app: parent,
                path: parent_path.or(path),
                webview: true,
                child_of_ours: false,
            };
        }
    }
    Program {
        id,
        app: id,
        path,
        webview: true,
        child_of_ours: false,
    }
}

/// What the Start menu calls the packaged app a process belongs to, in the
/// person's language. The file of one often describes itself by a code name.
pub(super) fn packaged_name(process: u32) -> Option<String> {
    use windows::Win32::Foundation::{ERROR_SUCCESS, RPC_E_CHANGED_MODE};
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};

    let mut model = [0_u16; 131];
    let mut length = model.len() as u32;
    // SAFETY: a query-only handle, closed right after; the buffer's length is
    // passed in and the written length, terminator included, comes back.
    let known = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let known =
            GetApplicationUserModelId(process, &mut length, Some(PWSTR(model.as_mut_ptr())));
        let _ = CloseHandle(process);
        known
    };
    if known != ERROR_SUCCESS {
        return None;
    }
    let model = String::from_utf16(model.get(..(length as usize).checked_sub(1)?)?).ok()?;
    // `Family_publisher!App`, which goes into a shell name as it is.
    let plain =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'!');
    if !model.bytes().all(plain) {
        return None;
    }
    // SAFETY: COM is balanced on this thread, and the name the shell allocated
    // is copied and freed once.
    unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if started.is_err() && started != RPC_E_CHANGED_MODE {
            return None;
        }
        let name = || -> windows::core::Result<Option<String>> {
            let item: IShellItem = SHCreateItemFromParsingName(
                &HSTRING::from(format!("shell:AppsFolder\\{model}")),
                None,
            )?;
            let name = item.GetDisplayName(SIGDN_NORMALDISPLAY)?;
            let text = name.to_string().ok();
            CoTaskMemFree(Some(name.0.cast()));
            Ok(text)
        };
        let name = name().ok().flatten();
        if started.is_ok() {
            CoUninitialize();
        }
        name
    }
}

/// What a program's file says it is.
pub(super) fn description(path: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    let path = HSTRING::from(path);
    // SAFETY: the version block is sized by the first call; every queried
    // pointer lies inside it and is read within the length returned with it.
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 || size > 1024 * 1024 {
            return None;
        }
        let mut block = vec![0_u8; size as usize];
        GetFileVersionInfoW(&path, None, size, block.as_mut_ptr().cast()).ok()?;
        let query = |name: &str| -> Option<(*const u16, usize)> {
            let mut value = std::ptr::null_mut();
            let mut length = 0;
            VerQueryValueW(
                block.as_ptr().cast(),
                &HSTRING::from(name),
                &mut value,
                &mut length,
            )
            .as_bool()
            .then_some((value.cast_const().cast::<u16>(), length as usize))
            .filter(|(value, length)| !value.is_null() && *length > 0)
        };
        let (languages, bytes) = query("\\VarFileInfo\\Translation")?;
        if bytes < 4 {
            return None;
        }
        let (language, codepage) = (
            languages.read_unaligned(),
            languages.add(1).read_unaligned(),
        );
        ["FileDescription", "ProductName"].iter().find_map(|field| {
            let (text, length) = query(&format!(
                "\\StringFileInfo\\{language:04x}{codepage:04x}\\{field}"
            ))?;
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
            let text = text.trim_end_matches('\0').trim().to_owned();
            (!text.is_empty()).then_some(text)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_may_forbid_history_with_a_zero() {
        assert!(history_forbidden(&0_u32.to_le_bytes()));
        assert!(!history_forbidden(&1_u32.to_le_bytes()));
        assert!(history_forbidden(&[1]), "an unreadable value is a no");
        assert!(history_forbidden(&[]));
    }

    #[test]
    fn copied_text_ends_at_its_terminator_and_blank_text_is_nothing() {
        let bytes =
            |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        assert_eq!(text_of(&bytes("teks ✓\0sisa")).unwrap(), "teks ✓");
        assert_eq!(text_of(&bytes("tanpa akhir")).unwrap(), "tanpa akhir");
        assert_eq!(text_of(&bytes(" \r\n\0")).err(), Some(Skip::Empty));
        assert_eq!(text_of(&[]).err(), Some(Skip::Empty));
        let long = "a".repeat(zephium_store::clipboard::MAX_CLIPBOARD_TEXT_BYTES + 1);
        assert_eq!(text_of(&bytes(&long)).err(), Some(Skip::TooLarge));
    }

    #[test]
    fn a_program_is_found_by_its_process() {
        let own = program(std::process::id());
        assert!(own.exe().unwrap().to_ascii_lowercase().ends_with(".exe"));
        assert!(!own.child_of_ours);
        assert_eq!(program(u32::MAX).path, None);
        let windows = std::env::var("SystemRoot").unwrap();
        let name = description(&format!("{windows}\\System32\\cmd.exe")).unwrap();
        assert!(!name.is_empty() && !name.contains('\\'));
        assert_eq!(description("C:\\missing\\none.exe"), None);
        assert_eq!(packaged_name(std::process::id()), None, "not a package");
        assert_eq!(packaged_name(u32::MAX), None);
    }

    /// Windows runs its Start menu as a packaged app, so there is one to ask.
    #[test]
    #[ignore = "requires an interactive Windows 11 desktop"]
    fn a_packaged_app_is_called_what_the_start_menu_calls_it() {
        let named: Vec<_> = parents()
            .into_keys()
            .filter_map(|id| Some((path_of(id)?, packaged_name(id)?)))
            .collect();
        assert!(!named.is_empty());
        for (path, name) in named {
            println!(
                "PACKAGED {} = {name}",
                super::super::source::file_name(&path).unwrap()
            );
            assert!(!name.trim().is_empty() && !name.contains(['\\', '!']));
        }
    }

    #[test]
    fn a_listener_starts_and_stops_without_a_copy() {
        for _ in 0..2 {
            let listener = Listener::start(|| {}).unwrap();
            let started = std::time::Instant::now();
            listener.stop();
            assert!(started.elapsed() < STOP_WITHIN);
        }
    }

    /// What the person had on the clipboard, put back when the check ends.
    struct Borrowed(Vec<(u32, Vec<u8>)>);
    impl Borrowed {
        fn take() -> Self {
            let clipboard = Open::new(None).ok().unwrap();
            let mut held = Vec::new();
            let mut format = 0;
            loop {
                format = unsafe { EnumClipboardFormats(format) };
                if format == 0 {
                    return Self(held);
                }
                // Not the handles to GDI objects, nor what an owner draws.
                if !matches!(format, 2 | 3 | 9 | 14 | 0x80..=0x8e | 0x300..=0x3ff) {
                    if let Ok(bytes) = clipboard.bytes(format, usize::MAX) {
                        held.push((format, bytes));
                    }
                }
            }
        }
    }
    impl Drop for Borrowed {
        fn drop(&mut self) {
            put(&self.0);
        }
    }

    fn put(items: &[(u32, Vec<u8>)]) {
        let window = MessageWindow::new().unwrap();
        let _clipboard = Open::new(Some(window.0)).ok().unwrap();
        unsafe { EmptyClipboard() }.unwrap();
        for (format, bytes) in items {
            give(*format, bytes);
        }
    }

    fn text(value: &str) -> (u32, Vec<u8>) {
        let units = value.encode_utf16().chain([0]);
        (CF_UNICODETEXT, units.flat_map(u16::to_le_bytes).collect())
    }

    #[test]
    #[ignore = "borrows the desktop's clipboard"]
    fn native_windows_clipboard_is_heard_judged_and_written() {
        let _borrowed = Borrowed::take();
        let (heard, changes) = mpsc::channel();
        let listener = Listener::start(move || {
            let _ = heard.send(sequence());
        })
        .unwrap();
        let next = || {
            let mut at = changes.recv_timeout(Duration::from_secs(5)).unwrap();
            while let Ok(later) = changes.recv_timeout(Duration::from_millis(150)) {
                at = later;
            }
            at
        };

        put(&[text("teks uji")]);
        let first = next();
        assert!(matches!(read(first, false), Ok(Payload::Text(value)) if value == "teks uji"));

        // Each mark alone keeps the text from being read.
        for (name, value) in [
            (w!("ExcludeClipboardContentFromMonitorProcessing"), 1_u32),
            (w!("Clipboard Viewer Ignore"), 1),
            (w!("CanIncludeInClipboardHistory"), 0),
        ] {
            put(&[
                text("rahasia"),
                (registered(name), value.to_le_bytes().to_vec()),
            ]);
            assert_eq!(read(next(), false).err(), Some(Skip::Excluded));
        }
        put(&[
            text("boleh"),
            (
                registered(w!("CanIncludeInClipboardHistory")),
                1_u32.to_le_bytes().to_vec(),
            ),
        ]);
        let allowed = next();
        assert!(matches!(read(allowed, false), Ok(Payload::Text(value)) if value == "boleh"));
        assert_eq!(read(first, false).err(), Some(Skip::Changed));
        // Where only pictures are asked for, text is not even read.
        assert_eq!(read(allowed, true).err(), Some(Skip::Unsupported));

        // The history's own writing is heard and left alone, in both forms.
        assert!(write(&Content::Text("dari riwayat"), false).is_ok());
        assert_eq!(read(next(), false).err(), Some(Skip::Own));
        let picture = super::super::picture::prepare(image::DynamicImage::new_rgb8(8, 6)).unwrap();
        let dib = super::super::picture::dib_of(&picture.png).unwrap();
        let both = Content::Picture {
            png: &picture.png,
            dib: &dib,
        };
        assert!(write(&both, false).is_ok());
        assert_eq!(read(next(), false).err(), Some(Skip::Own));
        assert!(available(registered(w!("PNG"))) && available(CF_DIB));

        // A bitmap from another program is the same picture.
        put(&[(CF_DIB, dib)]);
        let Ok(Payload::Dib(bytes)) = read(next(), false) else {
            panic!("a bitmap was expected");
        };
        let decoded = super::super::picture::decode_dib(&bytes).unwrap();
        let again = super::super::picture::prepare(decoded).unwrap();
        assert_eq!(again.digest, picture.digest);
        listener.stop();
    }
}
