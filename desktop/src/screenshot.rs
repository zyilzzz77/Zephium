//! Screenshots of the page in front: taken by the page's own renderer, cut to
//! what the person chose, saved to a folder and put on the clipboard.
//!
//! A choice is made over the picture already taken, so what is saved is what
//! was seen, pixel for pixel, at any display scale. Pictures wait in memory
//! and are named by tokens; the interface never holds a path.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

use image::{DynamicImage, ImageFormat};
use serde::{Deserialize, Serialize};
use tauri::{Manager, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use zephium_app::Handle;
use zephium_core::ids::{ItemId, ProfileId};
use zephium_core::ports::store::Store as _;

use crate::{authorize, shutdown_started, CallerPolicy, APP_STORE};

const AUTO_SAVE: &str = "screenshot.auto-save";
const AUTO_COPY: &str = "screenshot.auto-copy";
/// Written only by the folder picker below, so no page of the interface can
/// point it anywhere.
const FOLDER: &str = "screenshot.folder";
/// Finished screenshots a notice may still name.
const KEPT: usize = 8;
const THUMBNAIL_SIDE: u32 = 360;
const MAX_NUMBER: u32 = 9_999;

/// A page as it was when its picture was taken.
#[derive(Clone, Debug)]
struct Page {
    private: bool,
    /// The regular page's storage and address; none for a private one.
    regular: Option<(ProfileId, String)>,
}

/// A picture waiting for the person to choose a part of it.
struct Waiting {
    token: String,
    png: Arc<Vec<u8>>,
    size: (u32, u32),
    page: Page,
}

struct Finished {
    token: String,
    /// Where it was saved, when it was.
    path: Option<PathBuf>,
    /// The picture itself, only while the notice may still need it.
    png: Option<Arc<Vec<u8>>>,
    thumbnail: Vec<u8>,
    private: bool,
}

#[derive(Default)]
struct Shots {
    waiting: Option<Waiting>,
    finished: VecDeque<Finished>,
    /// The page beneath an open link preview, to be shown dimmed.
    backdrop: Option<(String, Arc<Vec<u8>>)>,
    /// What Windows' own screenshots saved in this run were pictures of, the
    /// newest first: its tool puts one on the clipboard more than once.
    seen: VecDeque<[u8; 32]>,
    /// One saved while another program was in front, told once this one is.
    untold: Option<(ScreenshotView, std::time::Instant)>,
}

fn shots() -> MutexGuard<'static, Shots> {
    static SHOTS: Mutex<Shots> = Mutex::new(Shots {
        waiting: None,
        finished: VecDeque::new(),
        backdrop: None,
        seen: VecDeque::new(),
        untold: None,
    });
    SHOTS.lock().unwrap_or_else(|p| p.into_inner())
}

static ENGINE: OnceLock<Weak<zephium_engine::WebviewEngine>> = OnceLock::new();

pub(crate) fn attach_engine(engine: &Arc<zephium_engine::WebviewEngine>) {
    let _ = ENGINE.set(Arc::downgrade(engine));
}

// ── What the interface sees ─────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ScreenshotArea {
    /// The person draws what to keep over the picture.
    Region,
    Visible,
    Full,
}

/// Where a finished screenshot goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ScreenshotKeep {
    /// As the settings say.
    Settings,
    Copy,
    Save,
}

