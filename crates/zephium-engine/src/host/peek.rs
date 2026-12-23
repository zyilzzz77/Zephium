//! Opening a link in a preview over its page: which click asks for one, which
//! link may have one, and the page views that are such previews.
//!
//! The choice is made here from what WebView2 reports of a link and from the
//! keys held for it. No script in the page takes part, so a page can neither
//! see it nor bring it about without the person's own click.

use std::sync::atomic::{AtomicU8, Ordering};

use zephium_core::ids::{ItemId, WindowId};

use super::EngineHost;

/// The key that, held for a click, opens the link in a preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PeekTrigger {
    #[default]
    Shift,
    Alt,
    Off,
}

impl PeekTrigger {
    /// The stored preference; anything unknown is the default.
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("alt") => Self::Alt,
            Some("off") => Self::Off,
            _ => Self::Shift,
        }
    }
}

static TRIGGER: AtomicU8 = AtomicU8::new(PeekTrigger::Shift as u8);
#[cfg(target_os = "windows")]
static MENU_LABEL: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

pub fn set_peek_trigger(trigger: PeekTrigger) {
    TRIGGER.store(trigger as u8, Ordering::Release);
}

/// What the page menu calls it, in the interface's language. Without a name
/// the menu does not offer it.
#[cfg(target_os = "windows")]
pub fn set_peek_menu_label(label: String) {
    *MENU_LABEL
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = label;
}

