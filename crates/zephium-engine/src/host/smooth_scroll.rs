//! The person's smooth-scroll settings, in every page view.
//!
//! A view's script starts with the settings of the moment it was built. A
//! change reaches the open document at once, and a one-line script registered
//! on the view carries it to the documents the view loads next.

use std::sync::atomic::{AtomicU32, Ordering};

/// How page views ease the mouse wheel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmoothScroll {
    pub enabled: bool,
    /// The browser's own Reduce motion, which always wins. The system's is
    /// read by the page itself.
    pub reduce_motion: bool,
    /// 0 to 100; the easing time is `30 + 80 * intensity / 100` milliseconds.
    pub intensity: u8,
}

impl SmoothScroll {
    pub const DEFAULT: Self = Self {
        enabled: true,
        reduce_motion: false,
        intensity: zephium_core::preferences::SMOOTH_SCROLL_INTENSITY,
    };

    const fn pack(self) -> u32 {
        self.enabled as u32 | (self.reduce_motion as u32) << 1 | (self.intensity as u32) << 8
    }

    const fn unpack(bits: u32) -> Self {
        Self {
            enabled: bits & 1 != 0,
            reduce_motion: bits & 2 != 0,
            intensity: (bits >> 8) as u8,
        }
    }

    /// Exactly what the page script's `configure` takes.
    fn literal(self) -> String {
        format!(
            "{{enabled:{},reduceMotion:{},intensity:{}}}",
            self.enabled,
            self.reduce_motion,
            self.intensity.min(100)
        )
    }
}

static CURRENT: AtomicU32 = AtomicU32::new(SmoothScroll::DEFAULT.pack());

pub(crate) fn current() -> SmoothScroll {
    SmoothScroll::unpack(CURRENT.load(Ordering::Acquire))
}

/// Keeps `next` for the views built from now on; true when it is a change.
pub(crate) fn store(next: SmoothScroll) -> bool {
    CURRENT.swap(next.pack(), Ordering::AcqRel) != next.pack()
}

/// The page script, starting with `settings`.
pub(super) fn script(settings: SmoothScroll) -> String {
    include_str!("smooth_scroll.js")
        .replace("/*__ZEPHIUM_SMOOTH_SCROLL__*/ null", &settings.literal())
}

fn update_script(settings: SmoothScroll) -> String {
    format!(
        "globalThis.__zephium_smooth_scroll_v1__?.configure({})",
        settings.literal()
    )
}

/// The registration carrying the latest change to a view's next documents.
#[cfg(target_os = "windows")]
#[derive(Default)]
pub(super) struct SmoothScrollSlot(std::rc::Rc<std::cell::RefCell<Option<String>>>);

#[cfg(target_os = "windows")]
fn update_view(view: &wry::WebView, slot: &SmoothScrollSlot, script: &str) {
    use webview2_com::AddScriptToExecuteOnDocumentCreatedCompletedHandler;
    use windows::core::HSTRING;
    use wry::WebViewExtWindows;

    let core = view.webview();
    let _ = crate::platform::imp::evaluate_passively(&core, script, |_| {});
    let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new({
        let (slot, core) = (slot.0.clone(), core.clone());
        move |error, id| {
            if error.is_ok() {
                // Additions finish in order, so the one replaced is older.
                if let Some(old) = slot.replace(Some(id)) {
                    // SAFETY: the view's core stays on its creating STA, where this runs.
                    let _ =
                        unsafe { core.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(old)) };
                }
            }
            Ok(())
        }
    }));
    // SAFETY: the view's core stays on its creating STA, where this runs.
    if unsafe { core.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script), &handler) }
        .is_err()
    {
        eprintln!("smooth scroll: a view keeps its earlier setting until it is rebuilt");
    }
}

impl super::EngineHost {
    /// Brings every open page to the current settings.
    #[cfg(target_os = "windows")]
    pub(crate) fn refresh_smooth_scroll(&mut self) {
        // The spare was built with the earlier settings and is disposable.
        self.spare = None;
        let script = update_script(current());
        for observed in self.views.values() {
            update_view(&observed.view, &observed.smooth_scroll, &script);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_the_shared_word() {
        for enabled in [false, true] {
            for reduce_motion in [false, true] {
                for intensity in [0, 1, 85, 100] {
                    let settings = SmoothScroll {
                        enabled,
                        reduce_motion,
                        intensity,
                    };
                    assert_eq!(SmoothScroll::unpack(settings.pack()), settings);
                }
            }
        }
    }

    #[test]
    fn the_page_script_starts_with_the_settings_and_a_change_repeats_them() {
        let settings = SmoothScroll {
            enabled: false,
            reduce_motion: true,
            intensity: 40,
        };
        let literal = "{enabled:false,reduceMotion:true,intensity:40}";
        let script = script(settings);
        assert!(script.contains(&format!("configure({literal});")));
        assert!(!script.contains("__ZEPHIUM_SMOOTH_SCROLL__"));
        assert!(update_script(settings).ends_with(&format!("configure({literal})")));
    }

    #[test]
    fn the_default_is_on_at_eighty_five() {
        assert_eq!(
            SmoothScroll::DEFAULT.literal(),
            "{enabled:true,reduceMotion:false,intensity:85}"
        );
    }
}
