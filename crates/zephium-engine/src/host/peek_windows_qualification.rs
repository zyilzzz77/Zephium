//! Opt-in checks of link previews and page pictures against real WebView2
//! controllers: what a held key makes of a click, that a preview lies over the
//! page and under nothing but its own ground, and that a picture has exactly
//! the page's pixels.
use super::clipboard_qualification::call;
use super::qualification::{until, Host};
use crate::page_shot::{PageShot, ShotArea, MAX_SHOT_BYTES};
use crate::platform::imp::{evaluate_passively, page_shot, IndicatorCut, Stage};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateRectRgn, DeleteObject, GetWindowRgn, MapWindowPoints, PtInRegion, RGN_ERROR,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindow, GetWindowRect, IsWindowVisible, SetWindowPos, ShowWindow, GW_CHILD,
    GW_HWNDNEXT, HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE,
};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};
use zephium_core::geometry::Rect;
use zephium_core::ids::ItemId;
use zephium_core::split::Pane;

fn start(name: &str) -> (std::path::PathBuf, Host) {
    unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
        .ok()
        .unwrap();
    }
    let root = std::env::temp_dir().join(format!("zephium-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let window = Host::new();
    let _ = unsafe { ShowWindow(window.0, SW_SHOWNOACTIVATE) };
    (root, window)
}

fn ask(view: &WebView, script: &str) -> String {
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
    answer.flatten().unwrap_or_default()
}

/// A page whose links lead off its site, to a new tab and through a script.
const LINKS: &str = r#"<!doctype html><body style="margin:0">
<style>a,button{display:block;width:300px;height:50px;padding:0;border:0}</style>
<a id=here href="https://other.invalid/here">here</a>
<a id=tab href="https://other.invalid/tab" target=_blank>tab</a>
<a id=swap href="https://other.invalid/before" target=_blank>swap</a>
<button id=script>script</button>
<script>
swap.addEventListener("mousedown",()=>{swap.href="https://other.invalid/after"});
script.addEventListener("click",()=>{window.open("https://other.invalid/script")});
window.seen=typeof zephiumLinkPressed+typeof globalThis.listening;
window.ready=1;
</script>"#;

/// What a click leads to arrives after the press that says which link it was,
/// and a script's own window has no press to its name.
#[test]
#[ignore = "requires an interactive Windows desktop and installed WebView2"]
fn native_windows_peek_click_probe() {
    use crate::platform::imp::link_presses::{listen, LinkPresses};
    use zephium_core::link_peek::PressedLink;
    let (root, window) = start("peek-click-probe");
    let mut context = wry::WebContext::new(Some(root.clone()));
    let presses = LinkPresses::default();
    let led = Rc::new(RefCell::new(
        Vec::<(&str, String, Option<PressedLink>)>::new(),
    ));
    let (opened, went) = (led.clone(), led.clone());
    let (popup_presses, page_presses) = (presses.clone(), presses.clone());
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_new_window_req_handler(move |url, features| {
            assert!(features.user_initiated && features.size.is_none());
            let press = popup_presses.take(&url);
            opened.borrow_mut().push(("window", url, press));
            wry::NewWindowResponse::Deny
        })
        .with_navigation_handler(move |url| {
            if !url.starts_with("https://other.invalid/") {
                return true;
            }
            let press = page_presses.take(&url);
            went.borrow_mut().push(("here", url, press));
            false
        })
        .with_html(LINKS)
        .with_visible(true)
        .with_additional_browser_args(crate::network::browser_arguments())
        .build(&window)
        .unwrap();
    until(|| ask(&view, "window.ready===1") == "true", 10);
    let hearing = presses
        .hear(&view.webview(), false)
        .expect("presses are heard");
    listen(&view.webview(), Rc::new(|| true));
    let settled = std::time::Instant::now() + std::time::Duration::from_millis(400);
    until(|| std::time::Instant::now() > settled, 5);
    let click = |row: u8, modifiers: u8| {
        let before = led.borrow().len();
        for kind in ["mousePressed", "mouseReleased"] {
            call(
                &view,
                "Input.dispatchMouseEvent",
                json!({"type": kind, "x": 50.0, "y": f64::from(row) * 50.0 + 25.0,
                    "clickCount": 1, "button": "left", "modifiers": modifiers}),
            );
        }
        until(|| led.borrow().len() > before, 10);
        led.borrow().last().cloned().unwrap()
    };
    for _ in 0..5 {
        for (row, how, path) in [
            (0, "here", "here"),
            (1, "window", "tab"),
            (2, "window", "after"),
        ] {
            let (led, url, press) = click(row, 0);
            assert_eq!(
                (led, url.as_str()),
                (how, format!("https://other.invalid/{path}").as_str())
            );
            let press = press.unwrap_or_else(|| panic!("no press for {path}"));
            assert!(press.plain && !press.download && !press.opener);
            ask(&view, "swap.href='https://other.invalid/before'");
        }
    }
    let (_, url, press) = click(3, 0);
    assert_eq!(
        (url.as_str(), press),
        ("https://other.invalid/script", None)
    );
    // Ctrl and Shift are not a plain press.
    for modifiers in [2, 8] {
        assert!(click(1, modifiers).2.is_some_and(|press| !press.plain));
    }
    assert_eq!(
        ask(
            &view,
            "typeof zephiumLinkPressed+typeof globalThis.listening"
        ),
        "\"undefinedundefined\"",
        "the page sees none of it"
    );
    drop(hearing);
    drop(view);
    drop(context);
    drop(window);
    let _ = std::fs::remove_dir_all(&root);
}

fn shot(view: &WebView, area: ShotArea) -> PageShot {
    let (tx, rx) = mpsc::channel();
    page_shot::capture(
        view,
        area,
        Rc::new(|| true),
        Box::new(move |shot| {
            let _ = tx.send(shot);
        }),
    );
    let mut answer = None;
    until(
        || {
            answer = rx.try_recv().ok();
            answer.is_some()
        },
        30,
    );
    answer.flatten().expect("a picture")
}

fn size(png: &[u8]) -> (u32, u32) {
    crate::page_shot::png_size(png).expect("a PNG")
}

#[test]
#[ignore = "requires an interactive Windows desktop and installed WebView2"]
fn native_windows_page_shot_probe() {
    let (root, window) = start("page-shot-probe");
    let mut context = wry::WebContext::new(Some(root.clone()));
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_html("<!doctype html><body style='margin:0'><div id=d style='height:3000px;background:linear-gradient(red,blue)'></div><script>window.ready=1</script>")
        .with_visible(true)
        .with_additional_browser_args(crate::network::browser_arguments())
        .build(&window)
        .unwrap();
    until(
        || ask(&view, "window.ready===1&&innerWidth>0") == "true",
        10,
    );
    let mut container = HWND::default();
    unsafe { view.controller().ParentWindow(&mut container) }.unwrap();
    let mut client = RECT::default();
    unsafe { GetClientRect(container, &mut client) }.unwrap();
    let physical = (client.right as u32, client.bottom as u32);
    let ratio: f64 = ask(&view, "devicePixelRatio").parse().unwrap();

    for zoom in [1.0, 1.25] {
        view.zoom(zoom).unwrap();
        until(
            || {
                ask(&view, "devicePixelRatio")
                    .parse::<f64>()
                    .is_ok_and(|now| (now - ratio * zoom).abs() < 0.01)
            },
            10,
        );
        let visible = shot(&view, ShotArea::Visible);
        let (width, height) = size(&visible.png);
        assert!(
            width.abs_diff(physical.0) <= 1 && height.abs_diff(physical.1) <= 1,
            "zoom {zoom}: {width}x{height} {physical:?}"
        );
        // Drawn there, one of its pixels is one of the screen's.
        let scale = crate::platform::imp::stage_scale(window.0);
        assert!((visible.frame.width * scale - f64::from(width)).abs() < 0.01);
        assert!((visible.frame.height * scale - f64::from(height)).abs() < 0.01);
        assert!(!visible.clamped);
        let full = shot(&view, ShotArea::Full);
        let (width, height) = size(&full.png);
        assert!(!full.clamped);
        assert!(width.abs_diff(physical.0) <= 24, "{width} {physical:?}");
        assert!(
            (f64::from(height) - 3000.0 * ratio * zoom).abs() <= 2.0,
            "zoom {zoom}: {height}"
        );
    }
    view.zoom(1.0).unwrap();
    ask(&view, "d.style.height='4000000px'");
    let endless = shot(&view, ShotArea::Full);
    let (width, height) = size(&endless.png);
    assert!(endless.clamped);
    assert!(f64::from(width) * f64::from(height) * 4.0 <= MAX_SHOT_BYTES);
    assert!(height > 4000, "{height}");
    assert!(shot(&view, ShotArea::Backdrop)
        .png
        .starts_with(&[0xFF, 0xD8]));
    drop(view);
    drop(context);
    drop(window);
    let _ = std::fs::remove_dir_all(&root);
}

/// The child of `parent` that shows at a point: the first in order whose own
/// shape holds it.
fn shown_at(parent: HWND, x: i32, y: i32) -> Option<HWND> {
    let mut child = unsafe { GetWindow(parent, GW_CHILD) }.ok();
    while let Some(window) = child {
        unsafe {
            let mut bounds = RECT::default();
            let _ = GetWindowRect(window, &mut bounds);
            let mut corner = [POINT {
                x: bounds.left,
                y: bounds.top,
            }];
            MapWindowPoints(None, Some(parent), &mut corner);
            let (left, top) = (corner[0].x, corner[0].y);
            let inside = x >= left
                && y >= top
                && x < left + bounds.right - bounds.left
                && y < top + bounds.bottom - bounds.top;
            if IsWindowVisible(window).as_bool() && inside {
                let region = CreateRectRgn(0, 0, 0, 0);
                let whole = GetWindowRgn(window, region) == RGN_ERROR;
                let held = whole || PtInRegion(region, x - left, y - top).as_bool();
                let _ = DeleteObject(region.into());
                if held {
                    return Some(window);
                }
            }
            child = GetWindow(window, GW_HWNDNEXT).ok();
        }
    }
    None
}

#[test]
#[ignore = "requires an interactive Windows desktop and installed WebView2"]
fn native_windows_peek_layer_probe() {
    let (root, window) = start("peek-layer-probe");
    let mut context = wry::WebContext::new(Some(root.clone()));
    let mut build = |text: &str| {
        WebViewBuilder::new_with_web_context(&mut context)
            .with_html(format!("<p>{text}</p>"))
            .with_visible(true)
            .with_additional_browser_args(crate::network::browser_arguments())
            .build_as_child(&window)
            .unwrap()
    };
    let chrome = build("chrome");
    let page = build("page");
    let previewed = build("preview");
    for view in [&page, &previewed] {
        view.set_visible(false).unwrap();
    }
    let container = |view: &WebView| {
        let mut container = HWND::default();
        unsafe { view.controller().ParentWindow(&mut container) }.unwrap();
        container
    };
    let mut client = RECT::default();
    unsafe { GetClientRect(window.0, &mut client) }.unwrap();
    chrome
        .set_bounds(wry::Rect {
            position: wry::dpi::PhysicalPosition::new(0, 0).into(),
            size: wry::dpi::PhysicalSize::new(client.right as u32, client.bottom as u32).into(),
        })
        .unwrap();
    unsafe {
        SetWindowPos(
            container(&chrome),
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )
    }
    .unwrap();

    let on = || Arc::new(AtomicBool::new(true));
    let place = |stage: &Stage, id: ItemId, view: &WebView, region: Rect| {
        assert!(stage.insert_view(id, view, on(), on()));
        assert!(stage.set_ready(id));
        assert!(stage.apply(Some(region), Some(Pane::Leaf(id)), &[id], Some(id)));
    };
    let scale = crate::platform::imp::stage_scale(window.0);
    let at = |x: f64, y: f64| shown_at(window.0, (x * scale) as i32, (y * scale) as i32);
    let main = Stage::new(window.0, 8.0, |_, _| {});
    let area = Rect::new(100.0, 40.0, 440.0, 300.0);
    place(&main, ItemId::from(1), &page, area);
    let (c, p, o) = (container(&chrome), container(&page), container(&previewed));
    until(|| at(300.0, 180.0) == Some(p), 10);
    assert_eq!(at(50.0, 20.0), Some(c));

    // The preview over the page, and the chrome in the ground around it.
    let over = Stage::new(window.0, 8.0, |_, _| {});
    over.float();
    let inner = Rect::new(160.0, 90.0, 320.0, 200.0);
    let ground: Vec<IndicatorCut> = [
        (100.0, 40.0, 440.0, 50.0),
        (100.0, 290.0, 440.0, 50.0),
        (100.0, 90.0, 60.0, 200.0),
        (480.0, 90.0, 60.0, 200.0),
    ]
    .into_iter()
    .filter_map(|(x, y, w, h)| IndicatorCut::new(x, y, w, h, 0.0))
    .collect();
    for stage in [&main, &over] {
        stage.set_airspace_cuts("peek", ground.clone());
    }
    until(|| at(120.0, 60.0) == Some(c), 10);
    assert_eq!(
        at(300.0, 180.0),
        Some(p),
        "the page until the preview is up"
    );
    place(&over, ItemId::from(2), &previewed, inner);
    until(|| at(300.0, 180.0) == Some(o), 10);
    for (x, y) in [
        (120.0, 60.0),
        (300.0, 320.0),
        (130.0, 180.0),
        (510.0, 180.0),
    ] {
        assert_eq!(at(x, y), Some(c), "{x} {y}");
    }

    // Moved, it takes its place along; laying out the page beneath keeps it.
    let moved = Rect::new(200.0, 120.0, 240.0, 140.0);
    assert!(over.apply(
        Some(moved),
        Some(Pane::Leaf(ItemId::from(2))),
        &[ItemId::from(2)],
        None
    ));
    until(|| at(210.0, 200.0) == Some(o), 10);
    until(|| at(170.0, 100.0) != Some(o), 10);
    assert!(main.apply(
        Some(area),
        Some(Pane::Leaf(ItemId::from(1))),
        &[ItemId::from(1)],
        None
    ));
    let settled = std::time::Instant::now() + std::time::Duration::from_millis(300);
    until(|| std::time::Instant::now() > settled, 5);
    assert_eq!(at(320.0, 190.0), Some(o));

    // Gone, the page beneath is whole again.
    over.remove_view(ItemId::from(2));
    previewed.set_visible(false).unwrap();
    over.settle_pages_beneath();
    main.set_airspace_cuts("peek", Vec::new());
    until(
        || at(320.0, 190.0) == Some(p) && at(120.0, 60.0) == Some(p),
        10,
    );

    drop((main, over));
    drop((previewed, page, chrome));
    drop(context);
    drop(window);
    let _ = std::fs::remove_dir_all(&root);
}
