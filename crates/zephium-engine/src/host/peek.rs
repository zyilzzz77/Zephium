//! Opening a link in a preview over its page: which click asks for one, which
//! link may have one, and the page views that are such previews.
//!
//! The choice is made in Rust, from what WebView2 reports of a link, the keys
//! held for it and the press its document told of out of the page's sight. A
//! page can neither see it nor bring it about without the person's own click.

use zephium_core::ids::{ItemId, WindowId};

use super::EngineHost;

#[cfg(target_os = "windows")]
use zephium_core::link_peek::previewable;
pub use zephium_core::link_peek::{LinkPeek, PeekRules};

static RULES: std::sync::RwLock<PeekRules> = std::sync::RwLock::new(PeekRules::DEFAULT);
#[cfg(target_os = "windows")]
static MENU_LABELS: std::sync::RwLock<(String, String)> =
    std::sync::RwLock::new((String::new(), String::new()));

/// Takes a stored preference; one that is not about links changes nothing.
pub fn set_link_peek(key: &str, value: Option<&str>) {
    let _ = RULES
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .apply(key, value);
}

pub(super) fn rules() -> PeekRules {
    *RULES
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What the page menu calls a preview and a screenshot, in the interface's
/// language. Without a name the menu does not offer it.
#[cfg(target_os = "windows")]
pub fn set_page_menu_labels(peek: String, screenshot: String) {
    *MENU_LABELS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = (peek, screenshot);
}

/// Windows without a native one of their own whose page lies over the main
/// window's pages: link previews.
static FLOATING: std::sync::RwLock<std::collections::BTreeSet<WindowId>> =
    std::sync::RwLock::new(std::collections::BTreeSet::new());

/// Makes `window` a preview. It holds from this call on, not from a turn of
/// the native thread: a layout asked for right after may be carried by a turn
/// that was already waiting, ahead of anything queued now.
pub(crate) fn float(window: WindowId) {
    FLOATING
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(window);
}

#[cfg(target_os = "windows")]
pub(super) fn floating(window: WindowId) -> bool {
    FLOATING
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(&window)
}

/// Whether `window` was a preview, which it is no longer.
#[cfg(target_os = "windows")]
pub(super) fn sink(window: WindowId) -> bool {
    FLOATING
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&window)
}

/// The keys held with a click.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Held {
    pub(super) shift: bool,
    pub(super) ctrl: bool,
    pub(super) alt: bool,
}

impl Held {
    #[cfg(target_os = "windows")]
    pub(super) fn now() -> Self {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_SHIFT,
        };
        // SAFETY: plain reads of the keyboard's state. The page's window
        // belongs to another process, so this thread's own key state lags.
        let down = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0;
        Self {
            shift: down(VK_SHIFT),
            ctrl: down(VK_CONTROL),
            alt: down(VK_MENU),
        }
    }

    fn only_shift(self) -> bool {
        self.shift && !self.ctrl && !self.alt
    }
}

/// Whether a request for a new window is a click held with Shift on a plain
/// link: WebView2's way of asking for a window of its own. The middle button
/// and Ctrl choose a tab, and a page that sizes its window wants a real one.
pub(super) fn shift_click(clicked: bool, held: Held, middle: bool, sized: bool) -> bool {
    clicked && !middle && !sized && held.only_shift() && rules().mode.automatic()
}

/// Judges a navigation of the page itself: true when it was a pressed link
/// that a preview shows instead, which is then asked for.
#[cfg(target_os = "windows")]
pub(super) fn opens_here(
    presses: crate::platform::imp::link_presses::LinkPresses,
    navigation: crate::navigation_epoch::NavigationEpochTracker,
    permit: super::permits::EventPermit,
    sink: super::permits::Sink,
    id: std::rc::Rc<std::cell::Cell<ItemId>>,
) -> impl Fn(&str) -> bool {
    use zephium_core::link_peek::{previews, Opening};
    move |target| {
        let Some(link) = presses.take(target) else {
            return false;
        };
        let committed = navigation.committed_snapshot().map(|(_, url)| url);
        let shown = previews(rules(), &link, target, Opening::Here, committed.as_deref())
            && !page_floats(id.get());
        if shown {
            permit.emit(
                &sink,
                zephium_core::ports::engine::EngineEvent::LinkPeekRequested {
                    id: id.get(),
                    url: target.to_owned(),
                    in_place: true,
                },
            );
        }
        shown
    }
}

impl EngineHost {
    /// Has the document now in page `id` tell which of its links are pressed.
    #[cfg(target_os = "windows")]
    pub(super) fn listen_for_links(&self, id: ItemId) {
        use wry::WebViewExtWindows;
        let Some(observed) = self.views.get(&id) else {
            return;
        };
        let permit = observed.event_permit.clone();
        let navigation = observed.navigation.clone();
        let Some((epoch, committed)) = navigation.committed_snapshot() else {
            return;
        };
        crate::platform::imp::link_presses::listen(
            &observed.view.webview(),
            std::rc::Rc::new(move || {
                permit.active_token().is_some()
                    && navigation.matches_committed_snapshot(epoch, &committed)
            }),
        );
    }

