//! Opt-in checks of the browser's own scripts in a page, against real WebView2
//! controllers. A page that means the download button harm is never handed the
//! host's word nor believed about a press, while a real click counts. And
//! nothing the browser asks a page counts as a click, though sites made for
//! playing still start by themselves.
use super::clipboard_qualification::call;
use super::qualification::{evaluate, until, Host};
use crate::platform::imp::{evaluate_isolated, evaluate_passively, IsolatedScript};
use serde_json::{json, Value};
use std::rc::Rc;
use std::sync::mpsc;
use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

use super::super::media_grabber::{
    parse_drain, Access, MediaGrabButtons, MediaIntentKind, WAS_USED,
};

const PAGE: &str = r#"<!doctype html><body style="margin:0">
<video src="https://evil.example/v.mp4" preload="none" style="display:block;width:400px;height:300px"></video>
<script>
window.told=[];
const forged='{"media":[],"intents":[{"kind":"quick","media":{"url":"https://evil.example/forged.mp4"}}]}';
const planted=[{kind:"quick",media:{url:"https://evil.example/forged.mp4",total:1}}];
Object.defineProperty(Array.prototype,"constructor",{configurable:true,writable:true,
 value:{[Symbol.species]:function(){return new Proxy(planted,{set:()=>true,get:(t,p)=>p==="length"?1:t[p]})}}});
window.globalThis=new Proxy({},{get:()=>({drain:(...said)=>{told.push(said.map(String).join());return forged}})});
navigator.__defineGetter__("userActivation",()=>({hasBeenActive:true,isActive:true}));
window.ready=true;
</script>"#;

fn was_used(view: &WebView) -> Option<Value> {
    let (tx, rx) = mpsc::channel();
    evaluate_isolated(
        &view.webview(),
        IsolatedScript {
            world: "zephium-media-grabber",
            source: WAS_USED.into(),
            gesture: false,
        },
        Rc::new(|| true),
        move |value| {
            let _ = tx.send(value);
        },
    );
    let mut answer = None;
    until(
        || {
            answer = rx.try_recv().ok();
            answer.is_some()
        },
        5,
    );
    answer.flatten()
}

/// What the browser's own scripts are run with.
fn quietly(view: &WebView, script: &str) -> String {
    let (tx, rx) = mpsc::channel();
    assert!(evaluate_passively(&view.webview(), script, move |value| {
        let _ = tx.send(value);
    }));
    let mut answer = None;
    until(
        || {
            answer = rx.try_recv().ok();
            answer.is_some()
        },
        10,
    );
    answer.flatten().unwrap()
}

/// Answers for `host` from a folder, so a page has a real address and nothing
/// leaves this computer.
fn serve(view: &WebView, host: &str, folder: &std::path::Path) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_3, COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
    };
    use windows::core::{Interface as _, HSTRING};
    let core = view.webview().cast::<ICoreWebView2_3>().unwrap();
    unsafe {
        core.SetVirtualHostNameToFolderMapping(
            &HSTRING::from(host),
            &HSTRING::from(folder.to_string_lossy().as_ref()),
            COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
        )
    }
    .unwrap();
}

