//! Clipboard history: what the person copies in Windows and in Zephium, kept
//! on this device while they have it switched on.
//!
//! A listener thread hears of each copy, decides whether it may be recorded
//! and reads it; a worker turns it into an entry, sealed for this Windows
//! account (`history.rs`). Nothing copied is ever logged: diagnostics carry
//! fixed reason codes only. Windows alone has the listener, so elsewhere
//! every command answers that there is no history.

use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager as _, WebviewWindow};
use tauri_specta::Event;
use zephium_store::clipboard::{ClipboardKindFilter, ClipboardSourceFilter};
use zephium_store::{ClipboardStoreCall, ClipboardStoreReply, SqliteStore};

use crate::{authorize, emit_to_privileged, shutdown_started, CallerPolicy, MAIN_LABEL};
use history::{Entry, History, Wanted};

#[cfg(target_os = "windows")]
mod capture;
#[cfg(target_os = "windows")]
pub(crate) use capture::{attach_engine, keep_screenshot, put_file, put_picture};
mod history;
#[cfg(any(target_os = "windows", test))]
mod picture;
#[cfg(any(target_os = "windows", test))]
mod source;
#[cfg(target_os = "windows")]
mod windows;

const EVENT_CHANGED: &str = "zephium:clipboard-changed";
const ENABLED: &str = "clipboard.enabled";
const RECORD_SOURCE: &str = "clipboard.record-source";
const EXPIRE: &str = "clipboard.expire";
const WINDOWS_SCREENSHOTS: &str = "screenshot.windows";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const MAX_ID_BYTES: usize = 64;

static SERVICE: OnceLock<Service> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Settings {
    enabled: bool,
    record_source: bool,
    /// Days an entry without a pin is kept after its last use.
    expire_days: Option<u16>,
    /// Screenshots Windows takes are saved with the browser's own.
    windows_screenshots: bool,
}

impl Settings {
    /// Whether anything copied is of interest.
    #[cfg(any(target_os = "windows", test))]
    fn listens(self) -> bool {
        self.enabled || self.windows_screenshots
    }

    fn read(read: impl Fn(&str) -> Option<String>) -> Self {
        let mut settings = Self {
            enabled: false,
            record_source: true,
            expire_days: None,
            windows_screenshots: true,
        };
        for key in [ENABLED, RECORD_SOURCE, EXPIRE, WINDOWS_SCREENSHOTS] {
            if let Some(value) = read(key) {
                settings.apply(key, &value);
            }
        }
        settings
    }

    /// True when `key` is one of these.
    fn apply(&mut self, key: &str, value: &str) -> bool {
        match key {
            ENABLED => self.enabled = value == "true",
            WINDOWS_SCREENSHOTS => self.windows_screenshots = value != "false",
            RECORD_SOURCE => self.record_source = value != "false",
            EXPIRE => self.expire_days = value.parse().ok().filter(|days| *days > 0),
            _ => return false,
        }
        true
    }
}

