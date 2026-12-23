//! Handing a finished file to another program: dragged out of the interface,
//! or copied to be pasted. The interface names a download or a screenshot,
//! never a path; which file that is, and whether it may be handed over, is
//! decided here.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{Manager, WebviewWindow};
use zephium_app::{Command, Handle};
use zephium_core::downloads::{DownloadCall, DownloadCompletion, DownloadResponse};
use zephium_core::ids::ProfileId;

use crate::{authorize, shutdown_started, CallerPolicy};

#[cfg(target_os = "windows")]
pub(crate) mod windows;

const FIND_WITHIN: Duration = Duration::from_secs(5);
/// Endings of files something is still writing.
const UNFINISHED: &[&str] = &[
    "part",
    "partial",
    "crdownload",
    "download",
    "opdownload",
    "tmp",
];

/// A finished file, as the interface knows it.
#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum HandoffFile {
    /// A completed job of the Space's download manager.
    Prism {
        space_id: Option<String>,
        id: String,
    },
    /// A completed browser download of a profile.
    Download { profile: String, id: String },
    /// A saved screenshot, by the token its notice carries.
    Screenshot { token: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HandoffOutcome {
    /// Another program took the file.
    Dropped,
    /// Let go where nothing takes files, or with Escape.
    Cancelled,
    /// The file is on the clipboard.
    Copied,
    /// The file was moved, renamed or deleted.
    Missing,
    Failed,
}

/// The file at `path` as it may be handed over: a whole, regular file, itself
/// and not a link standing in for one.
fn finished_file(path: &Path) -> Option<PathBuf> {
    let unfinished = path
        .extension()
        .and_then(|ending| ending.to_str())
        .is_some_and(|ending| {
            UNFINISHED
                .iter()
                .any(|known| ending.eq_ignore_ascii_case(known))
        });
    if unfinished
        || !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
        || !std::fs::symlink_metadata(path).ok()?.is_file()
    {
        return None;
    }
    std::fs::canonicalize(path).ok()
}

/// The path of a browser download whose file is still the one it saved.
async fn downloaded(caller: &WebviewWindow, profile: &str, id: String) -> Option<PathBuf> {
    let profile = ProfileId::parse(profile).filter(|known| known.to_string() == profile)?;
    let call = DownloadCall::Locate { id };
    if !call.validate() {
        return None;
    }
    let (send, receive) = tokio::sync::oneshot::channel();
    let shell = caller.app_handle().try_state::<Handle>()?.inner().clone();
    if !shell.dispatch(Command::DownloadCall {
        expected_profile: profile,
        call: Box::new(call),
        done: DownloadCompletion::new(move |response| {
            let _ = send.send(response);
        }),
    }) {
        return None;
    }
    match tokio::time::timeout(FIND_WITHIN, receive)
        .await
        .ok()?
        .ok()?
    {
        DownloadResponse::Located { path } => Some(path),
        _ => None,
    }
}

async fn find(caller: &WebviewWindow, file: HandoffFile) -> Option<PathBuf> {
    let path = match file {
        HandoffFile::Prism { space_id, id } => {
            crate::prism_downloads::completed_file(caller, space_id, id).await?
        }
        HandoffFile::Download { profile, id } => downloaded(caller, &profile, id).await?,
        HandoffFile::Screenshot { token } => crate::screenshot::saved_file(&token)?,
    };
    tauri::async_runtime::spawn_blocking(move || finished_file(&path))
        .await
        .ok()?
}

fn admitted(caller: &WebviewWindow, command: &str) -> bool {
    authorize(caller, CallerPolicy::Main, command) && !shutdown_started(caller.app_handle())
}

/// One drag at a time: there is one pointer.
static DRAGGING: AtomicBool = AtomicBool::new(false);

struct Dragging;

impl Dragging {
    fn begin() -> Option<Self> {
        (!DRAGGING.swap(true, Ordering::AcqRel)).then_some(Self)
    }
}

impl Drop for Dragging {
    fn drop(&mut self) {
        DRAGGING.store(false, Ordering::Release);
    }
}

/// Starts a system drag of a finished file from under the pointer, and
/// answers when it ends.
#[tauri::command]
#[specta::specta]
pub(crate) async fn file_drag(caller: WebviewWindow, file: HandoffFile) -> HandoffOutcome {
    if !admitted(&caller, "file_drag") {
        return HandoffOutcome::Failed;
    }
    let Some(dragging) = Dragging::begin() else {
        return HandoffOutcome::Cancelled;
    };
    let Some(path) = find(&caller, file).await else {
        return HandoffOutcome::Missing;
    };
    #[cfg(target_os = "windows")]
    {
        let (send, receive) = tokio::sync::oneshot::channel();
        let window = caller.clone();
        let scheduled = caller.run_on_main_thread(move || {
            let done = move |outcome| {
                drop(dragging);
                let _ = send.send(outcome);
            };
            match window.hwnd() {
                Ok(window) => windows::start(window, path, done),
                Err(_) => done(HandoffOutcome::Failed),
            }
        });
        if scheduled.is_err() {
            return HandoffOutcome::Failed;
        }
        receive.await.unwrap_or(HandoffOutcome::Failed)
    }
    #[cfg(not(target_os = "windows"))]
    {
        drop((path, dragging));
        HandoffOutcome::Failed
    }
}

/// Puts a finished file on the clipboard, to be pasted as a file.
#[tauri::command]
#[specta::specta]
pub(crate) async fn file_copy(caller: WebviewWindow, file: HandoffFile) -> HandoffOutcome {
    if !admitted(&caller, "file_copy") {
        return HandoffOutcome::Failed;
    }
    let Some(path) = find(&caller, file).await else {
        return HandoffOutcome::Missing;
    };
    #[cfg(target_os = "windows")]
    {
        let copied =
            tauri::async_runtime::spawn_blocking(move || crate::clipboard::put_file(&path)).await;
        if copied.unwrap_or(false) {
            HandoffOutcome::Copied
        } else {
            HandoffOutcome::Failed
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        drop(path);
        HandoffOutcome::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_regular_file_is_handed_over() {
        let folder = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(folder.path()).unwrap();
        for name in ["foto.PNG", "arsip.zip", "tanpa-akhiran"] {
            std::fs::write(root.join(name), b"x").unwrap();
            assert_eq!(finished_file(&root.join(name)), Some(root.join(name)));
        }
        for name in ["film.part", "film.mp4.crdownload", "FILM.TMP"] {
            std::fs::write(root.join(name), b"x").unwrap();
            assert_eq!(finished_file(&root.join(name)), None, "{name}");
        }
        std::fs::create_dir(root.join("folder")).unwrap();
        assert_eq!(finished_file(&root.join("folder")), None);
        assert_eq!(finished_file(&root.join("hilang.png")), None);
        assert_eq!(finished_file(Path::new("foto.PNG")), None);
        // Joined onto a `\\?\` path, `..` would be resolved right away.
        let climbing = folder.path().join("folder").join("..").join("foto.PNG");
        assert_eq!(finished_file(&climbing), None);
    }

    #[test]
    fn one_drag_runs_at_a_time() {
        let first = Dragging::begin();
        assert!(first.is_some());
        assert!(Dragging::begin().is_none());
        drop(first);
        assert!(Dragging::begin().is_some());
    }

    #[test]
    fn the_interface_cannot_name_a_path() {
        let named = serde_json::from_str::<HandoffFile>(
            r#"{"kind":"prism","space_id":null,"id":"1","path":"C:\\a"}"#,
        );
        assert!(named.is_err());
        assert!(serde_json::from_str::<HandoffFile>(r#"{"kind":"path","path":"C:\\a"}"#).is_err());
    }
}