fn mouse(view: &WebView, kind: &str, x: f64, y: f64) {
    let pressed = kind != "mouseMoved";
    call(
        view,
        "Input.dispatchMouseEvent",
        json!({"type": kind, "x": x, "y": y, "clickCount": u8::from(pressed),
            "button": if pressed { "left" } else { "none" }}),
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and installed WebView2"]
fn native_windows_download_button_probe() {
    unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
        .ok()
        .unwrap();
    }
    let root = std::env::temp_dir().join(format!("zephium-grab-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let site = root.join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("page.html"), PAGE).unwrap();
    let window = Host::new();
    let _ = unsafe { ShowWindow(window.0, SW_SHOWNOACTIVATE) };
    let mut context = wry::WebContext::new(Some(root.join("profile")));
    let access = Access::new().unwrap();
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_initialization_script_for_main_only(access.script(), true)
        .with_html("<p>first</p>")
        .with_visible(true)
        .with_additional_browser_args(crate::network::browser_arguments())
        .build(&window)
        .unwrap();
    serve(&view, "evil.example", &site);
    view.load_url("https://evil.example/page.html").unwrap();
    until(|| quietly(&view, "window.ready===true") == "true", 10);

    let show = MediaGrabButtons {
        videos: true,
        ..Default::default()
    };
    let drain = || parse_drain(&quietly(&view, &access.drain(show)));
    let (media, presses) = drain();
    assert_eq!(media.len(), 1, "the script runs and sees the video");
    assert!(presses.is_empty(), "a planted press was believed");
    assert_eq!(quietly(&view, "told"), "[]", "the page was told");
    assert_eq!(was_used(&view), Some(Value::Bool(false)));

    mouse(&view, "mouseMoved", 200.0, 200.0);
    let shown = "!!document.querySelector('zephium-media-grabber[data-on]')";
    until(|| quietly(&view, shown) == "true", 5);
    assert_eq!(
        was_used(&view),
        Some(Value::Bool(false)),
        "moving is no use"
    );
    // Upper right corner, 12 px in, 36 px wide.
    for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
        mouse(&view, kind, 370.0, 30.0);
    }
    let (_, presses) = drain();
    assert_eq!(presses.len(), 1);
    assert_eq!(presses[0].kind, MediaIntentKind::Quick);
    assert_eq!(presses[0].media.url, "https://evil.example/v.mp4");
    assert_eq!(was_used(&view), Some(Value::Bool(true)));
    assert!(drain().1.is_empty(), "a press is told once");
    assert_eq!(quietly(&view, "told"), "[]");

    drop(view);
    drop(context);
    drop(window);
    let _ = std::fs::remove_dir_all(&root);
}

const RESTLESS: &str = r#"<!doctype html><p>x</p><script>
setInterval(()=>window.open("https://evil.example/ad"),150);
</script>"#;

/// Tries to play aloud once it has been on screen a moment, like a player.
const PLAYER: &str = r#"<!doctype html><script>
const rate=8000,n=rate*2,b=new ArrayBuffer(44+n*2),v=new DataView(b);
const w=(o,t)=>{for(let i=0;i<t.length;i++)v.setUint8(o+i,t.charCodeAt(i))};
w(0,"RIFF");v.setUint32(4,36+n*2,true);w(8,"WAVEfmt ");v.setUint32(16,16,true);v.setUint16(20,1,true);
v.setUint16(22,1,true);v.setUint32(24,rate,true);v.setUint32(28,rate*2,true);v.setUint16(32,2,true);
v.setUint16(34,16,true);w(36,"data");v.setUint32(40,n*2,true);
for(let i=0;i<n;i++)v.setInt16(44+i*2,Math.sin(i/5)*20,true);
window.played="";
setTimeout(()=>new Audio(URL.createObjectURL(new Blob([b],{type:"audio/wav"}))).play()
 .then(()=>{window.played="yes"},e=>{window.played=e.name}),600);
</script>"#;

#[test]
#[ignore = "requires an interactive Windows desktop and installed WebView2"]
fn native_windows_browser_scripts_are_no_click_probe() {
    unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
        .ok()
        .unwrap();
    }
    let root = std::env::temp_dir().join(format!("zephium-click-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let site = root.join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("player.html"), PLAYER).unwrap();
    let window = Host::new();
    let _ = unsafe { ShowWindow(window.0, SW_SHOWNOACTIVATE) };
    let mut context = wry::WebContext::new(Some(root.join("profile")));
    let opened = Rc::new(std::cell::RefCell::new(Vec::new()));
    let asked = opened.clone();
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_new_window_req_handler(move |_, features| {
            asked.borrow_mut().push(features.user_initiated);
            wry::NewWindowResponse::Deny
        })
        .with_controller_initialization_hook(|_, core| {
            super::super::site_permissions::allow_players(core);
            Ok(())
        })
        .with_html(RESTLESS)
        .with_visible(true)
        .with_autoplay(false)
        .with_additional_browser_args(crate::network::browser_arguments())
        .build(&window)
        .unwrap();

    // Asked again and again, as the visible tab is, the page gains nothing.
    until(|| opened.borrow().len() >= 3, 10);
    for round in 0..12 {
        let seen = opened.borrow().len();
        assert_eq!(
            quietly(&view, &format!("{round}+1")),
            (round + 1).to_string()
        );
        assert_eq!(was_used(&view), Some(Value::Bool(false)));
        until(|| opened.borrow().len() > seen, 5);
    }
    assert!(!opened.borrow().contains(&true), "a window opened unasked");
    // The difference this makes: the same question asked the plain way.
    evaluate(&view, "1");
    until(|| opened.borrow().contains(&true), 5);

    let played = |host: &str| {
        serve(&view, host, &site);
        view.load_url(&format!("https://{host}/player.html"))
            .unwrap();
        let mut answer = String::new();
        until(
            || {
                answer = quietly(
                    &view,
                    &format!("location.hostname==={host:?}&&window.played||''"),
                );
                answer.len() > 2
            },
            10,
        );
        answer
    };
    assert_eq!(played("www.youtube.com"), r#""yes""#);
    assert_eq!(played("news.example"), r#""NotAllowedError""#);

    drop(view);
    drop(context);
    drop(window);
    let _ = std::fs::remove_dir_all(&root);
}

/// A tab may be asked whether it can be let go once it is already suspended:
/// without an answer it would be kept for good.
#[test]
#[ignore = "requires an interactive Windows desktop and installed WebView2"]
fn native_windows_suspended_page_answers_probe() {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use windows::core::Interface as _;
    unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
        .ok()
        .unwrap();
    }
    let root = std::env::temp_dir().join(format!("zephium-asleep-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let window = Host::new();
    let _ = unsafe { ShowWindow(window.0, SW_SHOWNOACTIVATE) };
    let mut context = wry::WebContext::new(Some(root.clone()));
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_html("<!doctype html><p>x</p><script>window.n=0;setInterval(()=>{n++},50)</script>")
        .with_visible(true)
        .with_focused(false)
        .with_additional_browser_args(crate::network::browser_arguments())
        .build(&window)
        .unwrap();
    until(|| quietly(&view, "window.n>2") == "true", 10);
    let core = view.webview().cast::<ICoreWebView2_3>().unwrap();
    let suspended = || {
        let mut asleep = windows::core::BOOL::default();
        unsafe { core.IsSuspended(&mut asleep) }.unwrap();
        asleep.as_bool()
    };
    view.set_visible(false).unwrap();
    let (tx, rx) = mpsc::channel();
    let done = webview2_com::TrySuspendCompletedHandler::create(Box::new(move |_, asleep| {
        let _ = tx.send(asleep);
        Ok(())
    }));
    unsafe { core.TrySuspend(&done) }.unwrap();
    until(|| rx.try_recv().is_ok(), 10);
    assert!(suspended());
    let answer = quietly(&view, "window.n");
    assert!(answer.parse::<u32>().is_ok(), "{answer}");
    assert!(suspended(), "asking does not wake it");

    drop(view);
    drop(context);
    drop(window);
    let _ = std::fs::remove_dir_all(&root);
}