    /// Whether page `id` is shown in a preview.
    #[cfg(target_os = "windows")]
    pub(super) fn floats(&self, id: ItemId) -> bool {
        self.stages
            .iter()
            .any(|(window, stage)| floating(*window) && stage.contains_item(id))
    }
}

/// `EngineHost::floats` from inside a page's own callback. While the host is
/// busy the answer is no, and the request takes its usual way.
#[cfg(target_os = "windows")]
pub(crate) fn page_floats(id: ItemId) -> bool {
    super::dispatch::ask(|host| host.floats(id)).unwrap_or(false)
}

/// Adds an item of the browser's own to a page's menu, at `index` or at the
/// end. `chosen` hears of it at most once.
#[cfg(target_os = "windows")]
fn add_to_menu(
    controller: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller,
    args: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ContextMenuRequestedEventArgs,
    label: &str,
    index: Option<u32>,
    chosen: impl FnOnce() + 'static,
) -> windows::core::Result<()> {
    use webview2_com::CustomItemSelectedEventHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Environment9, ICoreWebView2_2, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
    };
    use windows::core::{Interface, HSTRING};

    // SAFETY: live arguments and controller of the menu's own callback.
    unsafe {
        let environment: ICoreWebView2Environment9 = controller
            .CoreWebView2()?
            .cast::<ICoreWebView2_2>()?
            .Environment()?
            .cast()?;
        let item = environment.CreateContextMenuItem(
            &HSTRING::from(label),
            None,
            COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
        )?;
        let pending = std::cell::RefCell::new(Some(chosen));
        let handler = CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
            let chosen = pending
                .try_borrow_mut()
                .ok()
                .and_then(|mut slot| slot.take());
            if let Some(chosen) = chosen {
                chosen();
            }
            Ok(())
        }));
        let mut token = 0;
        item.add_CustomItemSelected(&handler, &mut token)?;
        let items = args.MenuItems()?;
        let mut count = 0;
        items.Count(&mut count)?;
        items.InsertValueAtIndex(index.unwrap_or(count).min(count), &item)
    }
}

/// Adds "Peek Link" for a link that may have a preview, above what opens it
/// elsewhere.
#[cfg(target_os = "windows")]
pub(super) fn offer_in_menu(
    controller: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller,
    args: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ContextMenuRequestedEventArgs,
    committed: Option<&str>,
    chosen: impl FnOnce(String) + 'static,
) -> windows::core::Result<()> {
    use windows::core::{BOOL, PWSTR};

    let label = labels().0;
    if label.is_empty() || rules().mode == LinkPeek::Off {
        return Ok(());
    }
    // SAFETY: live arguments of this callback; the string is owned and freed
    // by `take_pwstr`.
    let link = unsafe {
        let menu = args.ContextMenuTarget()?;
        let mut has = BOOL::default();
        menu.HasLinkUri(&mut has)?;
        if !has.as_bool() {
            return Ok(());
        }
        let mut link = PWSTR::null();
        menu.LinkUri(&mut link)?;
        webview2_com::take_pwstr(link)
    };
    match previewable(&link, committed) {
        Some(link) => add_to_menu(controller, args, &label, Some(0), move || {
            chosen(link.into())
        }),
        None => Ok(()),
    }
}

/// Adds "Screenshot Area…" at the end of the page's menu.
#[cfg(target_os = "windows")]
pub(super) fn offer_screenshot(
    controller: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller,
    args: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ContextMenuRequestedEventArgs,
    chosen: impl FnOnce() + 'static,
) -> windows::core::Result<()> {
    let label = labels().1;
    if label.is_empty() {
        return Ok(());
    }
    add_to_menu(controller, args, &label, None, chosen)
}

#[cfg(target_os = "windows")]
fn labels() -> (String, String) {
    MENU_LABELS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_on_a_real_click_asks_for_a_preview_while_links_have_them() {
        let shift = Held {
            shift: true,
            ..Held::default()
        };
        assert!(shift_click(true, shift, false, false));
        assert!(!shift_click(false, shift, false, false), "not clicked");
        assert!(!shift_click(true, shift, true, false), "middle button");
        assert!(!shift_click(true, shift, false, true), "a sized pop-up");
        assert!(!shift_click(true, Held::default(), false, false));
        assert!(!shift_click(
            true,
            Held {
                ctrl: true,
                ..shift
            },
            false,
            false
        ));
        for other in ["menu", "off"] {
            set_link_peek("peek.trigger", Some(other));
            assert!(!shift_click(true, shift, false, false));
        }
        set_link_peek("peek.trigger", None);
    }
}
