//! Browser-owned video presentation; never evaluate privileged gestures in the page world.
use std::rc::Rc;

use wry::WebViewExtWindows as _;

use super::page_script::{evaluate_isolated, IsolatedScript};

/// A failed or stale request simply leaves inline playback untouched.
pub(crate) fn automatic_pip(view: &wry::WebView, script: String, current: Rc<dyn Fn() -> bool>) {
    evaluate_isolated(
        &view.webview(),
        IsolatedScript {
            world: "zephium-automatic-video-pip",
            source: script,
            gesture: true,
        },
        current,
        |_| {},
    );
}
