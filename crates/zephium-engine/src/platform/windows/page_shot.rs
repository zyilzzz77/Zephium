//! A page's picture from its own renderer, in the pixels it is drawn with.

use std::rc::Rc;

use base64::Engine as _;
use serde_json::{json, Value};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::MapWindowPoints;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetParent, IsWindowVisible};
use wry::WebViewExtWindows;
use zephium_core::geometry::Rect;

use super::page_script::{call, evaluate_isolated, IsolatedScript};
use crate::page_shot::{
    drawn_over, frame_of, full_page, png_size, PageShot, ShotArea, MAX_SHOT_BYTES,
};

type Done = Box<dyn FnOnce(Option<PageShot>)>;

/// Where the page's window stands in the browser's, in the interface's pixels,
/// and how many of the screen's make one of them.
fn frame(container: HWND) -> Option<(Rect, f64)> {
    let mut client = RECT::default();
    // SAFETY: reads of a live window of this thread and its parent.
    let parent = unsafe {
        if !IsWindowVisible(container).as_bool() {
            return None;
        }
        GetClientRect(container, &mut client).ok()?;
        let parent = GetParent(container).ok()?;
        let mut corner = [windows::Win32::Foundation::POINT::default()];
        MapWindowPoints(Some(container), Some(parent), &mut corner);
        client.left = corner[0].x;
        client.top = corner[0].y;
        parent
    };
    let scale = super::stage::scale_of(parent);
    let frame = frame_of(
        (client.left, client.top, client.right, client.bottom),
        scale,
    )?;
    Some((frame, scale))
}

fn number(value: &Value, path: &str) -> Option<f64> {
    value.pointer(path).and_then(Value::as_f64)
}

/// Takes the picture for as long as `current` holds. `done` hears once.
pub(crate) fn capture(
    view: &wry::WebView,
    area: ShotArea,
    current: Rc<dyn Fn() -> bool>,
    done: Done,
) {
    let core = view.webview();
    let mut container = HWND::default();
    // SAFETY: the live view's controller, on its UI thread.
    let placed = unsafe { view.controller().ParentWindow(&mut container) }.is_ok();
    let Some((frame, screen)) = placed.then(|| frame(container)).flatten() else {
        return done(None);
    };
    match area {
        ShotArea::Visible => take(
            &core,
            json!({
                "format": "png", "fromSurface": true, "captureBeyondViewport": false,
            }),
            frame,
            false,
            current,
            Box::new(move |shot: Option<PageShot>| {
                done(shot.map(|shot| {
                    PageShot {
                        frame: png_size(&shot.png)
                            .map_or(shot.frame, |size| drawn_over(shot.frame, size, screen)),
                        ..shot
                    }
                }));
            }),
        ),
        ShotArea::Backdrop => take(
            &core,
            json!({
                "format": "jpeg", "quality": 60, "fromSurface": true,
                "captureBeyondViewport": false, "optimizeForSpeed": true,
            }),
            frame,
            false,
            current,
            done,
        ),
        ShotArea::Full => {
            // The clip is measured before the page's zoom, its size after it.
            let mut zoom = 1.0;
            // SAFETY: the live view's controller, on its UI thread.
            let known = unsafe { view.controller().ZoomFactor(&mut zoom) }.is_ok();
            if !known || !(0.1..=10.0).contains(&zoom) {
                return done(None);
            }
            let next = core.clone();
            let still = current.clone();
            // The page's own scale and size, out of its reach.
            evaluate_isolated(
                &core,
                IsolatedScript {
                    world: "zephium-screenshot",
                    source: "devicePixelRatio".into(),
                    gesture: false,
                },
                current,
                move |scale| {
                    let Some(scale) = scale.as_ref().and_then(Value::as_f64) else {
                        return done(None);
                    };
                    let mut done = Some(done);
                    let last = next.clone();
                    let slot = Rc::new(std::cell::RefCell::new(done.take()));
                    let answer = slot.clone();
                    let asked = call(&next, "Page.getLayoutMetrics", json!({}), move |metrics| {
                        let Some(done) = answer.borrow_mut().take() else {
                            return;
                        };
                        let size = metrics.as_ref().and_then(|metrics| {
                            Some((
                                number(metrics, "/cssContentSize/width")?,
                                number(metrics, "/cssContentSize/height")?,
                            ))
                        });
                        let Some((width, height, clamped)) = size
                            .filter(|_| still())
                            .and_then(|size| full_page(size, scale))
                        else {
                            return done(None);
                        };
                        take(
                            &last,
                            json!({
                                "format": "png", "fromSurface": true,
                                "captureBeyondViewport": true,
                                "clip": {
                                    "x": 0, "y": 0, "width": width * zoom, "height": height * zoom,
                                    "scale": 1,
                                },
                            }),
                            frame,
                            clamped,
                            still,
                            done,
                        );
                    });
                    if !asked {
                        if let Some(done) = slot.borrow_mut().take() {
                            done(None);
                        }
                    }
                },
            );
        }
    }
}

fn take(
    core: &ICoreWebView2,
    parameters: Value,
    frame: Rect,
    clamped: bool,
    current: Rc<dyn Fn() -> bool>,
    done: Done,
) {
    let slot = Rc::new(std::cell::RefCell::new(Some(done)));
    let answer = slot.clone();
    let asked = call(
        core,
        "Page.captureScreenshot",
        parameters,
        move |response| {
            let Some(done) = answer.borrow_mut().take() else {
                return;
            };
            let png = response
                .as_ref()
                .filter(|_| current())
                .and_then(|response| response.get("data"))
                .and_then(Value::as_str)
                .filter(|data| data.len() as f64 <= MAX_SHOT_BYTES * 1.5)
                .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok());
            done(png.map(|png| PageShot {
                png,
                frame,
                clamped,
            }));
        },
    );
    if !asked {
        if let Some(done) = slot.borrow_mut().take() {
            done(None);
        }
    }
}
