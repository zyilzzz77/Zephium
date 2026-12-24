//! Which link a person just pressed. WebView2 reports what a click led to but
//! never whether a link was clicked, a form sent or a script went somewhere,
//! so the document is asked. The listener lives in a world of its own: the page
//! sees neither it nor what it tells, and cannot tell of a press in its place.
//! On YouTube it also passes on what the player-marker scriptlet tried. That
//! comes from the page's world and may be the page's own: a few are taken, and
//! only for the log, as [`super::player_notes`] reads them.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use webview2_com::DevToolsProtocolEventReceivedEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2DevToolsProtocolEventReceiver,
};
use windows::core::{HSTRING, PWSTR};
use zephium_core::link_peek::{PressedLink, MAX_LINK_BYTES};

use super::page_script::call;

const WORLD: &str = "zephium-links";
const BINDING: &str = "zephiumLinkPressed";
/// Longer than a slow press and the site's own handling of it take.
const FRESH: Duration = Duration::from_secs(3);
const MAX_EVENT_BYTES: usize = MAX_LINK_BYTES * 2 + 1024;

/// Both ends of a press are told: a site may swap the address in between.
const LISTEN: &str = r#"told => {
  if (globalThis.listening) return;
  globalThis.listening = true;
  const tell = event => {
    if (!event.isTrusted) return;
    const key = event.type === 'keydown';
    if (key && (event.key !== 'Enter' || event.repeat)) return;
    const link = event.composedPath().find(node =>
      node instanceof HTMLAnchorElement || node instanceof HTMLAreaElement);
    if (!link || !link.href) return;
    told(JSON.stringify({
      href: link.href,
      plain: (key || event.button === 0) &&
        !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey,
      download: link.hasAttribute('download'),
      opener: /(^|\s)opener(\s|$)/i.test(link.rel),
    }));
  };
  for (const type of ['mousedown', 'mouseup', 'keydown']) addEventListener(type, tell, true);
  if (location.hostname === 'www.youtube.com') {
    let since, passed;
    document.addEventListener('player-marker', ({ detail }) => {
      if (typeof detail !== 'string' || detail.length > 256) return;
      const now = performance.now();
      if (since === undefined || now - since >= 600000) [since, passed] = [now, 0];
      if ((passed += 1) <= 40) told(JSON.stringify({ player: detail }));
    }, true);
  }
}"#;
/// What a document told: a press, or what the player-marker scriptlet, which
/// runs in the page's own world, tried for a video.
enum Told {
    Press(PressedLink),
    Player(String),
}

static BOUND: AtomicU64 = AtomicU64::new(0);

/// The last press a view's document told of.
#[derive(Clone, Default)]
pub(crate) struct LinkPresses(Rc<RefCell<Option<(PressedLink, Instant)>>>);

impl LinkPresses {
    fn note(&self, link: PressedLink) {
        if let Ok(mut last) = self.0.try_borrow_mut() {
            *last = Some((link, Instant::now()));
        }
    }

    /// The press that led to `target`, for the one thing it led to.
    pub(crate) fn take(&self, target: &str) -> Option<PressedLink> {
        let mut last = self.0.try_borrow_mut().ok()?;
        let (link, _) = last.take_if(|(link, at)| at.elapsed() >= FRESH || link.href == target)?;
        (link.href == target).then_some(link)
    }

    /// Hears the presses told by this view's documents for as long as the
    /// result lives. What the player-marker scriptlet tells goes to the log
    /// where `notes` says so, which a private page's never does.
    pub(crate) fn hear(&self, core: &ICoreWebView2, notes: bool) -> Option<Hearing> {
        // SAFETY: a live view's core on its own thread; the strings outlive
        // the calls, and the handler owns what it uses.
        unsafe {
            let receiver = core
                .GetDevToolsProtocolEventReceiver(&HSTRING::from("Runtime.bindingCalled"))
                .ok()?;
            let presses = self.clone();
            let notes = notes.then(super::player_notes::Notes::default);
            let handler =
                DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                    let mut raw = PWSTR::null();
                    if args.is_some_and(|args| args.ParameterObjectAsJson(&mut raw).is_ok()) {
                        let told = super::take_pwstr_bounded(raw, MAX_EVENT_BYTES, MAX_EVENT_BYTES);
                        match told.and_then(|told| read(&told)) {
                            Some(Told::Press(link)) => presses.note(link),
                            Some(Told::Player(note)) => {
                                if let Some(notes) = &notes {
                                    notes.write(&note);
                                }
                            }
                            None => {}
                        }
                    }
                    Ok(())
                }));
            let mut token = 0;
            receiver
                .add_DevToolsProtocolEventReceived(&handler, &mut token)
                .ok()?;
            Some(Hearing { receiver, token })
        }
    }
}