/// A part of the picture, in the picture's own pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub(crate) struct ScreenshotCut {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub(crate) struct ScreenshotFrame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub(crate) struct ScreenshotView {
    pub token: String,
    pub thumbnail: String,
    pub width: u32,
    pub height: u32,
    /// The saved file's name; none when it was only copied.
    pub file_name: Option<String>,
    pub copied: bool,
    /// Saving was asked for and failed.
    pub save_failed: bool,
    /// The page went on below what the picture holds.
    pub clamped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ScreenshotRefusal {
    /// No page is in front.
    NoPage,
    Busy,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ScreenshotReply {
    /// The picture to choose a part of, and where the page stands.
    Ready {
        token: String,
        image: String,
        width: u32,
        height: u32,
        frame: ScreenshotFrame,
    },
    Taken {
        shot: ScreenshotView,
    },
    Refused {
        reason: ScreenshotRefusal,
    },
}

fn refused(reason: ScreenshotRefusal) -> ScreenshotReply {
    ScreenshotReply::Refused { reason }
}

fn address(path: &str) -> String {
    if cfg!(target_os = "windows") {
        format!(
            "http://{}.localhost/screenshot/{path}",
            crate::media::SCHEME
        )
    } else {
        format!("{}://localhost/screenshot/{path}", crate::media::SCHEME)
    }
}

/// `screenshot/<token>` or `screenshot/<token>/small` of the media protocol.
/// Both are answered from memory: no name here ever reaches the disk.
pub(crate) fn serve(path: &str) -> Option<Vec<u8>> {
    let shots = shots();
    if let Some(token) = path.strip_suffix("/small") {
        return shots
            .finished
            .iter()
            .find(|shot| shot.token == token)
            .map(|shot| shot.thumbnail.clone());
    }
    let waiting = shots
        .waiting
        .as_ref()
        .filter(|waiting| waiting.token == path)
        .map(|waiting| &waiting.png);
    let backdrop = shots
        .backdrop
        .as_ref()
        .filter(|(token, _)| token == path)
        .map(|(_, picture)| picture);
    let picture = waiting.or(backdrop)?.clone();
    drop(shots);
    Some(picture.as_ref().clone())
}

/// The file of a saved screenshot, to be dragged out or copied.
pub(crate) fn saved_file(token: &str) -> Option<PathBuf> {
    shots()
        .finished
        .iter()
        .find(|shot| shot.token == token)?
        .path
        .clone()
}

// ── Names and files ─────────────────────────────────────────────────────

/// The host as a file's name may carry it.
fn host_part(url: &str) -> Option<String> {
    let url = tauri::Url::parse(url).ok()?;
    let host = url.host_str()?;
    let host: String = host
        .strip_prefix("www.")
        .unwrap_or(host)
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '.' => c.to_ascii_lowercase(),
            _ => '-',
        })
        .take(80)
        .collect();
    let host = host.trim_matches(['.', '-']);
    (!host.is_empty()).then(|| host.to_owned())
}

/// `zephium-<host>-<time>`. A private page leaves no host in the name.
fn stem(page: &Page, stamp: &str) -> String {
    let from = page
        .regular
        .as_ref()
        .filter(|_| !page.private)
        .and_then(|(_, url)| host_part(url));
    match from {
        Some(host) => format!("zephium-{host}-{stamp}"),
        None => format!("zephium-screenshot-{stamp}"),
    }
}

#[cfg(target_os = "windows")]
fn stamp() -> String {
    // SAFETY: a plain read of the clock.
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}

#[cfg(not(target_os = "windows"))]
fn stamp() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
        .to_string()
}

