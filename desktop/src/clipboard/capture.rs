//! From a copy to an entry, and from an entry back to the clipboard.

use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Mutex, Weak};
use std::time::Duration;

use tauri::Manager as _;
use zephium_app::Handle;
use zephium_engine::{PageProcess, WebviewEngine};
use zephium_store::clipboard::ClipboardSource;
use zephium_store::ClipboardStoreCall;

use super::source::{self, Facts, Front, Origin, Pages, Skip};
use super::windows::{self, Content, Listener, Payload, Program};
use super::{note, now_ms, picture, ClipboardUse, Service};

/// Longest wait for the shell or the UI thread to say what is in front. A
/// late answer means the copy is not recorded.
const ASK_WITHIN: Duration = Duration::from_millis(600);
const PASTE_WITHIN: Duration = Duration::from_secs(2);
/// Copies waiting for the worker. Each may hold a whole picture.
const BACKLOG: usize = 2;

/// A copy as the listener read it.
struct Copied {
    payload: Payload,
    origin: Origin,
    program: Option<Program>,
    front: Front,
    at: i64,
}

pub(super) struct Running {
    listener: Listener,
}

impl Running {
    pub(super) fn start(service: &'static Service) -> std::io::Result<Self> {
        let (send, receive) = mpsc::sync_channel::<Copied>(BACKLOG);
        // It ends when the listener lets go of the sender.
        std::thread::Builder::new()
            .name("zephium-clipboard-work".into())
            .spawn(move || {
                let mut tally = Tally::default();
                while let Ok(copied) = receive.recv() {
                    match keep(service, copied) {
                        Ok(()) => service.changed(),
                        Err(skip) => tally.note(skip),
                    }
                }
            })?;
        // What is on the clipboard already was copied before it was asked for.
        let mut seen = windows::sequence();
        let mut tally = Tally::default();
        let listener = Listener::start(move || {
            let sequence = windows::sequence();
            if sequence == seen {
                return;
            }
            seen = sequence;
            if let Err(skip) = take(service, sequence, &send) {
                tally.note(skip);
            }
        })?;
        Ok(Self { listener })
    }

    pub(super) fn stop(self) {
        self.listener.stop();
    }
}

/// Notes a reason only when it differs from the one before.
#[derive(Default)]
struct Tally(Option<Skip>);

impl Tally {
    fn note(&mut self, skip: Skip) {
        if self.0.replace(skip) != Some(skip) && skip != Skip::Own {
            note(format_args!("not recorded: {}", skip.code()));
        }
    }
}

/// Judges a copy, and only then reads it.
fn take(service: &Service, sequence: u32, send: &SyncSender<Copied>) -> Result<(), Skip> {
    let (origin, program, front) = judge(service)?;
    // Without the history only a screenshot is looked at, nothing else read.
    let enabled = service.settings().enabled;
    if !enabled && !screenshot(&program) {
        return Ok(());
    }
    // The tool can copy the text in a picture too, which is not one.
    let payload = windows::read(sequence, !enabled)?;
    send.try_send(Copied {
        payload,
        origin,
        program,
        front,
        at: now_ms(),
    })
    .map_err(|error| match error {
        TrySendError::Full(_) | TrySendError::Disconnected(_) => Skip::Backlog,
    })
}

/// Whether Windows' own screenshot tool made the copy.
fn screenshot(program: &Option<Program>) -> bool {
    program
        .as_ref()
        .and_then(Program::exe)
        .is_some_and(|exe| source::takes_screenshots(&exe))
}

fn judge(service: &Service) -> Result<(Origin, Option<Program>, Front), Skip> {
    let (owner, owner_named) = windows::owner();
    // Unanswered, a private window may be in front.
    let context = service
        .app
        .try_state::<Handle>()
        .ok_or(Skip::OwnerUnknown)?
        .window_context()
        .recv_timeout(ASK_WITHIN)
        .ok()
        .flatten()
        .ok_or(Skip::OwnerUnknown)?;
    let program = owner.map(windows::program);
    let own_process = owner == Some(std::process::id());
    let mut facts = Facts {
        private_open: context.private_open,
        private_shown: context.private_shown,
        private_recent: context.private_recent,
        owner_named,
        ours: own_process,
        child_of_ours: program
            .as_ref()
            .is_some_and(|program| program.child_of_ours),
        pages: None,
        exe: program.as_ref().and_then(Program::exe),
    };
    // Asked of every page process, not only of those known to be ours: who
    // started it is the weaker sign.
    if let Some(program) = program.as_ref().filter(|program| program.webview) {
        facts.pages = pages_of(program.id)?;
        facts.ours = facts.pages.is_none() && serves_interface(service, program.id);
    }
    let origin = source::classify(&facts)?;
    let front = Front {
        page: context
            .page
            .map(|page| (page.storage_profile, page.url, page.title)),
        own_page: context.own_page,
    };
    Ok((origin, program, front))
}

