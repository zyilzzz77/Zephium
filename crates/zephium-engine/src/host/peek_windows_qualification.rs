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
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, IsWindowVisible, SetWindowPos, ShowWindow, HWND_BOTTOM, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE,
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

/// The page leaves its stage, and the ground closes over it, before its
/// controller goes; and one kept for its download is silent from then on.
#[test]
fn a_closed_page_is_out_of_sight_and_silent_before_anything_else_becomes_of_it() {
    let close = include_str!("lifecycle.rs")
        .split_once("pub(crate) fn close(&mut self, id: ItemId)")
        .expect("close")
        .1;
    let order = [
        "stage.remove_view(id)",
        "audio.set_muted(true)",
        "downloads.retain_closed_view(view)",
        "view.close_explicit()",
    ]
    .map(|step| close.find(step).expect(step));
    assert!(order.is_sorted(), "{order:?}");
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
    let main = Stage::new(window.0, 8.0, |_, _| {});
    let looked = main.clone();
    let at = move |x: f64, y: f64| looked.shown_at(x, y);
    let area = Rect::new(100.0, 40.0, 440.0, 300.0);
    place(&main, ItemId::from(1), &page, area);
    let (c, p, o) = (container(&chrome), container(&page), container(&previewed));
    until(|| at(300.0, 180.0) == Some(p), 10);
    assert_eq!(at(50.0, 20.0), Some(c));

    // Ready before its ground is up, the preview waits out of sight.
    let over = Stage::new(window.0, 8.0, |_, _| panic!("no placement fails"));
    over.float();
    let cut = |key: &str, shown: bool| {
        let whole = IndicatorCut::new(area.x, area.y, area.width, area.height, 0.0);
        for stage in [&main, &over] {
            stage.set_airspace_cuts(key, whole.filter(|_| shown).into_iter().collect());
        }
    };
    let wait = || {
        let settled = std::time::Instant::now() + std::time::Duration::from_millis(300);
        until(|| std::time::Instant::now() > settled, 5);
    };
    let inner = Rect::new(160.0, 90.0, 320.0, 200.0);
    place(&over, ItemId::from(2), &previewed, inner);
    wait();
    assert_eq!(at(300.0, 180.0), Some(p), "the page until the ground is up");
    assert!(!unsafe { IsWindowVisible(o) }.as_bool());

    // Covered as it comes up, it is there and not seen. From here on nothing
    // is waited for: each cut holds as the call returns.
    cut("peek-cover", true);
    cut("peek", true);
    assert!(unsafe { IsWindowVisible(o) }.as_bool());
    for (x, y) in [(300.0, 180.0), (120.0, 60.0), (300.0, 320.0)] {
        assert_eq!(at(x, y), Some(c), "{x} {y}");
    }
    cut("peek-cover", false);
    assert_eq!(at(300.0, 180.0), Some(o));
    // The chrome is all around it, its rounded corners included.
    for (x, y) in [
        (120.0, 60.0),
        (300.0, 320.0),
        (130.0, 180.0),
        (510.0, 180.0),
        (160.5, 90.5),
    ] {
        assert_eq!(at(x, y), Some(c), "{x} {y}");
    }
    // A menu lies over both.
    main.set_airspace_cuts(
        "popovers",
        IndicatorCut::new(280.0, 60.0, 60.0, 130.0, 0.0)
            .into_iter()
            .collect(),
    );
    assert_eq!(at(300.0, 180.0), Some(c));
    main.set_airspace_cuts("popovers", Vec::new());

    // Moved, it takes its hole along; laying out the page beneath keeps it.
    let layout = |stage: &Stage, id: i32, region: Rect| {
        let id = ItemId::from(id as u128);
        assert!(stage.apply(Some(region), Some(Pane::Leaf(id)), &[id], None));
    };
    layout(&over, 2, Rect::new(200.0, 120.0, 240.0, 140.0));
    until(
        || {
            let left = at(170.0, 100.0);
            assert_ne!(left, Some(p), "the page beneath is never seen");
            left == Some(c)
        },
        10,
    );
    assert_eq!(at(210.0, 200.0), Some(o));
    layout(&main, 1, area);
    wait();
    assert_eq!(at(320.0, 190.0), Some(o));

    // A page built anew beneath comes up under it.
    main.remove_view(ItemId::from(1));
    let rebuilt = build("page");
    rebuilt.set_visible(false).unwrap();
    let r = container(&rebuilt);
    place(&main, ItemId::from(1), &rebuilt, area);
    until(|| unsafe { IsWindowVisible(r) }.as_bool(), 10);
    until(|| at(320.0, 190.0) == Some(o), 10);
    assert_eq!(at(120.0, 60.0), Some(c));

    // Gone, its hole goes with it, and the page beneath with the ground.
    over.remove_view(ItemId::from(2));
    assert!(!unsafe { IsWindowVisible(o) }.as_bool());
    assert_eq!(at(320.0, 190.0), Some(c));
    drop(previewed);
    over.settle_pages_beneath();
    assert_eq!(at(320.0, 190.0), Some(c));
    cut("peek", false);
    assert_eq!(at(320.0, 190.0), Some(r));
    assert_eq!(at(120.0, 60.0), Some(r));

    drop((at, main, over));
    drop((rebuilt, page, chrome));
    drop(context);
    drop(window);
    let _ = std::fs::remove_dir_all(&root);
}