/// Writes the picture whole under a name nothing has yet: `-2`, `-3` and so on
/// when it does. Nothing already there is ever replaced.
fn save_in(folder: &Path, stem: &str, png: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write as _;
    let part = folder.join(format!(".zephium-{}.part", ItemId::generate()));
    let written = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)?;
        file.write_all(png)?;
        file.sync_all()?;
        drop(file);
        for number in 1..=MAX_NUMBER {
            let path = folder.join(if number == 1 {
                format!("{stem}.png")
            } else {
                format!("{stem}-{number}.png")
            });
            // Taking the name first keeps two at once from sharing it.
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => {
                    if let Err(error) = std::fs::rename(&part, &path) {
                        let _ = std::fs::remove_file(&path);
                        return Err(error);
                    }
                    return Ok(path);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(std::io::ErrorKind::AlreadyExists.into())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written
}

/// The same in a folder made when it is missing. Why it failed is noted,
/// never where.
fn save_quietly(folder: &Path, stem: &str, png: &[u8]) -> Option<PathBuf> {
    std::fs::create_dir_all(folder)
        .and_then(|()| save_in(folder, stem, png))
        .map_err(|error| {
            crate::write_diagnostic(format_args!("screenshot: not saved: {}", error.kind()));
        })
        .ok()
}

/// The folder the person chose, or `Screenshots` among the Space's downloads.
fn folder(profile: Option<ProfileId>) -> Option<PathBuf> {
    let chosen = APP_STORE
        .get()
        .and_then(|store| store.app_setting(FOLDER))
        .filter(|chosen| !chosen.is_empty())
        .map(PathBuf::from)
        .filter(|chosen| chosen.is_absolute());
    chosen.or_else(|| {
        crate::prism_downloads::downloads_folder(profile).map(|folder| folder.join("Screenshots"))
    })
}

fn setting(key: &str) -> bool {
    // Both are on until the person switches them off.
    APP_STORE
        .get()
        .and_then(|store| store.app_setting(key))
        .as_deref()
        != Some("false")
}

/// What to do with a picture: save it, copy it. One of the two always
/// happens, or taking it would have had no effect.
fn destinations(keep: ScreenshotKeep, auto_save: bool, auto_copy: bool) -> (bool, bool) {
    match keep {
        ScreenshotKeep::Copy => (false, true),
        ScreenshotKeep::Save => (true, false),
        ScreenshotKeep::Settings => (auto_save, auto_copy || !auto_save),
    }
}

// ── Pictures ────────────────────────────────────────────────────────────

fn encoded(picture: &DynamicImage) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    picture
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .ok()?;
    Some(bytes)
}

fn decoded(png: &[u8]) -> Option<DynamicImage> {
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(png), ImageFormat::Png);
    let mut limits = image::Limits::default();
    // Rows of full pages end a little under the engine's own limit.
    limits.max_alloc = Some(zephium_engine::MAX_SHOT_BYTES as u64 + 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

fn size_of(png: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::with_format(std::io::Cursor::new(png), ImageFormat::Png)
        .into_dimensions()
        .ok()
        .filter(|(width, height)| *width > 0 && *height > 0)
}

/// The part of `cut` that lies in a picture of `size`.
fn clamped(cut: ScreenshotCut, size: (u32, u32)) -> Option<ScreenshotCut> {
    let x = cut.x.min(size.0);
    let y = cut.y.min(size.1);
    let width = cut.width.min(size.0 - x);
    let height = cut.height.min(size.1 - y);
    (width > 0 && height > 0).then_some(ScreenshotCut {
        x,
        y,
        width,
        height,
    })
}

/// Cuts, saves and copies a picture, and remembers it for its notice.
fn finish(
    png: Arc<Vec<u8>>,
    size: (u32, u32),
    cut: Option<ScreenshotCut>,
    page: &Page,
    keep: ScreenshotKeep,
    below: bool,
) -> Option<ScreenshotView> {
    let picture = decoded(&png)?;
    let whole = ScreenshotCut {
        x: 0,
        y: 0,
        width: size.0,
        height: size.1,
    };
    let cut = clamped(cut.unwrap_or(whole), size)?;
    let (picture, png) = if cut == whole {
        (picture, png)
    } else {
        let part = picture.crop_imm(cut.x, cut.y, cut.width, cut.height);
        let bytes = Arc::new(encoded(&part)?);
        (part, bytes)
    };
    let thumbnail = if cut.width > THUMBNAIL_SIDE || cut.height > THUMBNAIL_SIDE {
        encoded(&picture.thumbnail(THUMBNAIL_SIDE, THUMBNAIL_SIDE))?
    } else {
        png.as_ref().clone()
    };
    drop(picture);

    let (save, copy) = destinations(keep, setting(AUTO_SAVE), setting(AUTO_COPY));
    let path = save
        .then(|| folder(page.regular.as_ref().map(|(profile, _)| *profile)))
        .flatten()
        .and_then(|folder| save_quietly(&folder, &stem(page, &stamp()), &png));
    let copied = copy && put_on_clipboard(&png, page);

    let save_failed = save && path.is_none();
    let mut view = remember(
        Finished {
            token: ItemId::generate().to_string(),
            path,
            png: Some(png),
            thumbnail,
            private: page.private,
        },
        (cut.width, cut.height),
        copied,
        below,
    );
    view.save_failed = save_failed;
    Some(view)
}

/// Holds a finished screenshot for its notice, which the result describes.
fn remember(shot: Finished, size: (u32, u32), copied: bool, clamped: bool) -> ScreenshotView {
    let view = ScreenshotView {
        thumbnail: address(&format!("{}/small", shot.token)),
        width: size.0,
        height: size.1,
        file_name: shot
            .path
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned()),
        copied,
        save_failed: false,
        clamped,
        token: shot.token.clone(),
    };
    let mut shots = shots();
    // Only the newest is held whole; an older saved one is read again.
    for older in &mut shots.finished {
        older.png = None;
    }
    shots.finished.push_front(shot);
    shots.finished.truncate(KEPT);
    view
}