fn read(event: &str) -> Option<Told> {
    let event: Value = serde_json::from_str(event).ok()?;
    if !event.get("name")?.as_str()?.starts_with(BINDING) {
        return None;
    }
    let payload = event.get("payload")?.as_str()?;
    if let Ok(told) = serde_json::from_str::<zephium_core::player_notes::Told>(payload) {
        return Some(Told::Player(told.player));
    }
    serde_json::from_str(payload)
        .ok()
        .filter(|link: &PressedLink| link.href.len() <= MAX_LINK_BYTES)
        .map(Told::Press)
}

/// Starts listening in the document on screen now. Each new one needs it: its
/// world is made first, for a binding reaches only a world that is there, and
/// each has a name of its own, for one name is given out only once.
pub(crate) fn listen(core: &ICoreWebView2, current: Rc<dyn Fn() -> bool>) {
    let next = core.clone();
    let _ = call(core, "Page.getFrameTree", json!({}), move |tree| {
        let frame = tree
            .as_ref()
            .and_then(|tree| tree.pointer("/frameTree/frame/id"))
            .and_then(Value::as_str);
        let Some(frame) = frame.filter(|_| current()) else {
            return;
        };
        let last = next.clone();
        let made = move |world: Option<Value>| {
            let context = world
                .as_ref()
                .and_then(|world| world.get("executionContextId"))
                .and_then(Value::as_i64)
                .filter(|id| *id > 0 && current());
            let Some(context) = context else {
                return;
            };
            let binding = format!("{BINDING}{}", BOUND.fetch_add(1, Ordering::Relaxed));
            let source = format!("({LISTEN})({binding})");
            let page = last.clone();
            let _ = call(
                &last,
                "Runtime.addBinding",
                json!({ "name": binding, "executionContextId": context }),
                move |bound| {
                    if bound.is_none() || !current() {
                        return;
                    }
                    let _ = call(
                        &page,
                        "Runtime.evaluate",
                        json!({ "expression": source, "contextId": context,
                            "userGesture": false, "silent": true }),
                        |_| {},
                    );
                },
            );
        };
        let _ = call(
            &next,
            "Page.createIsolatedWorld",
            json!({ "frameId": frame, "worldName": WORLD }),
            made,
        );
    });
}

pub(crate) struct Hearing {
    receiver: ICoreWebView2DevToolsProtocolEventReceiver,
    token: i64,
}

impl Drop for Hearing {
    fn drop(&mut self) {
        // SAFETY: removes this registration on the view's own thread.
        let _ = unsafe {
            self.receiver
                .remove_DevToolsProtocolEventReceived(self.token)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(name: &str, payload: &str) -> String {
        json!({"name": name, "payload": payload, "executionContextId": 4}).to_string()
    }

    fn pressed(event: &str) -> Option<PressedLink> {
        match read(event) {
            Some(Told::Press(link)) => Some(link),
            _ => None,
        }
    }

    #[test]
    fn a_player_s_note_is_never_a_press_nor_a_press_a_note() {
        let note = event(BINDING, r#"{"player":"{\"event\":\"gave_up\"}"}"#);
        assert!(pressed(&note).is_none());
        assert!(matches!(read(&note), Some(Told::Player(note)) if note.contains("gave_up")));
        let mixed = r#"{"player":"x","href":"https://a.test/","plain":true,"download":false,"opener":false}"#;
        assert!(read(&event(BINDING, mixed)).is_none());
    }

    #[test]
    fn only_a_whole_press_of_this_binding_is_heard() {
        let whole = r#"{"href":"https://a.test/","plain":true,"download":false,"opener":false}"#;
        assert_eq!(
            pressed(&event(BINDING, whole)).map(|link| link.href),
            Some("https://a.test/".into())
        );
        assert!(pressed(&event("other", whole)).is_none());
        for broken in ["", "{}", r#"{"href":1}"#, "[]"] {
            assert!(pressed(&event(BINDING, broken)).is_none());
        }
        let long = format!(
            r#"{{"href":"https://a.test/{}","plain":true,"download":false,"opener":false}}"#,
            "x".repeat(MAX_LINK_BYTES)
        );
        assert!(pressed(&event(BINDING, &long)).is_none());
    }

    #[test]
    fn a_press_answers_for_one_opening_of_its_own_address() {
        let presses = LinkPresses::default();
        let link = PressedLink {
            href: "https://a.test/".into(),
            plain: true,
            download: false,
            opener: false,
        };
        presses.note(link.clone());
        assert!(presses.take("https://b.test/").is_none());
        assert_eq!(presses.take("https://a.test/"), Some(link.clone()));
        assert!(presses.take("https://a.test/").is_none());
        if let Some(long_ago) = Instant::now().checked_sub(FRESH) {
            *presses.0.borrow_mut() = Some((link, long_ago));
            assert!(presses.take("https://b.test/").is_none());
            assert!(presses.take("https://a.test/").is_none());
        }
    }
}