fn engine() -> Option<std::sync::Arc<WebviewEngine>> {
    ENGINE.get().and_then(Weak::upgrade)
}

static ENGINE: std::sync::OnceLock<Weak<WebviewEngine>> = std::sync::OnceLock::new();

pub(crate) fn attach_engine(engine: &std::sync::Arc<WebviewEngine>) {
    let _ = ENGINE.set(std::sync::Arc::downgrade(engine));
}

/// Whose pages a process serves. No answer is not "none": it is refused.
fn pages_of(id: u32) -> Result<Option<Pages>, Skip> {
    let (reply, answer) = mpsc::sync_channel(1);
    engine()
        .ok_or(Skip::OwnerUnknown)?
        .page_process(id, move |pages| {
            let _ = reply.try_send(pages);
        });
    answer
        .recv_timeout(ASK_WITHIN)
        .map(|pages| {
            pages.map(|pages| match pages {
                PageProcess::Regular(profile) => Pages::Regular(profile),
                PageProcess::Private => Pages::Private,
            })
        })
        .map_err(|_| Skip::OwnerUnknown)
}

/// Whether a process draws one of the browser's own windows.
fn serves_interface(service: &Service, id: u32) -> bool {
    let (reply, answers) = mpsc::channel();
    for window in service.app.webview_windows().into_values() {
        let reply = reply.clone();
        let _ = window.with_webview(move |view| {
            let mut process = 0;
            // SAFETY: Tauri supplies the live controller on its UI thread.
            let read = unsafe {
                view.controller()
                    .CoreWebView2()
                    .and_then(|core| core.BrowserProcessId(&mut process))
            };
            let _ = reply.send(read.is_ok().then_some(process));
        });
    }
    drop(reply);
    let deadline = std::time::Instant::now() + ASK_WITHIN;
    while let Ok(process) =
        answers.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
    {
        if process == Some(id) {
            return true;
        }
    }
    false
}

fn source_of(copied: &Copied) -> ClipboardSource {
    match copied.origin {
        Origin::Zephium(profile) => source::zephium(profile, &copied.front),
        Origin::Windows => copied
            .program
            .as_ref()
            .and_then(|program| {
                let described = windows::packaged_name(program.app)
                    .or_else(|| windows::description(program.path.as_deref()?));
                Some(source::windows(described.as_deref(), &program.exe()?))
            })
            .unwrap_or_else(source::unknown),
        Origin::Unknown => source::unknown(),
    }
}

/// Turns a copy into an entry. Runs on the worker thread.
fn keep(service: &Service, copied: Copied) -> Result<(), Skip> {
    let settings = service.settings();
    let shot = settings.windows_screenshots && screenshot(&copied.program);
    // Switched off while it waited.
    if !settings.enabled && !shot {
        return Ok(());
    }
    let source = if settings.record_source {
        source_of(&copied)
    } else {
        ClipboardSource::default()
    };
    let decoded = match copied.payload {
        // Switched off since it was read.
        Payload::Text(_) if !settings.enabled => return Ok(()),
        Payload::Text(text) => return service.history.keep_text(&text, source, copied.at),
        Payload::Png(bytes) => picture::decode_file(&bytes)?,
        Payload::Dib(bytes) => picture::decode_dib(&bytes)?,
        Payload::File(path) => {
            let size = std::fs::metadata(&path)
                .ok()
                .filter(std::fs::Metadata::is_file)
                .ok_or(Skip::Unsupported)?
                .len();
            if size > picture::MAX_PNG_BYTES as u64 {
                return Err(Skip::TooLarge);
            }
            picture::decode_file(&std::fs::read(&path).map_err(|_| Skip::Unsupported)?)?
        }
    };
    let picture = picture::prepare(decoded)?;
    if shot {
        crate::screenshot::keep_windows(&picture.png, picture.digest);
    }
    if !settings.enabled {
        return Ok(());
    }
    service.history.keep_picture(&picture, source, copied.at)
}