fn put_on_clipboard(png: &[u8], page: &Page) -> bool {
    #[cfg(target_os = "windows")]
    {
        if !crate::clipboard::put_picture(png, page.private) {
            return false;
        }
        // A private page's picture is never written into the history.
        if let Some((profile, url)) = page.regular.as_ref().filter(|_| !page.private) {
            let _ = crate::clipboard::keep_screenshot(png, *profile, url);
        }
        true
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (png, page);
        false
    }
}

// ── Windows' own screenshots ────────────────────────────────────────────

/// Pictures remembered so that none is saved twice.
const SEEN: usize = 64;
/// How long a saved screenshot is still news to someone coming back.
const NEWS: std::time::Duration = std::time::Duration::from_secs(60);

fn first_time(seen: &mut VecDeque<[u8; 32]>, digest: [u8; 32]) -> bool {
    if seen.contains(&digest) {
        return false;
    }
    seen.push_front(digest);
    seen.truncate(SEEN);
    true
}

/// Saves a picture Windows' screenshot tool put on the clipboard beside the
/// browser's own, and shows its notice. The caller answers for it not being
/// one of a private window; the clipboard is left as it is.
#[cfg(target_os = "windows")]
pub(crate) fn keep_windows(png: &[u8], digest: [u8; 32]) {
    if !first_time(&mut shots().seen, digest) {
        return;
    }
    let Some(app) = APP.get() else {
        return;
    };
    let profile = app
        .try_state::<Handle>()
        .and_then(|shell| {
            shell
                .resolve_space_storage(None)
                .recv_timeout(std::time::Duration::from_secs(2))
                .ok()
                .flatten()
        })
        .filter(|info| !info.is_private)
        .map(|info| info.storage_profile);
    let name = format!("windows-screenshot-{}", stamp());
    let path = folder(profile).and_then(|folder| save_quietly(&folder, &name, png));
    let Some((path, size, picture)) =
        path.and_then(|path| Some((path, size_of(png)?, decoded(png)?)))
    else {
        return;
    };
    let Some(thumbnail) = encoded(&picture.thumbnail(THUMBNAIL_SIDE, THUMBNAIL_SIDE)) else {
        return;
    };
    let view = remember(
        Finished {
            token: ItemId::generate().to_string(),
            path: Some(path),
            png: None,
            thumbnail,
            private: false,
        },
        size,
        true,
        false,
    );
    tell(app, view);
}