struct Service {
    app: AppHandle,
    history: History,
    settings: Mutex<Settings>,
    #[cfg(target_os = "windows")]
    running: Mutex<Option<capture::Running>>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

impl Service {
    fn settings(&self) -> Settings {
        *self.settings.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn expire(&self) {
        if let Some(days) = self.settings().expire_days {
            self.history.remove(ClipboardStoreCall::Expire {
                before: now_ms() - i64::from(days) * DAY_MS,
            });
        }
    }

    fn changed(&self) {
        emit_to_privileged(&self.app, MAIN_LABEL, EVENT_CHANGED, &ClipboardChanged {});
    }

    /// Follows the switch: a listener exists only while the history is on.
    #[cfg(target_os = "windows")]
    fn follow_switch(&'static self) {
        let mut running = self.running.lock().unwrap_or_else(|p| p.into_inner());
        if !self.settings().listens() || shutdown_started(&self.app) {
            if let Some(running) = running.take() {
                running.stop();
            }
        } else if running.is_none() {
            match capture::Running::start(self) {
                Ok(started) => *running = Some(started),
                Err(error) => note(format_args!("listener failed: {}", error.kind())),
            }
        }
    }
}

fn note(reason: std::fmt::Arguments<'_>) {
    crate::write_diagnostic(format_args!("clipboard: {reason}"));
}

/// Tidies the history in the background, sealing what an earlier version kept
/// plain, and starts listening when the person has it switched on.
pub(crate) fn init(app: AppHandle, store: Arc<SqliteStore>, data_dir: &std::path::Path) {
    if cfg!(not(target_os = "windows")) {
        return;
    }
    use zephium_core::ports::store::Store as _;
    let settings = Settings::read(|key| store.app_setting(key));
    let service = SERVICE.get_or_init(|| Service {
        app,
        history: History::new(store, data_dir.join("clipboard")),
        settings: Mutex::new(settings),
        #[cfg(target_os = "windows")]
        running: Mutex::new(None),
    });
    let started = std::thread::Builder::new()
        .name("zephium-clipboard-start".into())
        .spawn(move || {
            service.expire();
            service.history.tidy();
            #[cfg(target_os = "windows")]
            service.follow_switch();
        });
    if started.is_err() {
        note(format_args!("start failed"));
    }
}

/// Follows a changed preference.
pub(crate) fn preference_changed(key: &str, value: &str) {
    let Some(service) = SERVICE.get() else {
        return;
    };
    let ours = service
        .settings
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .apply(key, value);
    if !ours {
        return;
    }
    // Starting and stopping wait for a thread, which the caller must not.
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "windows")]
        service.follow_switch();
        service.expire();
        service.changed();
    });
}

/// Ends the listener before the store closes.
pub(crate) fn shutdown() {
    #[cfg(target_os = "windows")]
    if let Some(service) = SERVICE.get() {
        let running = service
            .running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(running) = running {
            running.stop();
        }
    }
}

/// `clipboard/<file>` of the media protocol, from the main chrome only.
pub(crate) fn serve(file: &str) -> Option<Vec<u8>> {
    SERVICE.get()?.history.picture(file)
}

// ── Commands ────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClipboardKind {
    All,
    Text,
    Image,
    Pinned,
}

#[derive(Clone, Copy, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClipboardFrom {
    All,
    Zephium,
    Windows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClipboardSourceKind {
    Zephium,
    Windows,
    Unknown,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
pub(crate) struct ClipboardItem {
    pub id: String,
    /// A preview of copied text; `clipboard_text` has all of it. None for a
    /// picture, and for a text that can no longer be read.
    pub text: Option<String>,
    /// The picture and its thumbnail, as files of the media protocol.
    pub image: Option<String>,
    pub thumbnail: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub chars: Option<u32>,
    pub lines: Option<u32>,
    pub bytes: u32,
    /// None when sources were not recorded.
    pub source: Option<ClipboardSourceKind>,
    pub app: Option<String>,
    pub site_host: Option<String>,
    pub site_title: Option<String>,
    pub pinned: bool,
    /// Unix seconds, which every number of the interface holds exactly.
    pub copied_at: u32,
    /// When it was last used again, if it ever was.
    pub used_at: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, specta::Type)]
