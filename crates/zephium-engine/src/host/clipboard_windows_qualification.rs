//! Opt-in checks of the clipboard against real WebView2 controllers: that a
//! page takes text and pictures through the paste command, once, and which
//! process and privacy formats a page's own copy carries. They borrow the
//! desktop's clipboard and put back what it held; nothing of it is printed.
use super::qualification::{evaluate, pump, until, Host};
use serde_json::{json, Value};
use std::sync::mpsc;
use windows::core::HSTRING;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, GetClipboardOwner, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, ShowWindow, SW_SHOWNOACTIVATE,
};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
/// One opaque red pixel.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";

fn open() {
    for _ in 0..50 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the clipboard stayed busy");
}

fn read(format: u32) -> Option<Vec<u8>> {
    unsafe {
        let handle = HGLOBAL(GetClipboardData(format).ok()?.0);
        let size = GlobalSize(handle);
        let data = GlobalLock(handle);
        if data.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(data.cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(handle);
        Some(bytes)
    }
}

fn formats() -> Vec<u32> {
    let mut all = Vec::new();
    let mut format = 0;
    loop {
        format = unsafe { EnumClipboardFormats(format) };
        if format == 0 {
            return all;
        }
        all.push(format);
    }
}

fn write(items: &[(u32, Vec<u8>)]) {
    open();
    unsafe {
        EmptyClipboard().unwrap();
        for (format, bytes) in items {
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).unwrap();
            let data = GlobalLock(handle).cast::<u8>();
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
            let _ = GlobalUnlock(handle);
            if SetClipboardData(*format, Some(HANDLE(handle.0))).is_err() {
                let _ = GlobalFree(Some(handle));
            }
        }
        CloseClipboard().unwrap();
    }
}

/// What the person had on the clipboard, put back when the check ends.
struct Borrowed(Vec<(u32, Vec<u8>)>);
impl Borrowed {
    fn take() -> Self {
        open();
        let held = formats()
            .into_iter()
            // Handles to GDI objects, and formats their owner draws.
            .filter(|format| !matches!(format, 2 | 3 | 9 | 14 | 0x80..=0x8e | 0x300..=0x3ff))
            .filter_map(|format| Some((format, read(format)?)))
            .collect();
        unsafe { CloseClipboard() }.unwrap();
        Self(held)
    }
}
impl Drop for Borrowed {
    fn drop(&mut self) {
        write(&self.0);
    }
}

/// The same pixel as a bitmap.
fn bitmap() -> Vec<u8> {
    let header = [40_u32, 1, 1, 1 | 32 << 16, 0, 4, 0, 0, 0, 0];
    let mut dib: Vec<u8> = header.into_iter().flat_map(u32::to_le_bytes).collect();
    dib.extend([0, 0, 255, 255]);
    dib
}

fn registered(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) }
}

/// The names of the registered formats on the clipboard, and its owner.
fn describe() -> (Vec<String>, u32) {
    let mut owner = 0;
    if let Ok(window) = unsafe { GetClipboardOwner() } {
        unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
    }
    open();
    let names = formats()
        .into_iter()
        .map(|format| {
            let mut name = [0; 128];
            let length = unsafe { GetClipboardFormatNameW(format, &mut name) };
            match usize::try_from(length) {
                Ok(length) if length > 0 => String::from_utf16_lossy(&name[..length]),
                _ => format!("#{format}"),
            }
        })
        .collect();
    unsafe { CloseClipboard() }.unwrap();
    (names, owner)
}

pub(super) fn call(view: &WebView, method: &str, params: Value) {
    let (tx, rx) = mpsc::channel();
    let handler = webview2_com::CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
        move |status, _| {
            let _ = tx.send(status.is_ok());
            Ok(())
        },
    ));
    unsafe {
        view.webview()
            .CallDevToolsProtocolMethod(
                &HSTRING::from(method),
                &HSTRING::from(params.to_string()),
                &handler,
            )
            .unwrap();
    }
    let mut done = None;
    until(
        || {
            done = rx.try_recv().ok();
            done.is_some()
        },
        5,
    );
    assert_eq!(done, Some(true), "{method} was refused");
}

/// The production paste command, or another editing command sent its way.
fn command(view: &WebView, name: &str) {
    let mut event: Value = serde_json::from_str(super::super::clipboard::PASTE_COMMAND).unwrap();
    event["commands"] = json!([name]);
    call(view, "Input.dispatchKeyEvent", event);
}