/// Shows the notice where the person is: now, or when they come back soon.
fn tell(app: &tauri::AppHandle, view: ScreenshotView) {
    let front = app
        .get_webview_window(crate::MAIN_LABEL)
        .is_some_and(|window| window.is_focused().unwrap_or(false));
    if front {
        crate::emit_to_privileged(app, crate::MAIN_LABEL, EVENT_TAKEN, &view);
    } else {
        shots().untold = Some((view, std::time::Instant::now()));
    }
}

/// The main window came to the front.
pub(crate) fn window_focused(app: &tauri::AppHandle) {
    let untold = shots().untold.take();
    if let Some((view, _)) = untold.filter(|(_, at)| at.elapsed() < NEWS) {
        crate::emit_to_privileged(app, crate::MAIN_LABEL, EVENT_TAKEN, &view);
    }
}

pub(crate) const EVENT_TAKEN: &str = "zephium:screenshot-taken";
static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

pub(crate) fn init(app: tauri::AppHandle) {
    let _ = APP.set(app);
}

// ── Commands ────────────────────────────────────────────────────────────

fn admitted(caller: &WebviewWindow, command: &str) -> bool {
    authorize(caller, CallerPolicy::Main, command) && !shutdown_started(caller.app_handle())
}

#[cfg(target_os = "windows")]
async fn picture_of_page(
    caller: &WebviewWindow,
    area: zephium_engine::ShotArea,
) -> Result<(zephium_engine::PageShot, Page), ScreenshotRefusal> {
    use std::time::Duration;
    const ASK_WITHIN: Duration = Duration::from_secs(2);
    const TAKE_WITHIN: Duration = Duration::from_secs(20);
    let shell = caller
        .app_handle()
        .try_state::<Handle>()
        .ok_or(ScreenshotRefusal::Failed)?
        .inner()
        .clone();
    let context = tauri::async_runtime::spawn_blocking(move || {
        shell
            .window_context()
            .recv_timeout(ASK_WITHIN)
            .ok()
            .flatten()
    })
    .await
    .ok()
    .flatten()
    .ok_or(ScreenshotRefusal::Failed)?;
    let tab = match area {
        zephium_engine::ShotArea::Backdrop => context.beneath,
        _ => context.tab,
    }
    .ok_or(ScreenshotRefusal::NoPage)?;
    // What is not known to be a regular page is treated as a private one.
    let page = Page {
        private: context.private_shown || context.page.is_none(),
        regular: context.page.map(|page| (page.storage_profile, page.url)),
    };
    let engine = ENGINE
        .get()
        .and_then(Weak::upgrade)
        .ok_or(ScreenshotRefusal::Failed)?;
    let (send, receive) = tokio::sync::oneshot::channel();
    engine.page_shot(tab, area, move |shot| {
        let _ = send.send(shot);
    });
    let shot = tokio::time::timeout(TAKE_WITHIN, receive)
        .await
        .ok()
        .and_then(Result::ok)
        .flatten()
        .ok_or(ScreenshotRefusal::Failed)?;
    Ok((shot, page))
}

/// Takes the page in front. A region waits for `screenshot_finish`.
#[tauri::command]
#[specta::specta]
pub(crate) async fn screenshot_take(
    caller: WebviewWindow,
    area: ScreenshotArea,
) -> ScreenshotReply {
    if !admitted(&caller, "screenshot_take") {
        return refused(ScreenshotRefusal::Failed);
    }
    #[cfg(target_os = "windows")]
    {
        static ONE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let Ok(_one) = ONE.try_acquire() else {
            return refused(ScreenshotRefusal::Busy);
        };
        let pages = if area == ScreenshotArea::Full {
            zephium_engine::ShotArea::Full
        } else {
            zephium_engine::ShotArea::Visible
        };
        let (shot, page) = match picture_of_page(&caller, pages).await {
            Ok(taken) => taken,
            Err(reason) => return refused(reason),
        };
        let done = tauri::async_runtime::spawn_blocking(move || {
            let size = size_of(&shot.png)?;
            let png = Arc::new(shot.png);
            if area != ScreenshotArea::Region {
                return finish(
                    png,
                    size,
                    None,
                    &page,
                    ScreenshotKeep::Settings,
                    shot.clamped,
                )
                .map(|shot| ScreenshotReply::Taken { shot });
            }
            let token = ItemId::generate().to_string();
            shots().waiting = Some(Waiting {
                token: token.clone(),
                png,
                size,
                page,
            });
            Some(ScreenshotReply::Ready {
                image: address(&token),
                token,
                width: size.0,
                height: size.1,
                frame: ScreenshotFrame {
                    x: shot.frame.x,
                    y: shot.frame.y,
                    width: shot.frame.width,
                    height: shot.frame.height,
                },
            })
        })
        .await;
        done.ok()
            .flatten()
            .unwrap_or_else(|| refused(ScreenshotRefusal::Failed))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = area;
        refused(ScreenshotRefusal::Failed)
    }
}