pub(crate) struct ClipboardList {
    pub items: Vec<ClipboardItem>,
    pub matching: u32,
    pub total: u32,
    /// There are entries, sealed for another Windows account: only clearing
    /// them starts the history again.
    pub locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClipboardUse {
    /// The page in front took it.
    Pasted,
    /// It is on the clipboard, for the person to paste.
    Copied,
    Failed,
}

/// The history or its settings changed; whoever shows it asks again.
#[derive(Clone, Debug, Serialize, specta::Type, Event)]
pub(crate) struct ClipboardChanged {}

fn count(value: i64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn item(Entry { record, text }: Entry) -> ClipboardItem {
    ClipboardItem {
        id: record.id,
        text,
        image: record.image_file,
        thumbnail: record.thumb_file,
        width: record.width.map(count),
        height: record.height.map(count),
        chars: record.chars.map(count),
        lines: record.lines.map(count),
        bytes: count(record.byte_size),
        source: record.source.kind.map(|kind| match kind.as_str() {
            "zephium" => ClipboardSourceKind::Zephium,
            "windows" => ClipboardSourceKind::Windows,
            _ => ClipboardSourceKind::Unknown,
        }),
        app: record.source.app,
        site_host: record.source.site_host,
        site_title: record.source.site_title,
        pinned: record.pinned,
        copied_at: count(record.created_at / 1000),
        used_at: (record.last_used_at > record.created_at)
            .then(|| count(record.last_used_at / 1000)),
    }
}

/// Runs `work` off the caller's thread for the main chrome.
async fn run<T: Send + 'static>(
    caller: &WebviewWindow,
    command: &str,
    work: impl FnOnce(&'static Service) -> T + Send + 'static,
) -> Option<T> {
    if !authorize(caller, CallerPolicy::Main, command) || shutdown_started(caller.app_handle()) {
        return None;
    }
    let service = SERVICE.get()?;
    tauri::async_runtime::spawn_blocking(move || work(service))
        .await
        .ok()
}

/// Lists entries, the last used first. None when there is no history here.
#[tauri::command]
#[specta::specta]
pub(crate) async fn clipboard_list(
    caller: WebviewWindow,
    kind: ClipboardKind,
    from: ClipboardFrom,
    query: String,
    offset: u32,
    limit: u32,
) -> Option<ClipboardList> {
    run(&caller, "clipboard_list", move |service| {
        service.expire();
        let wanted = Wanted {
            kind: match kind {
                ClipboardKind::All => ClipboardKindFilter::All,
                ClipboardKind::Text => ClipboardKindFilter::Text,
                ClipboardKind::Image => ClipboardKindFilter::Image,
                ClipboardKind::Pinned => ClipboardKindFilter::Pinned,
            },
            source: match from {
                ClipboardFrom::All => ClipboardSourceFilter::All,
                ClipboardFrom::Zephium => ClipboardSourceFilter::Zephium,
                ClipboardFrom::Windows => ClipboardSourceFilter::Windows,
            },
            text: query,
            offset: offset as usize,
            limit: limit as usize,
        };
        service.history.list(&wanted).map(|listed| ClipboardList {
            items: listed.entries.into_iter().map(item).collect(),
            matching: count(listed.matching as i64),
            total: count(listed.total as i64),
            locked: listed.locked,
        })
    })
    .await
    .flatten()
}

/// The whole text of an entry.
#[tauri::command]
#[specta::specta]
pub(crate) async fn clipboard_text(caller: WebviewWindow, id: String) -> Option<String> {
    if id.len() > MAX_ID_BYTES {
        return None;
    }
    run(&caller, "clipboard_text", move |service| {
        service.history.get(&id).and_then(|entry| entry.text)
    })
    .await
    .flatten()
}

/// Puts an entry back on the clipboard and, when asked, pastes it into the
/// page in front.
#[tauri::command]
#[specta::specta]
pub(crate) async fn clipboard_use(caller: WebviewWindow, id: String, paste: bool) -> ClipboardUse {
    if id.len() > MAX_ID_BYTES {
        return ClipboardUse::Failed;
    }
    #[cfg(target_os = "windows")]
    let used = run(&caller, "clipboard_use", move |service| {
        capture::use_entry(service, &id, paste)
    })
    .await;
    #[cfg(not(target_os = "windows"))]
    let used = {
        let _ = (caller, paste);
        None
    };
    used.unwrap_or(ClipboardUse::Failed)
}

/// The quick panel opened, and takes the keyboard from the page; or it closed
/// without a choice, and the page has it back where its caret was.
#[tauri::command]
#[specta::specta]
pub(crate) async fn clipboard_panel(caller: WebviewWindow, open: bool) -> bool {
    if open {
        let chrome: &tauri::Webview = caller.as_ref();
        return authorize(&caller, CallerPolicy::Main, "clipboard_panel")
            && chrome.set_focus().is_ok();
    }
    #[cfg(target_os = "windows")]
    let returned = run(&caller, "clipboard_panel", capture::focus_front).await;
    #[cfg(not(target_os = "windows"))]
    let returned = None;
    returned.unwrap_or(false)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn clipboard_pin(caller: WebviewWindow, id: String, pinned: bool) -> bool {
    if id.len() > MAX_ID_BYTES {
        return false;
    }
    run(&caller, "clipboard_pin", move |service| {
        let done = matches!(
            service.history.call(ClipboardStoreCall::Pin { id, pinned }),
            ClipboardStoreReply::Bool(true)
        );
        service.changed();
        done
    })
    .await
    .unwrap_or(false)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn clipboard_delete(caller: WebviewWindow, id: String) -> bool {
    if id.len() > MAX_ID_BYTES {
        return false;
    }
    run(&caller, "clipboard_delete", move |service| {
        let done = service.history.remove(ClipboardStoreCall::Delete { id });
        service.changed();
        done
    })
    .await
    .unwrap_or(false)
}

/// Forgets every entry, or every one without a pin.
#[tauri::command]
#[specta::specta]
pub(crate) async fn clipboard_clear(caller: WebviewWindow, pinned_too: bool) -> bool {
    run(&caller, "clipboard_clear", move |service| {
        let done = if pinned_too {
            service.history.forget_all()
        } else {
            service
                .history
                .remove(ClipboardStoreCall::Clear { pinned_too })
        };
        service.changed();
        done
    })
    .await
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zephium_store::clipboard::{ClipboardRecord, ClipboardSource};

    #[test]
    fn the_history_is_off_until_it_is_switched_on() {
        let settings = Settings::read(|_| None);
        assert_eq!(
            settings,
            Settings {
                enabled: false,
                record_source: true,
                expire_days: None,
                windows_screenshots: true,
            }
        );
        let stored = Settings::read(|key| {
            Some(
                match key {
                    ENABLED => "true",
                    RECORD_SOURCE => "false",
                    _ => "30",
                }
                .into(),
            )
        });
        assert_eq!(
            stored,
            Settings {
                enabled: true,
                record_source: false,
                expire_days: Some(30),
                windows_screenshots: true,
            }
        );
        let mut changed = stored;
        assert!(changed.apply(EXPIRE, "never"));
        assert_eq!(changed.expire_days, None);
        assert!(!changed.apply("ui.material", "none"));
    }

    #[test]
    fn screenshots_alone_are_reason_to_listen() {
        let mut settings = Settings::read(|_| None);
        assert!(!settings.enabled && settings.listens());
        assert!(settings.apply(WINDOWS_SCREENSHOTS, "false"));
        assert!(!settings.listens());
        assert!(settings.apply(ENABLED, "true"));
        assert!(settings.listens());
    }

    #[test]
    fn an_entry_says_when_it_was_used_again() {
        let record = ClipboardRecord {
            id: "a".into(),
            hash: "0".repeat(64),
            sealed: true,
            is_image: false,
            preview: None,
            text: None,
            image_file: None,
            thumb_file: None,
            width: None,
            height: None,
            chars: Some(4),
            lines: Some(1),
            byte_size: 4,
            source: ClipboardSource {
                kind: Some("windows".into()),
                app: Some("Notepad".into()),
                app_exe: Some("notepad.exe".into()),
                ..Default::default()
            },
            pinned: false,
            created_at: 1_000,
            last_used_at: 1_000,
        };
        let text = Some("teks".to_owned());
        let fresh = item(Entry {
            record: record.clone(),
            text: text.clone(),
        });
        assert_eq!(fresh.text, text);
        assert_eq!(fresh.source, Some(ClipboardSourceKind::Windows));
        assert_eq!((fresh.copied_at, fresh.used_at), (1, None));
        let again = item(Entry {
            record: ClipboardRecord {
                last_used_at: 5_000,
                ..record
            },
            text,
        });
        assert_eq!(again.used_at, Some(5));
    }
}