/// A green page, and a red one that commits at once and paints later.
fn serve_slow_pages() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut request = [0; 2048];
                let read = stream.read(&mut request).unwrap_or(0);
                let slow = request[..read].starts_with(b"GET /slow");
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<!doctype html>",
                );
                let _ = stream.flush();
                if slow {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                }
                let color = if slow {
                    "rgb(200,20,30)"
                } else {
                    "rgb(10,200,30)"
                };
                let _ = write!(
                    stream,
                    "<body style='margin:0;background:{color}'><h1>Page</h1><script>window.ready=1</script>"
                );
            });
        }
    });
    origin
}

/// The colour in the middle of all that shows in a window.
fn middle(window: HWND) -> (u8, u8, u8) {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetPixel,
        ReleaseDC, SelectObject,
    };
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    let mut client = RECT::default();
    // SAFETY: a live window of the test's own, and drawing objects made and
    // let go here.
    unsafe {
        GetClientRect(window, &mut client).unwrap();
        let screen = GetDC(None);
        let canvas = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, client.right, client.bottom);
        let before = SelectObject(canvas, bitmap.into());
        assert!(PrintWindow(window, canvas, PRINT_WINDOW_FLAGS(2)).as_bool());
        let color = GetPixel(canvas, client.right / 2, client.bottom / 2).0;
        SelectObject(canvas, before);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(canvas);
        ReleaseDC(None, screen);
        (color as u8, (color >> 8) as u8, (color >> 16) as u8)
    }
}

/// From the commit until the next page can be shown the old one stays in
/// sight, as a picture taken before the new document was there.
#[test]
#[ignore = "requires an interactive Windows desktop and installed WebView2"]
fn native_windows_page_still_probe() {
    use crate::platform::imp::{page_still_standing, PageStill};
    use std::time::{Duration, Instant};
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    let origin = serve_slow_pages();
    let (root, window) = start("page-still-probe");
    let mut context = wry::WebContext::new(Some(root.clone()));
    let still = PageStill::default();
    let (guard, load) = (still.clone(), still.clone());
    let took = Rc::new(std::cell::Cell::new(Duration::ZERO));
    let committed = Rc::new(std::cell::Cell::new(None));
    let (taking, commits) = (took.clone(), committed.clone());
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_navigation_presentation_guard(move || guard.show())
        .with_navigation_event_handler(move |event| match event.phase {
            wry::NavigationEventPhase::Started => {
                let began = Instant::now();
                load.take();
                taking.set(began.elapsed());
            }
            wry::NavigationEventPhase::Committed => commits.set(Some(Instant::now())),
            _ => {}
        })
        .with_url(format!("{origin}/first"))
        // As the host makes one: out of sight until its page may be shown.
        .with_visible(false)
        .with_additional_browser_args(crate::network::browser_arguments())
        .build(&window)
        .unwrap();
    still.bind(&view);
    let mut container = HWND::default();
    // SAFETY: a live controller on its own thread.
    unsafe { view.controller().ParentWindow(&mut container) }.unwrap();
    let green = (10, 200, 30);
    // Nothing was in sight to be left, so nothing stands in for it.
    until(|| committed.get().is_some(), 10);
    assert!(page_still_standing(container).is_none());
    view.set_visible(true).unwrap();
    until(|| middle(window.0) == green, 10);

    committed.set(None);
    view.load_url(&format!("{origin}/slow")).unwrap();
    until(|| committed.get().is_some(), 10);
    let since = committed.get().unwrap();
    // SAFETY: plain reads of live windows.
    let shown = |on: HWND| unsafe { IsWindowVisible(on) }.as_bool();
    assert!(!shown(container), "the new document is not shown");
    let picture = page_still_standing(container).expect("the old page stands");
    assert!(shown(picture));
    assert_eq!(middle(window.0), green);
    // Shown beneath its picture, the empty new page is still not seen.
    view.set_visible(true).unwrap();
    assert_eq!(middle(window.0), green);
    until(|| page_still_standing(container).is_none(), 5);
    let stood = since.elapsed();
    println!("PAGE_STILL taken in {:?}, stood {stood:?}", took.get());
    assert!(stood > Duration::from_millis(450) && stood < Duration::from_millis(1100));

    // One that comes to nothing leaves no picture behind.
    until(|| ask(&view, "window.ready===1") == "true", 10);
    still.take();
    still.lift();
    still.show();
    assert!(page_still_standing(container).is_none());
    drop(view);
    drop(context);
    drop(window);
    let _ = std::fs::remove_dir_all(&root);
}