/// Keeps the chosen part of a waiting picture, all of it without a choice.
#[tauri::command]
#[specta::specta]
pub(crate) async fn screenshot_finish(
    caller: WebviewWindow,
    token: String,
    cut: Option<ScreenshotCut>,
    keep: ScreenshotKeep,
) -> ScreenshotReply {
    if !admitted(&caller, "screenshot_finish") {
        return refused(ScreenshotRefusal::Failed);
    }
    let waiting = shots().waiting.take_if(|waiting| waiting.token == token);
    let Some(waiting) = waiting else {
        return refused(ScreenshotRefusal::Failed);
    };
    tauri::async_runtime::spawn_blocking(move || {
        finish(waiting.png, waiting.size, cut, &waiting.page, keep, false)
    })
    .await
    .ok()
    .flatten()
    .map_or_else(
        || refused(ScreenshotRefusal::Failed),
        |shot| ScreenshotReply::Taken { shot },
    )
}

/// A picture of the page in front, for a link preview to show dimmed around
/// itself; `open` false forgets it. None when it could not be taken in time.
#[tauri::command]
#[specta::specta]
pub(crate) async fn peek_backdrop(caller: WebviewWindow, open: bool) -> Option<String> {
    if !admitted(&caller, "peek_backdrop") {
        return None;
    }
    shots().backdrop = None;
    if !open {
        return None;
    }
    #[cfg(target_os = "windows")]
    {
        let taken = picture_of_page(&caller, zephium_engine::ShotArea::Backdrop);
        let (shot, _) = tokio::time::timeout(std::time::Duration::from_millis(900), taken)
            .await
            .ok()?
            .ok()?;
        let token = ItemId::generate().to_string();
        shots().backdrop = Some((token.clone(), Arc::new(shot.png)));
        Some(address(&token))
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Where the pointer stands in the window, in physical pixels: a link preview
/// grows out of the link that was just pressed. None when it is elsewhere.
#[tauri::command]
#[specta::specta]
pub(crate) fn peek_origin(caller: WebviewWindow) -> Option<(f64, f64)> {
    if !admitted(&caller, "peek_origin") {
        return None;
    }
    let (pointer, corner) = (
        caller.cursor_position().ok()?,
        caller.inner_position().ok()?,
    );
    let size = caller.inner_size().ok()?;
    let at = (
        pointer.x - f64::from(corner.x),
        pointer.y - f64::from(corner.y),
    );
    let inside = (0.0..f64::from(size.width)).contains(&at.0)
        && (0.0..f64::from(size.height)).contains(&at.1);
    inside.then_some(at)
}

/// Forgets a waiting picture.
#[tauri::command]
#[specta::specta]
pub(crate) fn screenshot_cancel(caller: WebviewWindow, token: String) -> bool {
    authorize(&caller, CallerPolicy::Main, "screenshot_cancel")
        && shots()
            .waiting
            .take_if(|waiting| waiting.token == token)
            .is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ScreenshotAction {
    Copy,
    Open,
    Reveal,
    /// The notice went away: the picture need not be held any longer.
    Release,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn screenshot_action(
    caller: WebviewWindow,
    token: String,
    action: ScreenshotAction,
) -> bool {
    if !admitted(&caller, "screenshot_action") {
        return false;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let found = {
            let mut shots = shots();
            let Some(shot) = shots.finished.iter_mut().find(|shot| shot.token == token) else {
                return false;
            };
            if action == ScreenshotAction::Release {
                shot.png = None;
                return true;
            }
            (shot.path.clone(), shot.png.clone(), shot.private)
        };
        let (path, png, private) = found;
        #[cfg(target_os = "windows")]
        match action {
            ScreenshotAction::Copy => png
                .map(|png| png.as_ref().clone())
                .or_else(|| path.and_then(|path| std::fs::read(path).ok()))
                .is_some_and(|png| crate::clipboard::put_picture(&png, private)),
            ScreenshotAction::Open | ScreenshotAction::Reveal => {
                path.filter(|path| path.is_file()).is_some_and(|path| {
                    crate::media::windows_shell_path(&path, action == ScreenshotAction::Reveal)
                })
            }
            ScreenshotAction::Release => true,
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (path, png, private);
            false
        }
    })
    .await
    .unwrap_or(false)
}

/// The Space in front, none for a private one.
async fn shown_profile(caller: &WebviewWindow) -> Option<ProfileId> {
    let shell = caller.app_handle().try_state::<Handle>()?.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        shell
            .resolve_space_storage(None)
            .recv_timeout(std::time::Duration::from_secs(2))
            .ok()
            .flatten()
    })
    .await
    .ok()
    .flatten()
    .filter(|info| !info.is_private)
    .map(|info| info.storage_profile)
}

/// The folder screenshots are saved in, to be shown.
#[tauri::command]
#[specta::specta]
pub(crate) async fn screenshot_folder(caller: WebviewWindow) -> Option<String> {
    if !admitted(&caller, "screenshot_folder") {
        return None;
    }
    let profile = shown_profile(&caller).await;
    tauri::async_runtime::spawn_blocking(move || folder(profile))
        .await
        .ok()?
        .map(|folder| folder.to_string_lossy().into_owned())
}

/// Lets the person pick the folder, or puts the usual one back. Answers with
/// the folder used from now on, none when nothing changed.
#[tauri::command]
#[specta::specta]
pub(crate) async fn screenshot_choose_folder(caller: WebviewWindow, usual: bool) -> Option<String> {
    if !admitted(&caller, "screenshot_choose_folder") {
        return None;
    }
    let app = caller.app_handle().clone();
    let saved = tauri::async_runtime::spawn_blocking(move || {
        let chosen = if usual {
            String::new()
        } else {
            let picked = app
                .dialog()
                .file()
                .blocking_pick_folder()?
                .into_path()
                .ok()?;
            if !picked.is_absolute() || !picked.is_dir() {
                return None;
            }
            picked.to_str()?.to_owned()
        };
        APP_STORE
            .get()?
            .set_app_setting(FOLDER.to_owned(), chosen)
            .then_some(())
    })
    .await
    .ok()
    .flatten();
    saved?;
    screenshot_folder(caller).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(private: bool, url: &str) -> Page {
        Page {
            private,
            regular: Some((ProfileId::generate(), url.into())),
        }
    }

    #[test]
    fn a_name_carries_the_host_and_nothing_else_of_the_address() {
        let name = |url: &str| stem(&page(false, url), "20261223-101500");
        assert_eq!(
            name("https://www.Example.com/a/b?token=rahasia#x"),
            "zephium-example.com-20261223-101500"
        );
        assert_eq!(
            name("https://user:pass@shop.test:8443/../../c"),
            "zephium-shop.test-20261223-101500"
        );
        for odd in ["http://[::1]:3000/", "data:text/html,x", "file:///C:/a/b"] {
            let name = name(odd);
            assert!(
                name.bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.')),
                "{name}"
            );
            assert!(!name.contains(".."), "{name}");
        }
        assert_eq!(
            stem(&page(true, "https://example.com/"), "1"),
            "zephium-screenshot-1"
        );
    }

    #[test]
    fn saving_numbers_a_taken_name_and_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let names: Vec<String> = (0..3)
            .map(|n| {
                let path = save_in(folder.path(), "zephium-a.test-1", &[n]).unwrap();
                assert_eq!(std::fs::read(&path).unwrap(), [n]);
                path.file_name().unwrap().to_string_lossy().into_owned()
            })
            .collect();
        assert_eq!(
            names,
            [
                "zephium-a.test-1.png",
                "zephium-a.test-1-2.png",
                "zephium-a.test-1-3.png"
            ]
        );
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 3);
        assert!(save_in(&folder.path().join("missing"), "a", &[1]).is_err());
    }

    #[test]
    fn a_choice_stays_inside_the_picture() {
        let cut = |x, y, width, height| ScreenshotCut {
            x,
            y,
            width,
            height,
        };
        assert_eq!(
            clamped(cut(10, 10, 100, 50), (200, 100)),
            Some(cut(10, 10, 100, 50))
        );
        assert_eq!(
            clamped(cut(150, 80, 1000, u32::MAX), (200, 100)),
            Some(cut(150, 80, 50, 20))
        );
        assert_eq!(clamped(cut(200, 0, 10, 10), (200, 100)), None);
        assert_eq!(clamped(cut(0, 0, 0, 10), (200, 100)), None);
    }

    #[test]
    fn a_cut_holds_exactly_the_chosen_pixels() {
        let picture =
            image::RgbaImage::from_fn(40, 30, |x, y| image::Rgba([x as u8, y as u8, 7, 255]));
        let png = encoded(&DynamicImage::from(picture)).unwrap();
        assert_eq!(size_of(&png), Some((40, 30)));
        let part = decoded(&png).unwrap().crop_imm(5, 6, 10, 4).into_rgba8();
        assert_eq!(part.dimensions(), (10, 4));
        assert_eq!(part.get_pixel(0, 0).0, [5, 6, 7, 255]);
        assert_eq!(part.get_pixel(9, 3).0, [14, 9, 7, 255]);
    }

    #[test]
    fn taking_a_screenshot_always_leaves_it_somewhere() {
        use ScreenshotKeep::{Copy, Save, Settings};
        assert_eq!(destinations(Settings, true, true), (true, true));
        assert_eq!(destinations(Settings, true, false), (true, false));
        assert_eq!(destinations(Settings, false, false), (false, true));
        assert_eq!(destinations(Copy, true, true), (false, true));
        assert_eq!(destinations(Save, false, true), (true, false));
    }

    #[test]
    fn a_picture_windows_offers_twice_is_saved_once() {
        let mut seen = VecDeque::new();
        assert!(first_time(&mut seen, [1; 32]));
        assert!(!first_time(&mut seen, [1; 32]));
        for n in 2..=u8::try_from(SEEN).unwrap() + 1 {
            assert!(first_time(&mut seen, [n; 32]));
        }
        assert_eq!(seen.len(), SEEN);
        assert!(first_time(&mut seen, [1; 32]), "long forgotten");
    }

    #[test]
    fn pictures_are_served_by_token_alone() {
        shots().waiting = Some(Waiting {
            token: "token-a".into(),
            png: Arc::new(vec![1, 2, 3]),
            size: (1, 1),
            page: page(true, "https://a.test/"),
        });
        assert_eq!(serve("token-a"), Some(vec![1, 2, 3]));
        for other in ["token-b", "token-a/small", "", "../token-a", "token-a/x"] {
            assert_eq!(serve(other), None, "{other}");
        }
        shots().waiting = None;
        assert_eq!(serve("token-a"), None);
        assert_eq!(saved_file("token-a"), None);
    }
}