fn wanted(trigger: PeekTrigger) -> bool {
    TRIGGER.load(Ordering::Acquire) == trigger as u8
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

/// The address a preview may show for a link on the page at `committed`: an
/// ordinary web page, and not a place further down the same one.
pub(super) fn target(link: &str, committed: Option<&str>) -> Option<String> {
    let link = url::Url::parse(link).ok()?;
    if !matches!(link.scheme(), "http" | "https")
        || !link.username().is_empty()
        || link.password().is_some()
        || !zephium_core::navigation::is_allowed(&link)
    {
        return None;
    }
    if link.fragment().is_some() {
        let bare = |url: &url::Url| {
            let mut url = url.clone();
            url.set_fragment(None);
            url
        };
        let same = committed
            .and_then(|page| url::Url::parse(page).ok())
            .is_some_and(|page| bare(&page) == bare(&link));
        if same {
            return None;
        }
    }
    Some(link.into())
}

/// Whether a request for a new window is a click held with Shift on a plain
/// link: WebView2's way of asking for a window of its own. The middle button
/// and Ctrl choose a tab, and a page that sizes its window wants a real one.
pub(super) fn shift_click(clicked: bool, held: Held, middle: bool, sized: bool) -> bool {
    clicked && !middle && !sized && held.only_shift() && wanted(PeekTrigger::Shift)
}

/// The same for Alt, which WebView2 answers by downloading the link. That
/// download is called off before anything of it is saved.
#[cfg(target_os = "windows")]
pub(super) fn alt_clicked_link(
    controller: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller,
    event: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadStartingEventArgs,
    committed: impl FnOnce() -> Option<String>,
) -> Option<String> {
    use windows::{core::PWSTR, Win32::Foundation::HWND};
    if !wanted(PeekTrigger::Alt) {
        return None;
    }
    let mut page = HWND::default();
    // SAFETY: the live controller and arguments of this callback.
    unsafe { controller.ParentWindow(&mut page) }.ok()?;
    if !crate::platform::imp::middle_click::take_alt_click(page) {
        return None;
    }
    // SAFETY: as above; the string is owned and freed by `take_pwstr`.
    let link = unsafe {
        let mut link = PWSTR::null();
        event.DownloadOperation().ok()?.Uri(&mut link).ok()?;
        webview2_com::take_pwstr(link)
    };
    let link = target(&link, committed().as_deref())?;
    // SAFETY: as above.
    unsafe {
        event.SetCancel(true).ok()?;
        event.SetHandled(true).ok()?;
    }
    Some(link)
}

impl EngineHost {
    /// Makes `window` a preview: its page is laid out in the main window,
    /// over the pages there. Refused for a window that already has a place.
    pub(crate) fn float_window(&mut self, window: WindowId) -> bool {
        #[cfg(target_os = "windows")]
        {
            if self.window_parents.contains_key(&window) || self.stages.contains_key(&window) {
                return false;
            }
            self.floating.insert(window)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = window;
            false
        }
    }

    /// Whether page `id` is shown in a preview.
    #[cfg(target_os = "windows")]
    pub(super) fn floats(&self, id: ItemId) -> bool {
        self.floating.iter().any(|window| {
            self.stages
                .get(window)
                .is_some_and(|stage| stage.contains_item(id))
        })
    }
}

/// `EngineHost::floats` from inside a page's own callback. While the host is
/// busy the answer is no, and the request takes its usual way.
#[cfg(target_os = "windows")]
pub(crate) fn page_floats(id: ItemId) -> bool {
    super::dispatch::ask(|host| host.floats(id)).unwrap_or(false)
}

/// Adds "Peek link" to the page's own menu for a link that may have one, above
/// what opens it elsewhere. `chosen` hears of it at most once.
#[cfg(target_os = "windows")]
pub(super) fn offer_in_menu(
    controller: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller,
    args: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ContextMenuRequestedEventArgs,
    committed: Option<&str>,
    chosen: impl FnOnce(String) + 'static,
) -> windows::core::Result<()> {
    use webview2_com::CustomItemSelectedEventHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Environment9, ICoreWebView2_2, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
    };
    use windows::core::{Interface, BOOL, HSTRING, PWSTR};

    let label = MENU_LABEL
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    if label.is_empty() || wanted(PeekTrigger::Off) {
        return Ok(());
    }
    // SAFETY: live arguments and controller of this callback; the string is
    // owned and freed by `take_pwstr`.
    unsafe {
        let menu = args.ContextMenuTarget()?;
        let mut has = BOOL::default();
        menu.HasLinkUri(&mut has)?;
        if !has.as_bool() {
            return Ok(());
        }
        let mut link = PWSTR::null();
        menu.LinkUri(&mut link)?;
        let link = webview2_com::take_pwstr(link);
        let Some(link) = target(&link, committed) else {
            return Ok(());
        };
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
        let pending = std::cell::RefCell::new(Some((chosen, link)));
        let handler = CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
            let pending = pending
                .try_borrow_mut()
                .ok()
                .and_then(|mut slot| slot.take());
            if let Some((chosen, link)) = pending {
                chosen(link);
            }
            Ok(())
        }));
        let mut token = 0;
        item.add_CustomItemSelected(&handler, &mut token)?;
        args.MenuItems()?.InsertValueAtIndex(0, &item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_web_page_can_be_previewed() {
        let page = Some("https://example.test/a?b=1");
        for link in [
            "https://example.test/c",
            "http://other.test/",
            "https://example.test/c#part",
            "https://example.test/a?b=2#part",
        ] {
            assert_eq!(target(link, page).as_deref(), Some(link));
        }
        for link in [
            "javascript:alert(1)",
            "mailto:a@b.test",
            "tel:+62",
            "data:text/html,x",
            "blob:https://example.test/1",
            "file:///C:/a",
            "about:blank",
            "https://user:pass@example.test/",
            "https://example.test/a?b=1#part",
            "",
        ] {
            assert_eq!(target(link, page), None, "{link}");
        }
        assert!(target("https://example.test/#a", None).is_some());
    }

    #[test]
    fn only_the_chosen_key_on_a_real_click_asks_for_a_preview() {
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
        for other in [PeekTrigger::Alt, PeekTrigger::Off] {
            set_peek_trigger(other);
            assert!(!shift_click(true, shift, false, false));
        }
        set_peek_trigger(PeekTrigger::Shift);
        assert_eq!(PeekTrigger::parse(Some("alt")), PeekTrigger::Alt);
        assert_eq!(PeekTrigger::parse(Some("off")), PeekTrigger::Off);
        assert_eq!(PeekTrigger::parse(Some("x")), PeekTrigger::Shift);
        assert_eq!(PeekTrigger::parse(None), PeekTrigger::Shift);
    }
}