/// Puts an entry on the clipboard as it was copied, moves it to the top, and
/// pastes it into the page in front when asked.
pub(super) fn use_entry(service: &Service, id: &str, paste: bool) -> ClipboardUse {
    let Some(entry) = service.history.get(id) else {
        return ClipboardUse::Failed;
    };
    let written = match (&entry.text, &entry.record.image_file) {
        (Some(text), _) => windows::write(&Content::Text(text), false),
        (None, Some(file)) => {
            let Some(png) = service.history.picture(file) else {
                return ClipboardUse::Failed;
            };
            let Some(dib) = picture::dib_of(&png) else {
                return ClipboardUse::Failed;
            };
            windows::write(
                &Content::Picture {
                    png: &png,
                    dib: &dib,
                },
                false,
            )
        }
        (None, None) => Err(Skip::Unsupported),
    };
    if let Err(skip) = written {
        note(format_args!("not written: {}", skip.code()));
        return ClipboardUse::Failed;
    }
    let _ = service.history.call(ClipboardStoreCall::Touch {
        id: entry.record.id,
        at: now_ms(),
    });
    service.changed();
    if paste && paste_in_front(service) {
        ClipboardUse::Pasted
    } else {
        ClipboardUse::Copied
    }
}

/// Puts one file on the clipboard, for the person to paste where it belongs.
/// The history leaves it out: what it lists is what was copied, not files
/// the browser itself hands over.
pub(crate) fn put_file(path: &std::path::Path) -> bool {
    let Some(path) = crate::media::plain_windows_path(path) else {
        return false;
    };
    crate::file_handoff::windows::drop_files(&path)
        .is_some_and(|list| windows::write(&Content::File(&list), false).is_ok())
}

/// Puts a picture of a page on the clipboard. One of a private page asks
/// every clipboard history, Windows' own included, to leave it out.
pub(crate) fn put_picture(png: &[u8], private: bool) -> bool {
    picture::dib_of(png)
        .is_some_and(|dib| windows::write(&Content::Picture { png, dib: &dib }, private).is_ok())
}

/// Lists a picture taken of a regular page in the history, while the person
/// keeps one. The page is named by its host alone; the caller answers for it
/// not being private.
pub(crate) fn keep_screenshot(
    png: &[u8],
    storage_profile: zephium_core::ids::ProfileId,
    url: &str,
) -> bool {
    let Some(service) = super::SERVICE.get() else {
        return false;
    };
    let settings = service.settings();
    if !settings.enabled {
        return false;
    }
    let source = if settings.record_source {
        let mut source = source::zephium(
            Some(storage_profile),
            &Front {
                page: Some((storage_profile, url.to_owned(), String::new())),
                own_page: None,
            },
        );
        source.site_title = None;
        source
    } else {
        ClipboardSource::default()
    };
    let kept = picture::decode_file(png)
        .and_then(picture::prepare)
        .and_then(|picture| service.history.keep_picture(&picture, source, now_ms()));
    match kept {
        Ok(()) => {
            service.changed();
            true
        }
        Err(skip) => {
            note(format_args!("screenshot not kept: {}", skip.code()));
            false
        }
    }
}

/// One paste at a time, so two quick choices cannot cross.
static PASTING: Mutex<()> = Mutex::new(());

/// The page in front, unless one of the browser's own covers it.
fn front_tab(service: &Service) -> Option<zephium_core::ids::ItemId> {
    service
        .app
        .try_state::<Handle>()?
        .window_context()
        .recv_timeout(ASK_WITHIN)
        .ok()
        .flatten()?
        .tab
}

/// Gives the page in front the keyboard back.
pub(super) fn focus_front(service: &Service) -> bool {
    use zephium_core::ports::engine::{Engine as _, NativeDispatch};
    let (Some(tab), Some(engine)) = (front_tab(service), engine()) else {
        return false;
    };
    engine.focus_page(tab) != NativeDispatch::Rejected
}

fn paste_in_front(service: &Service) -> bool {
    let _pasting = PASTING.lock().unwrap_or_else(|p| p.into_inner());
    let (Some(tab), Some(engine)) = (front_tab(service), engine()) else {
        return false;
    };
    let (reply, answer) = mpsc::sync_channel(1);
    engine.paste_into_page(tab, move |pasted| {
        let _ = reply.try_send(pasted);
    });
    answer.recv_timeout(PASTE_WITHIN).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_reason_is_noted_once() {
        let mut tally = Tally::default();
        tally.note(Skip::Excluded);
        assert_eq!(tally.0, Some(Skip::Excluded));
        tally.note(Skip::Busy);
        assert_eq!(tally.0, Some(Skip::Busy));
    }
}