fn process(view: &WebView) -> u32 {
    let mut id = 0;
    unsafe { view.webview().BrowserProcessId(&mut id) }.unwrap();
    id
}

/// The process that started `id`.
fn parent(id: u32) -> Option<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).unwrap();
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut next = Process32FirstW(snapshot, &mut entry);
        while next.is_ok() && entry.th32ProcessID != id {
            next = Process32NextW(snapshot, &mut entry);
        }
        let _ = windows::Win32::Foundation::CloseHandle(snapshot);
        next.is_ok().then_some(entry.th32ParentProcessID)
    }
}

const PAGE: &str = r#"<!doctype html><textarea id="t"></textarea><div id="e" contenteditable></div>
<input id="c" value="copied"><script>
window.seen=[];window.keys=0;
addEventListener('keydown',()=>{window.keys++},true);
addEventListener('paste',e=>window.seen.push({trusted:e.isTrusted,on:e.target.id||e.target.parentElement?.id,
 text:e.clipboardData.getData('text/plain'),files:[...e.clipboardData.files].map(f=>f.type)}),true);
</script>"#;

fn page(window: &Host, context: &mut wry::WebContext, private: bool) -> WebView {
    let view = WebViewBuilder::new_with_web_context(context)
        .with_html(PAGE)
        .with_visible(true)
        .with_incognito(private)
        .with_browser_accelerator_keys(false)
        .with_additional_browser_args(crate::network::browser_arguments())
        .build(window)
        .unwrap();
    until(
        || evaluate(&view, "document.readyState==='complete'&&!!window.seen") == true,
        10,
    );
    view
}

