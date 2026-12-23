//! What the clipboard history asks of page views: which of them a process
//! belongs to, and to paste into one.
//!
//! The paste is the page's own editing command, sent to that view alone, so
//! it cannot land in another window that came to the front meanwhile.

use zephium_core::ids::{ItemId, ProfileId};
use zephium_core::ports::engine::Partition;

use super::EngineHost;

/// Whose pages a browser process serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageProcess {
    /// The pages of one regular Space's storage.
    Regular(ProfileId),
    /// The private window's pages.
    Private,
}

/// A process serving any private page is private, whatever else it serves.
fn owner(partitions: impl IntoIterator<Item = Partition>) -> Option<PageProcess> {
    let mut found = None;
    for partition in partitions {
        match partition {
            Partition::Ephemeral(_) => return Some(PageProcess::Private),
            Partition::Default(profile) | Partition::Persistent(profile) => {
                found = Some(PageProcess::Regular(profile));
            }
        }
    }
    found
}

impl EngineHost {
    /// The pages process `id` serves, or none of ours.
    pub(crate) fn page_process(&self, id: u32) -> Option<PageProcess> {
        use wry::WebViewExtWindows;
        owner(self.views.iter().filter_map(|(item, observed)| {
            let mut process = 0;
            // SAFETY: reads the live view's process id on its UI thread.
            unsafe { observed.view.webview().BrowserProcessId(&mut process) }.ok()?;
            (process == id)
                .then(|| self.partitions.get(item).copied())
                .flatten()
        }))
    }

    /// Takes a picture of page `id`, as long as it shows the same document.
    pub(crate) fn page_shot(
        &self,
        id: ItemId,
        area: crate::ShotArea,
        done: Box<dyn FnOnce(Option<crate::PageShot>)>,
    ) {
        let Some(observed) = self.views.get(&id) else {
            return done(None);
        };
        let permit = observed.event_permit.clone();
        let navigation = observed.navigation.clone();
        let Some((epoch, committed)) = navigation.committed_snapshot() else {
            return done(None);
        };
        let current = std::rc::Rc::new(move || {
            permit.active_token().is_some()
                && navigation.matches_committed_snapshot(epoch, &committed)
        });
        crate::platform::imp::page_shot::capture(&observed.view, area, current, done);
    }

    /// Gives page `id` the keyboard and pastes the clipboard where its caret
    /// is. `done` hears whether the page took it; false leaves the clipboard
    /// for the person to paste.
    pub(crate) fn paste_into_page(&self, id: ItemId, done: Box<dyn FnOnce(bool)>) {
        use wry::WebViewExtWindows;

        let Some(observed) = self.views.get(&id).filter(|_| self.focus_page(id)) else {
            return done(false);
        };
        let permit = observed.event_permit.clone();
        let current = std::rc::Rc::new(move || permit.active_token().is_some());
        paste(&observed.view.webview(), current, done);
    }
}

/// A key event naming no key, so it matches no shortcut of the page: it only
/// carries the editing command.
pub(super) const PASTE_COMMAND: &str = r#"{"type":"rawKeyDown","commands":["paste"]}"#;

/// Watches where the caret is, out of the page's sight: a page took a paste
/// when it handled the event itself, as editors do, or its field changed. A
/// caret in another site's frame cannot be watched.
const WATCH_PASTE: &str = r#"(() => {
  let at = document.activeElement;
  const documents = [document];
  for (let depth = 0; at && depth < 16; depth++) {
    const inside = at.shadowRoot && at.shadowRoot.activeElement;
    if (inside) { at = inside; continue; }
    if (at.localName !== 'iframe' && at.localName !== 'frame') break;
    let inner = null;
    try { inner = at.contentDocument; } catch {}
    if (!inner) return false;
    documents.push(inner);
    at = inner.activeElement;
  }
  // A plain field says it changed even when it took nothing of a picture.
  const state = () => (!at ? '' : typeof at.value === 'string'
    ? `${at.selectionStart} ${at.selectionEnd} ${at.value}` : at.innerHTML);
  const before = state();
  globalThis.pasted = new Promise(done => {
    let timer = 0;
    const listen = act => {
      for (const from of documents) {
        from[act]('paste', heard, true);
        from[act]('input', changed, true);
      }
    };
    const end = taken => { clearTimeout(timer); listen('removeEventListener'); done(taken); };
    const changed = () => { if (state() !== before) end(true); };
    // Whoever handles it has done so by the time the event has gone by.
    const heard = event => setTimeout(() => {
      if (event.defaultPrevented) return end(true);
      clearTimeout(timer);
      timer = setTimeout(end, 150, false);
    }, 0);
    listen('addEventListener');
    timer = setTimeout(end, 700, false);
  });
  return true;
})()"#;

/// Sends the paste to the view and answers whether the page took it. One that
/// could not be watched is believed to have: a second paste by hand would
/// leave the content there twice.
#[cfg(target_os = "windows")]
pub(super) fn paste(
    core: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2,
    current: std::rc::Rc<dyn Fn() -> bool>,
    done: Box<dyn FnOnce(bool)>,
) {
    use crate::platform::imp::{evaluate_isolated, protocol_call, IsolatedScript};
    use serde_json::Value;

    let script = |source: &str| IsolatedScript {
        world: "zephium-clipboard",
        source: source.into(),
        gesture: false,
    };
    let (ask, next, still) = (script("globalThis.pasted"), core.clone(), current.clone());
    evaluate_isolated(core, script(WATCH_PASTE), current, move |watched| {
        if !still() {
            return done(false);
        }
        let watched = watched == Some(Value::Bool(true));
        let command = serde_json::from_str(PASTE_COMMAND).unwrap_or_default();
        let done = std::rc::Rc::new(std::cell::Cell::new(Some(done)));
        let (answer, after) = (done.clone(), next.clone());
        let sent = protocol_call(&next, "Input.dispatchKeyEvent", command, move |sent| {
            let Some(done) = answer.take() else {
                return;
            };
            if sent.is_none() || !watched {
                return done(sent.is_some());
            }
            evaluate_isolated(&after, ask, still, move |taken| {
                done(taken != Some(Value::Bool(false)));
            });
        });
        if !sent {
            if let Some(done) = done.take() {
                done(false);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_with_any_private_page_is_private() {
        let (a, b) = (ProfileId::from(1), ProfileId::from(2));
        assert_eq!(owner([]), None);
        assert_eq!(
            owner([Partition::Persistent(a)]),
            Some(PageProcess::Regular(a))
        );
        for order in [
            [Partition::Persistent(a), Partition::Ephemeral(b)],
            [Partition::Ephemeral(b), Partition::Persistent(a)],
        ] {
            assert_eq!(owner(order), Some(PageProcess::Private));
        }
    }
}