#[test]
#[ignore = "requires an interactive Windows desktop and installed WebView2; borrows the clipboard"]
fn native_windows_clipboard_paste_and_owner_probe() {
    use base64::Engine as _;
    unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
        .ok()
        .unwrap();
    }
    let _borrowed = Borrowed::take();
    let root = std::env::temp_dir().join(format!("zephium-clip-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let window = Host::new();
    let _ = unsafe { ShowWindow(window.0, SW_SHOWNOACTIVATE) };
    let mut context = wry::WebContext::new(Some(root.join("regular")));
    let view = page(&window, &mut context, false);

    let text: Vec<u8> = "teks uji ✓\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    write(&[(CF_UNICODETEXT, text)]);
    evaluate(&view, "document.getElementById('t').focus()");
    // The way back from a panel: chrome had the keyboard, the page keeps its field.
    unsafe {
        let _ = view.controller().MoveFocus(
            webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
        );
    }
    pump();
    command(&view, "paste");
    until(|| evaluate(&view, "seen.length") != 0, 5);
    let value = evaluate(&view, "document.getElementById('t').value");
    println!("CLIPBOARD text={}", evaluate(&view, "seen"));

    let png = base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .unwrap();
    write(&[(registered("PNG"), png), (CF_DIB, bitmap())]);
    evaluate(&view, "seen=[];document.getElementById('e').focus()");
    command(&view, "paste");
    until(|| evaluate(&view, "seen.length") != 0, 5);
    let picture = evaluate(&view, "seen");
    println!(
        "CLIPBOARD picture={picture} keys={}",
        evaluate(&view, "keys")
    );

    evaluate(&view, "document.getElementById('c').select()");
    command(&view, "copy");
    std::thread::sleep(std::time::Duration::from_millis(300));
    pump();
    let (names, owner) = describe();
    println!(
        "CLIPBOARD regular owner_is_browser={} formats={names:?}",
        owner == process(&view)
    );

    let mut private_context = wry::WebContext::new(Some(root.join("private")));
    let private = page(&window, &mut private_context, true);
    evaluate(&private, "document.getElementById('c').select()");
    command(&private, "copy");
    std::thread::sleep(std::time::Duration::from_millis(300));
    pump();
    let (private_names, private_owner) = describe();
    println!(
        "CLIPBOARD private owner_is_browser={} distinct={} formats={private_names:?}",
        private_owner == process(&private),
        process(&private) != process(&view)
    );

    assert_eq!(value, "teks uji ✓", "pasted once, into the focused field");
    assert_eq!(picture[0]["files"], json!(["image/png"]));
    assert_eq!(picture.as_array().map(Vec::len), Some(1));
    assert_eq!(picture[0]["trusted"], true);
    assert_eq!(owner, process(&view));
    assert_eq!(private_owner, process(&private));
    assert_ne!(process(&private), process(&view));
    // A page process whose view is gone is still known as one of ours.
    for view in [&view, &private] {
        assert_eq!(parent(process(view)), Some(std::process::id()));
    }
    drop(private);
    drop(view);
    let _ = std::fs::remove_dir_all(&root);
}

/// Places a caret can be, and pages that handle a paste themselves: an editor
/// as Slate or Docs is one, and a page that takes pictures anywhere as a chat
/// does.
const EDITORS: &str = r#"<!doctype html><textarea id="field"></textarea>
<input id="fixed" readonly value="x"><button id="none">b</button><div id="rich" contenteditable></div>
<div id="managed" contenteditable></div><div id="shadow"></div>
<iframe id="frame" srcdoc="<body contenteditable></body>"></iframe><script>
window.got=[];window.anywhere=false;
managed.addEventListener("paste",e=>{e.preventDefault();e.stopImmediatePropagation();
 got.push(e.clipboardData.files.length?"picture":e.clipboardData.getData("text/plain"))});
document.addEventListener("paste",e=>{if(anywhere)e.preventDefault()});
shadow.attachShadow({mode:"open"}).innerHTML="<textarea></textarea>";
frame.onload=()=>{window.framed=true};
</script>"#;

#[test]
#[ignore = "requires an interactive Windows desktop and installed WebView2; borrows the clipboard"]
fn native_windows_paste_outcome_probe() {
    use base64::Engine as _;
    unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
        .ok()
        .unwrap();
    }
    let _borrowed = Borrowed::take();
    let root = std::env::temp_dir().join(format!("zephium-paste-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let window = Host::new();
    let _ = unsafe { ShowWindow(window.0, SW_SHOWNOACTIVATE) };
    let mut context = wry::WebContext::new(Some(root.clone()));
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(EDITORS)
        .with_visible(true)
        .with_additional_browser_args(crate::network::browser_arguments())
        .build(&window)
        .unwrap();
    until(|| evaluate(&view, "window.framed===true") == true, 10);

    let text: Vec<u8> = "teks\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let picture = base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .unwrap();
    let put_text = || write(&[(CF_UNICODETEXT, text.clone())]);
    let put_picture = || write(&[(registered("PNG"), picture.clone()), (CF_DIB, bitmap())]);
    let paste_at = |focus: &str| {
        evaluate(&view, &format!("document.activeElement.blur();{focus}"));
        let (tx, rx) = mpsc::channel();
        super::super::clipboard::paste(
            &view.webview(),
            std::rc::Rc::new(|| true),
            Box::new(move |taken| {
                let _ = tx.send(taken);
            }),
        );
        let mut taken = None;
        until(
            || {
                taken = rx.try_recv().ok();
                taken.is_some()
            },
            5,
        );
        taken.unwrap()
    };

    put_text();
    assert!(paste_at("field.focus()"), "a plain field");
    assert_eq!(evaluate(&view, "field.value"), "teks");
    assert!(
        paste_at("field.focus();field.select()"),
        "the same over itself is still a paste"
    );
    assert!(paste_at("rich.focus()"), "an editable element");
    assert!(paste_at("managed.focus()"), "an editor of its own");
    assert!(
        paste_at("shadow.shadowRoot.firstChild.focus()"),
        "a shadow root"
    );
    assert!(
        paste_at("frame.focus();frame.contentDocument.body.focus()"),
        "a frame of the same site"
    );
    // Nowhere to put it: the person is told to paste it themselves.
    assert!(!paste_at("none.focus()"), "a button");
    assert!(!paste_at("fixed.focus()"), "a field that cannot be changed");
    assert!(!paste_at(""), "nothing has the caret");

    put_picture();
    assert!(!paste_at("field.focus()"), "a plain field takes no picture");
    assert!(paste_at("rich.focus()"), "an editable element does");
    assert!(paste_at("managed.focus()"));
    assert!(paste_at("anywhere=true"), "a page that takes one anywhere");
    assert_eq!(evaluate(&view, "got"), json!(["teks", "picture"]));
    // Nothing of the watching is left for the page to see.
    assert_eq!(evaluate(&view, "typeof pasted"), "undefined");

    drop(view);
    drop(context);
    drop(window);
    let _ = std::fs::remove_dir_all(&root);
}
