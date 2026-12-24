//! Composition of the Prism download manager: privileged IPC commands for
//! the chrome, throttled progress events, the WebView2 download handoff, the
//! in-page media pill and the managed yt-dlp/ffmpeg tools.
//!
//! Every command runs for the Space the chrome names (or the active one) and
//! uses that Space's `storage_profile`. Cookies and proxy credentials are
//! passed in memory only and never logged; diagnostics carry fixed reason
//! codes only.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager as _, WebviewWindow};
use tauri_specta::Event;
use zephium_app::Handle;
use zephium_core::downloads::{DownloadPreferences, DownloadStoreCall, DownloadStoreReply};
use zephium_core::ids::{ItemId, ProfileId, SpaceId};
use zephium_core::ports::store::Store as _;
use zephium_engine::{
    GrabBlocked, GrabbedMedia, MediaGrabButtons, MediaGrabObserved, MediaIntentKind, WebviewEngine,
};
use zephium_prism::{
    AudioBatch, AudioCollection, CollectionType, DownloadErrorHelp, FileStart, FreshSignIn,
    MediaProbeView, MediaRefusal, MediaSite, MediaStart, PageFile, PageSource, PostClip,
    PrismErrorCode, PrismJobView, PrismManager, PrismProxy, PrismProxyMode, PrismSettings,
    PrismStatus, PrismStorePort, SignInUse, ToolInstallProgress, ToolsView, VideoPreset,
};

use crate::{authorize, emit_to_privileged, shutdown_started, CallerPolicy, APP_STORE, MAIN_LABEL};

pub(crate) mod fallback;
mod images;
mod indicator;
mod network;

const EVENT_JOB: &str = "zephium:prism-job";
const EVENT_TOOLS: &str = "zephium:prism-tools";
const EVENT_MEDIA: &str = "zephium:prism-media";
const EVENT_PICKER: &str = "zephium:prism-picker";
const EVENT_NOTICE: &str = "zephium:prism-notice";
const RESOLVE_SPACE_TIMEOUT: Duration = Duration::from_secs(2);
const PREFERENCES_TIMEOUT: Duration = Duration::from_secs(2);
const COOKIE_TIMEOUT: Duration = Duration::from_secs(3);
const THUMBNAIL_TIMEOUT: Duration = Duration::from_secs(10);
const JOB_EVENT_INTERVAL: Duration = Duration::from_millis(200);
const MAX_PENDING_QUICK: usize = 16;
/// Most clips of one post handed to yt-dlp (X allows four items a post).
const MAX_POST_CLIPS: usize = 4;

static MANAGER: OnceLock<PrismManager> = OnceLock::new();
static ENGINE: OnceLock<Weak<WebviewEngine>> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();
static INSTALLING: AtomicBool = AtomicBool::new(false);

fn settings_cache() -> &'static Mutex<HashMap<ProfileId, PrismSettings>> {
    static CACHE: OnceLock<Mutex<HashMap<ProfileId, PrismSettings>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What a Space asked for before the media tools were installed.
enum Pending {
    Media(Box<MediaStart>),
    Audio(AudioBatch),
}

fn pending_quick() -> &'static Mutex<Vec<(ProfileId, Pending)>> {
    static PENDING: OnceLock<Mutex<Vec<(ProfileId, Pending)>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(Vec::new()))
}

fn hold_for_tools(profile: ProfileId, start: Pending) {
    let mut pending = pending_quick().lock().unwrap_or_else(|p| p.into_inner());
    if pending.len() < MAX_PENDING_QUICK {
        pending.push((profile, start));
    }
}

fn take_pending() -> Vec<(ProfileId, Pending)> {
    std::mem::take(&mut *pending_quick().lock().unwrap_or_else(|p| p.into_inner()))
}

fn last_emitted() -> &'static Mutex<HashMap<String, (Instant, PrismStatus)>> {
    static LAST: OnceLock<Mutex<HashMap<String, (Instant, PrismStatus)>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(HashMap::new()))
}

fn manager() -> Option<&'static PrismManager> {
    MANAGER.get()
}

/// Settings of a Space without IO (UI-thread safe): the last ones read or
/// saved, else the defaults.
fn cached_settings(profile: ProfileId) -> PrismSettings {
    settings_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&profile)
        .cloned()
        .unwrap_or_default()
}

fn remember_settings(profile: ProfileId, settings: &PrismSettings) {
    settings_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(profile, settings.clone());
}

fn note(reason: &'static str) {
    eprintln!("prism: {reason}");
}

// ── Events ──────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type, Event)]
pub(crate) struct PrismJobChanged {
    pub job: PrismJobView,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type, Event)]
pub(crate) struct PrismToolsChanged {
    pub status: Option<ToolsView>,
    pub progress: Option<ToolInstallProgress>,
    pub installing: bool,
    pub failed: bool,
}

/// A video the page shows, re-validated.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub(crate) struct DetectedMediaView {
    pub url: String,
    pub site: MediaSite,
    pub title: Option<String>,
    pub thumbnail_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type, Event)]
pub(crate) struct PrismMediaDetected {
    pub tab_id: String,
    pub media: Vec<DetectedMediaView>,
}

/// A song by name, cleaned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub(crate) struct AudioTrackView {
    pub artist: String,
    pub title: String,
}

/// Songs a page named, to look up by name; nothing is taken from the page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub(crate) struct AudioLookupView {
    /// The playlist's or album's name; none for a single song.
    pub collection: Option<String>,
    /// The album's artist.
    pub collection_artist: Option<String>,
    pub collection_type: Option<CollectionType>,
    /// The folder several of them are saved in, inside the Space's own.
    pub folder: Option<String>,
    pub tracks: Vec<AudioTrackView>,
    /// How many songs the list has; more than `tracks` when the page had
    /// not loaded them all or the list is over the cap.
    pub total: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type, Event)]
pub(crate) struct PrismPickerRequested {
    pub tab_id: String,
    pub media: DetectedMediaView,
    /// Set when the press named songs rather than a video.
    pub lookup: Option<AudioLookupView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PrismNoticeKind {
    MediaStarted,
    /// Sound alone: songs looked up by name, or a video's audio.
    AudioStarted,
    /// Started without the YouTube sign-in the Space lends: none was read.
    SignInUnread,
    FileTakenOver,
    NeedsTools,
    Refused,
    /// The fallback API took over a post yt-dlp could not read.
    FallbackStarted,
    /// yt-dlp and the fallback API both failed for the post.
    FallbackFailed,
    /// yt-dlp could not read a TikTok or Instagram post (a TikTok photo
    /// post, a login wall) and the Space has no fallback API turned on.
    FallbackOff,
    /// Every item of a post is being saved.
    PostStarted,
    /// Only some items of a post could be saved (`counts`).
    PostPartial,
    /// The post's video is only fed from the page's memory.
    VideoUnsupported,
    ImageStarted,
    /// The image's server refused it (403).
    ImageForbidden,
    /// The server answered with something that is no image.
    ImageNotAnImage,
    /// The image is kept inside the page itself (`data:` or `blob:`).
    ImageInline,
    ImageFailed,
}

/// How many of a post's items are saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub(crate) struct PostCounts {
    pub saved: u32,
    pub total: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type, Event)]
pub(crate) struct PrismNotice {
    pub kind: PrismNoticeKind,
    pub site: Option<MediaSite>,
    pub title: Option<String>,
    pub job_id: Option<String>,
    pub counts: Option<PostCounts>,
}

fn emit_notice(notice: PrismNotice) {
    if let Some(app) = APP.get() {
        emit_to_privileged(app, MAIN_LABEL, EVENT_NOTICE, &notice);
    }
}

/// Says that `job` began; sound alone is never called a video, and a sign-in
/// that was wanted but could not be read is not passed over.
fn started_notice(job: &PrismJobView, title: Option<String>) -> PrismNotice {
    PrismNotice {
        kind: if job.sign_in == Some(SignInUse::Unread) {
            PrismNoticeKind::SignInUnread
        } else if job.is_audio() {
            PrismNoticeKind::AudioStarted
        } else {
            PrismNoticeKind::MediaStarted
        },
        site: job.media_site,
        title,
        job_id: Some(job.id.clone()),
        counts: None,
    }
}

fn emit_tools(status: Option<ToolsView>, progress: Option<ToolInstallProgress>, failed: bool) {
    if let Some(app) = APP.get() {
        let payload = PrismToolsChanged {
            status,
            progress,
            installing: INSTALLING.load(Ordering::Acquire),
            failed,
        };
        emit_to_privileged(app, MAIN_LABEL, EVENT_TOOLS, &payload);
    }
}

/// Status changes go out at once; byte progress at most every 200 ms.
fn emit_job(job: PrismJobView) {
    images::job_changed(&job);
    indicator::job_changed(&job);
    let due = {
        let mut last = last_emitted().lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        let due = last.get(&job.id).is_none_or(|(at, status)| {
            *status != job.status || now.duration_since(*at) >= JOB_EVENT_INTERVAL
        });
        if due {
            if last.len() > 4096 {
                last.clear();
            }
            last.insert(job.id.clone(), (now, job.status));
        }
        due
    };
    if due {
        if let Some(app) = APP.get() {
            emit_to_privileged(app, MAIN_LABEL, EVENT_JOB, &PrismJobChanged { job });
        }
    }
}

// ── Composition ─────────────────────────────────────────────────────────

fn proxy_for(profile: ProfileId) -> PrismProxy {
    let outbound = zephium_engine::outbound_proxy_for(profile);
    let mode = match outbound.mode {
        zephium_core::network::ProxyMode::Direct => PrismProxyMode::Direct,
        zephium_core::network::ProxyMode::Manual => PrismProxyMode::Manual,
        _ => PrismProxyMode::System,
    };
    let url = outbound
        .url
        .as_deref()
        .and_then(|u| zephium_prism::Url::parse(u).ok());
    PrismProxy {
        mode: if mode == PrismProxyMode::Manual && url.is_none() {
            PrismProxyMode::System
        } else {
            mode
        },
        url,
        username: outbound.username.clone(),
        password: outbound.password.as_ref().map(|p| p.as_str().to_string()),
        bypass: outbound.bypass.clone(),
    }
}

/// The system Downloads folder (created when missing).
fn downloads_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let known = {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{
            FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
        };
        // SAFETY: the returned buffer is freed exactly once below.
        unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) }
            .ok()
            .and_then(|p| {
                let path = unsafe { p.to_string() }.ok().map(PathBuf::from);
                unsafe { CoTaskMemFree(Some(p.0.cast())) };
                path
            })
    };
    #[cfg(not(target_os = "windows"))]
    let known: Option<PathBuf> = None;
    let dir = known.or_else(|| {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(|home| PathBuf::from(home).join("Downloads"))
    })?;
    if !dir.is_dir() {
        let _ = std::fs::create_dir_all(&dir);
    }
    dir.is_dir().then_some(dir)
}

/// Where a Space's downloads go: the folder it picked, else the system one.
/// None when the pick is unreadable, gone or replaced, so that nothing lands
/// somewhere the person did not choose. Blocks on the store and the disk.
fn destination(profile: ProfileId) -> Option<PathBuf> {
    let (sender, reply) = std::sync::mpsc::sync_channel(1);
    let asked = APP_STORE.get()?.download_call(
        profile,
        DownloadStoreCall::Preferences,
        Box::new(move |reply| {
            let _ = sender.send(reply);
        }),
    );
    if !asked {
        return None;
    }
    match reply.recv_timeout(PREFERENCES_TIMEOUT) {
        Ok(DownloadStoreReply::Preferences(preferences)) => destination_for(
            &preferences,
            downloads_dir,
            zephium_engine::is_picked_download_directory,
        ),
        _ => {
            note("destination unavailable: preferences");
            None
        }
    }
}

fn destination_for(
    preferences: &DownloadPreferences,
    system: impl FnOnce() -> Option<PathBuf>,
    is_picked: impl Fn(&std::path::Path, &str) -> bool,
) -> Option<PathBuf> {
    let Some(directory) = preferences.directory.as_deref() else {
        return system();
    };
    let identity = preferences.directory_identity.as_deref()?;
    if !is_picked(std::path::Path::new(directory), identity) {
        note("destination unavailable: picked folder");
        return None;
    }
    // Without its prefix a path is read by Win32's rules, which drop a
    // trailing dot or space and reserve device names: it is used only
    // when it still leads to the very folder that was picked.
    let plain = plain_path(directory);
    let picked = std::path::Path::new(directory);
    Some(if plain == picked || is_picked(&plain, identity) {
        plain
    } else {
        picked.to_path_buf()
    })
}

/// The picker keeps `\\?\C:\…`, which yt-dlp and ffmpeg do not all accept. Only
/// a drive path short enough to need no prefix loses it.
fn plain_path(directory: &str) -> PathBuf {
    const MAX_PLAIN: usize = 200;
    let plain = directory.strip_prefix(r"\\?\").filter(|rest| {
        let bytes = rest.as_bytes();
        bytes.len() <= MAX_PLAIN
            && bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && &bytes[1..3] == b":\\"
    });
    PathBuf::from(plain.unwrap_or(directory))
}

/// `destination` from an async command, off its thread.
async fn destination_of(profile: ProfileId) -> Option<PathBuf> {
    tauri::async_runtime::spawn_blocking(move || destination(profile))
        .await
        .ok()
        .flatten()
}

/// Builds the manager, registers the browser handoff and the media pill.
pub(crate) fn init(app: AppHandle, data_dir: &std::path::Path) {
    let Some(store) = APP_STORE.get().cloned() else {
        return;
    };
    let _ = APP.set(app);
    let tools = data_dir.join("tools");
    let _ = std::fs::create_dir_all(&tools);
    let manager = PrismManager::new(
        tools,
        store as Arc<dyn PrismStorePort>,
        Arc::new(proxy_for),
        Arc::new(emit_job),
    );
    fallback::install(&manager);
    manager.set_network_watch(Arc::new(network::seen));
    if MANAGER.set(manager).is_err() {
        return;
    }
    zephium_engine::set_prism_handoff(zephium_engine::PrismHandoff {
        wants: Arc::new(|profile, total| {
            let s = cached_settings(profile);
            if !s.accelerate_browser_downloads {
                note("handoff skipped: disabled");
                return false;
            }
            let Some(t) = total else {
                note("handoff skipped: unknown_total_bytes");
                return false;
            };
            if t < s.accelerate_min_bytes().max(1) {
                note("handoff skipped: below_min_size");
                return false;
            }
            true
        }),
        take: Arc::new(|request| {
            tauri::async_runtime::spawn_blocking(move || take_browser_download(request));
        }),
    });
    zephium_engine::set_media_grab_hooks(
        Arc::new(|observed| {
            tauri::async_runtime::spawn(async move { media_observed(observed).await });
        }),
        Arc::new(|profile| {
            let settings = cached_settings(profile);
            MediaGrabButtons {
                videos: settings.floating_button,
                search_images: settings.image_button_search,
                web_images: settings.image_button_web,
            }
        }),
    );
}

pub(crate) fn attach_engine(engine: &Arc<WebviewEngine>) {
    let _ = ENGINE.set(Arc::downgrade(engine));
}

pub(crate) fn shutdown() {
    if let Some(manager) = manager() {
        manager.shutdown();
    }
}

fn take_browser_download(request: zephium_engine::PrismHandoffRequest) {
    let notice =
        take_browser_download_with(manager(), destination(request.storage_profile), request);
    emit_notice(notice);
}

fn take_browser_download_with(
    manager: Option<&PrismManager>,
    dir: Option<PathBuf>,
    request: zephium_engine::PrismHandoffRequest,
) -> PrismNotice {
    let refused = || PrismNotice {
        kind: PrismNoticeKind::Refused,
        site: None,
        title: None,
        job_id: None,
        counts: None,
    };
    let Ok(url) = zephium_prism::validate_url(&request.url) else {
        note("handoff refused: url");
        return refused();
    };
    let Some(dir) = dir else {
        note("handoff refused: destination");
        return refused();
    };
    let Some(manager) = manager else {
        note("handoff refused: unavailable");
        return refused();
    };
    match manager.start_file(
        request.storage_profile,
        FileStart {
            url,
            dir,
            file_name: request.file_name,
            cookies: request.cookies,
            referer: None,
            user_agent: None,
            page: None,
        },
    ) {
        Ok(job) => PrismNotice {
            kind: PrismNoticeKind::FileTakenOver,
            site: None,
            title: Some(job.file_name.clone()),
            job_id: Some(job.id),
            counts: None,
        },
        Err(_) => {
            note("handoff refused: queue");
            refused()
        }
    }
}

/// The post's own code or id: `Instagram C1abc`, `TikTok 7350…`.
fn post_label(post: &str) -> Option<String> {
    let post = zephium_prism::validate_url(post).ok()?;
    let site = zephium_prism::media_site(&post);
    let mut parts = post.path_segments()?;
    let code = loop {
        match parts.next()? {
            "p" | "reel" | "reels" | "tv" | "video" | "photo" | "status" | "comments" | "post"
            | "posts" | "permalink" => break parts.next()?,
            _ => {}
        }
    };
    let valid = !code.is_empty()
        && code.len() <= 40
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let name = match site {
        MediaSite::Instagram => "Instagram",
        MediaSite::Tiktok => "TikTok",
        MediaSite::X => "X",
        MediaSite::Reddit => "Reddit",
        MediaSite::Threads => "Threads",
        MediaSite::Facebook => "Facebook",
        _ => return None,
    };
    valid.then(|| format!("{name} {code}"))
}

/// The name a post's files share: its caption (shortened), else its code.
fn post_base(title: Option<&str>, post: &str) -> String {
    title
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .map(|t| t.chars().take(80).collect::<String>())
        .filter(|t| !t.trim().is_empty())
        .or_else(|| post_label(post))
        .unwrap_or_else(|| "Post".into())
}

/// One item of a post, as a file to save.
struct PostFile {
    url: zephium_prism::Url,
    alternate: Option<zephium_prism::Url>,
    ext: String,
    kind: PageFile,
}

/// Saves a post's items as files with the download engine, `<base>_01.jpg`
/// … in order: the CDN addresses are signed and public, so no cookies go
/// with them. Answers with the first job, after one notice for all; `total`
/// is how many items the post has, so what is left out is said.
async fn save_post(
    profile: ProfileId,
    site: MediaSite,
    base: &str,
    items: Vec<PostFile>,
    elsewhere: usize,
    total: usize,
) -> Option<zephium_prism::PrismJobView> {
    let (Some(manager), Some(dir)) = (manager(), destination_of(profile).await) else {
        return None;
    };
    let mut first = None;
    let mut saved = 0usize;
    let total = total.max(items.len() + elsewhere);
    for (index, item) in items
        .into_iter()
        .take(zephium_prism::MAX_SLIDES)
        .enumerate()
    {
        match manager.start_file(
            profile,
            FileStart {
                url: item.url,
                dir: dir.clone(),
                file_name: Some(zephium_prism::slide_file_name(base, index, &item.ext)),
                cookies: None,
                referer: zephium_prism::site_referer(site).map(str::to_string),
                user_agent: None,
                page: Some(PageSource {
                    kind: item.kind,
                    site: Some(site),
                    title: None,
                    alternate: item.alternate,
                }),
            },
        ) {
            Ok(job) => {
                saved += 1;
                first.get_or_insert(job);
            }
            Err(_) => note("post item refused: queue"),
        }
    }
    let job = first?;
    let counts = left_out(saved + elsewhere, total);
    emit_notice(PrismNotice {
        kind: if counts.is_some() {
            PrismNoticeKind::PostPartial
        } else {
            PrismNoticeKind::PostStarted
        },
        site: Some(site),
        title: Some(if saved > 1 {
            format!("{base} ({saved})")
        } else {
            job.file_name.clone()
        }),
        job_id: Some(job.id.clone()),
        counts,
    });
    Some(job)
}

/// The counts to show when fewer items are saved than the post has.
fn left_out(saved: usize, total: usize) -> Option<PostCounts> {
    (saved < total).then_some(PostCounts {
        saved: saved as u32,
        total: total as u32,
    })
}

/// The page's own images of a post, as files to save.
fn page_images(images: &[String], site: MediaSite) -> Vec<PostFile> {
    images
        .iter()
        .filter_map(|raw| zephium_prism::post_photo(raw, site))
        .map(|(url, alternate)| PostFile {
            ext: zephium_prism::image_ext(&url),
            url,
            alternate,
            kind: PageFile::Image,
        })
        .collect()
}

/// An Instagram post page (`/p/…`), which may be a carousel; a reel is one
/// video.
fn instagram_post(url: &zephium_prism::Url) -> bool {
    zephium_prism::media_site(url) == MediaSite::Instagram
        && url.path_segments().and_then(|mut s| s.next()) == Some("p")
}

/// The User-Agent the tab sends, for the sites that bind cookies to it.
async fn tab_user_agent(
    profile: ProfileId,
    tab: Option<ItemId>,
    site: MediaSite,
) -> Option<String> {
    if !matches!(site, MediaSite::Tiktok | MediaSite::Instagram) {
        return None;
    }
    tab_agent(profile, tab?).await
}

async fn tab_agent(profile: ProfileId, tab: ItemId) -> Option<String> {
    let engine = ENGINE.get()?.upgrade()?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    engine.page_user_agent(
        tab,
        profile,
        Box::new(move |agent| {
            let _ = tx.send(agent);
        }),
    );
    let agent = tokio::time::timeout(COOKIE_TIMEOUT, rx)
        .await
        .ok()?
        .ok()??;
    zephium_prism::clean_user_agent(&agent)
}

/// The list songs came from; one of no known kind is named like a playlist.
fn collection_of(
    name: Option<String>,
    artist: Option<String>,
    kind: Option<CollectionType>,
) -> Option<AudioCollection> {
    Some(AudioCollection {
        name: name?,
        artist,
        kind: kind.unwrap_or(CollectionType::Playlist),
    })
}

/// The songs a press named, cleaned; `None` when none is left.
fn lookup_view(named: &zephium_engine::GrabbedTracks) -> Option<AudioLookupView> {
    let tracks = zephium_prism::lookup_tracks(
        named
            .tracks
            .iter()
            .map(|t| (t.artist.as_str(), t.title.as_str())),
    );
    if tracks.is_empty() {
        return None;
    }
    let kind = named.collection_type.map(|kind| match kind {
        zephium_engine::GrabbedCollection::Album => CollectionType::Album,
        zephium_engine::GrabbedCollection::Playlist => CollectionType::Playlist,
    });
    let folder = collection_of(
        named.collection.clone(),
        named.collection_artist.clone(),
        kind,
    )
    .and_then(|collection| collection.folder_name());
    Some(AudioLookupView {
        collection: named.collection.clone(),
        collection_artist: named.collection_artist.clone(),
        collection_type: kind,
        folder,
        total: named.total.max(tracks.len() as u32),
        tracks: tracks
            .iter()
            .map(|t| AudioTrackView {
                artist: t.artist().into(),
                title: t.title().into(),
            })
            .collect(),
    })
}

fn detected(media: &zephium_engine::GrabbedMedia) -> Option<DetectedMediaView> {
    let url = zephium_prism::validate_url(&media.url).ok()?;
    Some(DetectedMediaView {
        site: zephium_prism::media_site(&url),
        url: url.to_string(),
        title: media.title.clone(),
        thumbnail_url: media
            .thumbnail
            .as_deref()
            .and_then(|t| zephium_prism::validate_url(t).ok())
            .map(|u| u.to_string()),
    })
}

/// Presses arrive here checked: the engine lets through only those made in
/// the tab on screen, for the site it shows, at a person's pace.
async fn media_observed(observed: MediaGrabObserved) {
    let Some(app) = APP.get() else {
        return;
    };
    let tab_id = observed.tab_id.to_string();
    let media: Vec<DetectedMediaView> = observed.media.iter().filter_map(detected).collect();
    emit_to_privileged(
        app,
        MAIN_LABEL,
        EVENT_MEDIA,
        &PrismMediaDetected {
            tab_id: tab_id.clone(),
            media,
        },
    );
    for intent in observed.intents {
        let Some(media) = detected(&intent.media) else {
            continue;
        };
        // Songs are only ever offered: whatever the press, the person picks
        // them and confirms in the chrome.
        if let Some(named) = &intent.tracks {
            if let Some(lookup) = lookup_view(named) {
                emit_to_privileged(
                    app,
                    MAIN_LABEL,
                    EVENT_PICKER,
                    &PrismPickerRequested {
                        tab_id: tab_id.clone(),
                        media,
                        lookup: Some(lookup),
                    },
                );
            }
            continue;
        }
        if intent.kind == MediaIntentKind::Image {
            images::image_download(
                observed.storage_profile,
                observed.tab_id,
                intent.page.as_deref(),
                &intent.media,
            )
            .await;
            continue;
        }
        if saves_whole_post(media.site, intent.kind, &intent.media) {
            post_download(
                observed.storage_profile,
                Some(observed.tab_id),
                media,
                &intent.media,
            )
            .await;
            continue;
        }
        let settings = cached_settings(observed.storage_profile);
        match decide_media_intent(
            media.site,
            intent.kind,
            settings.auto_download_on_button_click,
        ) {
            MediaIntentAction::Picker => emit_to_privileged(
                app,
                MAIN_LABEL,
                EVENT_PICKER,
                &PrismPickerRequested {
                    tab_id: tab_id.clone(),
                    media,
                    lookup: None,
                },
            ),
            MediaIntentAction::QuickDownload => {
                quick_download(observed.storage_profile, Some(observed.tab_id), media, None).await;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MediaIntentAction {
    Picker,
    QuickDownload,
}

/// Decides whether an in-page media button press opens the quality picker or
/// starts a 1-click download. YouTube always opens the picker first so the
/// user can choose Video (MP4) or Audio (MP3/M4A) before downloading.
fn decide_media_intent(
    site: MediaSite,
    kind: MediaIntentKind,
    auto_download_on_button_click: bool,
) -> MediaIntentAction {
    if site == MediaSite::Youtube {
        return MediaIntentAction::Picker;
    }
    match kind {
        MediaIntentKind::Picker | MediaIntentKind::Image => MediaIntentAction::Picker,
        MediaIntentKind::Quick if auto_download_on_button_click => MediaIntentAction::QuickDownload,
        MediaIntentKind::Quick => MediaIntentAction::Picker,
    }
}

/// Whether a press saves all of a post rather than one video. Shift+click
/// and a right click ask for a video's qualities: photos have none, so with
/// any in the post, or several clips, they save it like a plain click.
fn saves_whole_post(site: MediaSite, kind: MediaIntentKind, named: &GrabbedMedia) -> bool {
    let photos = !named.images.is_empty();
    let several = photos || named.videos.len() > 1;
    match site {
        MediaSite::Tiktok => photos,
        MediaSite::Instagram => {
            zephium_prism::validate_url(&named.url).is_ok_and(|u| instagram_post(&u))
                && (photos || kind != MediaIntentKind::Picker)
        }
        // yt-dlp has no reader for a Threads post.
        MediaSite::Threads => true,
        MediaSite::X | MediaSite::Reddit | MediaSite::Facebook => {
            several || named.blocked.is_some()
        }
        MediaSite::Youtube | MediaSite::Spotify | MediaSite::Video => false,
    }
}

/// Saves what the page shows of an X, Reddit, Facebook or Threads post: its
/// photos, and the clips of it that are files, by the engine; its other
/// clips by yt-dlp. Whatever could not be read is counted, not passed over.
async fn page_post_download(
    profile: ProfileId,
    tab: Option<ItemId>,
    media: DetectedMediaView,
    named: &GrabbedMedia,
) -> PrismStartResult {
    let site = media.site;
    let mut files = page_images(&named.images, site);
    let mut pages = Vec::new();
    for raw in &named.videos {
        match zephium_prism::post_clip(raw, site) {
            Some(PostClip::File(url)) => files.push(PostFile {
                url,
                alternate: None,
                ext: "mp4".into(),
                kind: PageFile::Video,
            }),
            Some(PostClip::Page(url)) if pages.len() < MAX_POST_CLIPS => pages.push(url),
            Some(PostClip::Page(_)) => note("post clip skipped: too many"),
            None => note("post clip refused"),
        }
    }
    if files.is_empty() && pages.is_empty() {
        let kind = if named.blocked == Some(GrabBlocked::BlobVideo) {
            PrismNoticeKind::VideoUnsupported
        } else {
            PrismNoticeKind::Refused
        };
        emit_notice(PrismNotice {
            kind,
            site: Some(site),
            title: media.title,
            job_id: None,
            counts: None,
        });
        return PrismStartResult::Refused;
    }
    let total = (named.total as usize).max(named.images.len() + named.videos.len());
    let base = post_base(media.title.as_deref(), &media.url);
    let mut first = None;
    for page in &pages {
        let clip = DetectedMediaView {
            url: page.to_string(),
            ..media.clone()
        };
        let result = quick_download(profile, tab, clip, None).await;
        first.get_or_insert(result);
    }
    if files.is_empty() {
        return first.unwrap_or(PrismStartResult::Refused);
    }
    started(save_post(profile, site, &base, files, pages.len(), total).await)
}

/// Saves every item of a post. An Instagram post is read by yt-dlp first (it
/// sees every slide of a carousel, the page only those it has loaded); a
/// single video goes on as a media download; the page's own photos are the
/// fallback, and a TikTok photo post's (yt-dlp keeps only their sound).
async fn post_download(
    profile: ProfileId,
    tab: Option<ItemId>,
    media: DetectedMediaView,
    named: &GrabbedMedia,
) -> PrismStartResult {
    if !matches!(media.site, MediaSite::Instagram | MediaSite::Tiktok) {
        return page_post_download(profile, tab, media, named).await;
    }
    let Some(manager) = manager() else {
        return PrismStartResult::Refused;
    };
    let Ok(url) = zephium_prism::validate_url(&media.url) else {
        return PrismStartResult::Refused;
    };
    let site = media.site;
    let base = post_base(media.title.as_deref(), url.as_str());
    let page = page_images(&named.images, site);
    // What the page counts, else what it names: a refused address is told.
    let on_page = (named.total as usize).max(named.images.len());
    if site == MediaSite::Tiktok && !page.is_empty() {
        return started(save_post(profile, site, &base, page, 0, on_page).await);
    }
    let settings = settings_for(profile);
    let cookies = space_cookies(profile, tab, url.as_str(), settings.space_cookies_for(site)).await;
    let agent = tab_user_agent(profile, tab, site).await;
    let resolved = if manager.tools_status().await.ready {
        manager
            .resolve_post(profile, url.as_str(), cookies, agent.as_deref())
            .await
            .ok()
    } else {
        None
    };
    match resolved {
        Some(zephium_prism::PostMedia::Single) => quick_download(profile, tab, media, None).await,
        Some(zephium_prism::PostMedia::Slides {
            title,
            slides,
            skipped,
        }) => {
            let base = media
                .title
                .as_deref()
                .map(|_| base.clone())
                .unwrap_or_else(|| post_base(title.as_deref(), url.as_str()));
            let total = slides.len() + skipped;
            let items = slides
                .into_iter()
                .map(|s| PostFile {
                    url: s.url,
                    alternate: None,
                    ext: s.ext,
                    kind: if s.video {
                        PageFile::Video
                    } else {
                        PageFile::Image
                    },
                })
                .collect();
            started(save_post(profile, site, &base, items, 0, total).await)
        }
        None if !page.is_empty() => {
            started(save_post(profile, site, &base, page, 0, on_page).await)
        }
        // Nothing to save directly: the media download says why.
        None => quick_download(profile, tab, media, None).await,
    }
}

fn started(job: Option<zephium_prism::PrismJobView>) -> PrismStartResult {
    match job {
        Some(job) => PrismStartResult::Started { job: Box::new(job) },
        None => PrismStartResult::Refused,
    }
}

/// Where YouTube keeps its sign-in.
const YOUTUBE_HOME: &str = "https://www.youtube.com/";

/// Whether a `Cookie` header holds a YouTube sign-in, by its names alone.
fn signed_in_to_youtube(header: &str) -> bool {
    header
        .split(';')
        .filter_map(|pair| pair.split_once('='))
        .any(|(name, value)| {
            !value.trim().is_empty()
                && matches!(
                    name.trim(),
                    "LOGIN_INFO" | "SAPISID" | "__Secure-1PAPISID" | "__Secure-3PAPISID"
                )
        })
}

/// What a download is told of the Space's YouTube sign-in.
fn sign_in_use(site: MediaSite, wanted: bool, cookies: Option<&str>) -> Option<SignInUse> {
    (site == MediaSite::Youtube).then(|| match cookies {
        _ if !wanted => SignInUse::Off,
        Some(header) if signed_in_to_youtube(header) => SignInUse::Sent,
        _ => SignInUse::Unread,
    })
}

/// Starts a stopped job again with the Space's settings and sign-in as they
/// are now: the person may have changed either because of how it failed.
async fn resume_job(manager: &'static PrismManager, profile: ProfileId, id: &str) -> bool {
    let fresh = match manager.signs_in_again(profile, id) {
        None => None,
        Some((url, asked)) => {
            let site = zephium_prism::media_site(&url);
            let wanted = asked || settings_for(profile).space_cookies_for(site);
            // The person asks, for a row they see: no page has a say in it.
            let cookies = space_cookies(profile, None, url.as_str(), wanted).await;
            Some(FreshSignIn {
                state: sign_in_use(site, wanted, cookies.as_deref()),
                cookies,
                user_agent: None,
            })
        }
    };
    manager.resume_with(profile, id, fresh).is_ok()
}

/// The Space's cookies for `url`, when it allows them: those of `tab`, while
/// it shows that site, or for an address the person gave (`None`) the
/// Space's own.
async fn space_cookies(
    profile: ProfileId,
    tab: Option<ItemId>,
    url: &str,
    wanted: bool,
) -> Option<String> {
    let site = zephium_prism::validate_url(url).map(|u| zephium_prism::media_site(&u));
    // Spotify's sign-in never leaves the browser, whatever was asked.
    if !wanted || !matches!(site, Ok(site) if site != MediaSite::Spotify) {
        return None;
    }
    // Read over https, they would go with a plain address in the open.
    if !url.starts_with("https://") {
        return None;
    }
    // YouTube signs in on one domain, whichever of its hosts is asked about.
    let url = if matches!(site, Ok(MediaSite::Youtube)) {
        YOUTUBE_HOME
    } else {
        url
    };
    let engine = ENGINE.get()?.upgrade()?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let done = Box::new(move |header| {
        let _ = tx.send(header);
    });
    match tab {
        Some(tab) => engine.page_cookies(tab, profile, url.to_string(), done),
        None => engine.space_cookies(profile, url.to_string(), done),
    }
    tokio::time::timeout(COOKIE_TIMEOUT, rx).await.ok()?.ok()?
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum PrismStartResult {
    Started { job: Box<PrismJobView> },
    NeedsTools,
    Refused,
}

async fn quick_download(
    profile: ProfileId,
    tab: Option<ItemId>,
    media: DetectedMediaView,
    preset: Option<VideoPreset>,
) -> PrismStartResult {
    let Some(manager) = manager() else {
        return PrismStartResult::Refused;
    };
    let settings = settings_for(profile);
    let Ok(url) = zephium_prism::validate_url(&media.url) else {
        return PrismStartResult::Refused;
    };
    let Some(dir) = destination_of(profile).await else {
        return PrismStartResult::Refused;
    };
    let site = zephium_prism::media_site(&url);
    let cookies = space_cookies(profile, tab, url.as_str(), settings.space_cookies_for(site)).await;
    let user_agent = tab_user_agent(profile, tab, site).await;
    let start = MediaStart {
        url,
        dir,
        preset: preset.unwrap_or(settings.default_video_quality),
        page_title: media.title.clone(),
        thumbnail_url: media.thumbnail_url.clone(),
        sign_in: sign_in_use(site, settings.space_cookies_for(site), cookies.as_deref()),
        sign_in_asked: false,
        cookies,
        user_agent,
        subtitles: settings.subtitles,
        from_page: tab.is_some(),
    };
    if !manager.tools_status().await.ready {
        hold_for_tools(profile, Pending::Media(Box::new(start)));
        emit_notice(PrismNotice {
            kind: PrismNoticeKind::NeedsTools,
            site: Some(media.site),
            title: media.title,
            job_id: None,
            counts: None,
        });
        return PrismStartResult::NeedsTools;
    }
    match manager.start_media(profile, start) {
        Ok(job) => {
            emit_notice(started_notice(&job, job.page_title.clone()));
            PrismStartResult::Started { job: Box::new(job) }
        }
        Err(_) => PrismStartResult::Refused,
    }
}

fn settings_for(profile: ProfileId) -> PrismSettings {
    let settings = manager().map(|m| m.settings(profile)).unwrap_or_default();
    remember_settings(profile, &settings);
    settings
}

fn resolve_space(shell: &Handle, requested: Option<&str>) -> Option<zephium_app::SpaceStorageInfo> {
    let parsed = match requested {
        Some(raw) if !raw.is_empty() => Some(SpaceId::parse(raw)?),
        _ => None,
    };
    shell
        .resolve_space_storage(parsed)
        .recv_timeout(RESOLVE_SPACE_TIMEOUT)
        .ok()
        .flatten()
}

/// The persistent Space a command acts for; Private Spaces keep no
/// download manager history.
async fn space_of(
    caller: &WebviewWindow,
    space_id: Option<String>,
) -> Option<zephium_app::SpaceStorageInfo> {
    let shell = caller.app_handle().try_state::<Handle>()?.inner().clone();
    tauri::async_runtime::spawn_blocking(move || resolve_space(&shell, space_id.as_deref()))
        .await
        .ok()
        .flatten()
        .filter(|info| !info.is_private)
}

fn allowed(caller: &WebviewWindow, command: &str) -> bool {
    authorize(caller, CallerPolicy::Main, command) && !shutdown_started(caller.app_handle())
}

// ── Commands ────────────────────────────────────────────────────────────

/// Tells the shell which tab the Quality Picker is open for, or none. That
/// tab stays loaded: starting the download reads its Space's cookies through
/// it. Not async, so an open and a close arrive in the order they happened.
#[tauri::command]
#[specta::specta]
pub(crate) fn prism_picker_tab(caller: WebviewWindow, tab_id: Option<String>) -> bool {
    if !allowed(&caller, "prism_picker_tab") {
        return false;
    }
    let tab = match tab_id.as_deref().map(ItemId::parse) {
        Some(None) => return false,
        Some(tab) => tab,
        None => None,
    };
    caller
        .app_handle()
        .try_state::<Handle>()
        .is_some_and(|shell| shell.dispatch(zephium_app::Command::SetMediaPicker(tab)))
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub(crate) struct PrismSpaceView {
    pub space_id: String,
    pub space_name: String,
    /// The Space's storage profile, which every job event of it carries.
    pub storage_profile: String,
    pub settings: PrismSettings,
    pub jobs: Vec<PrismJobView>,
    pub folder: Option<String>,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_downloads_list(
    caller: WebviewWindow,
    space_id: Option<String>,
) -> Option<PrismSpaceView> {
    if !allowed(&caller, "prism_downloads_list") {
        return None;
    }
    let info = space_of(&caller, space_id).await?;
    let manager = manager()?;
    let profile = info.storage_profile;
    tauri::async_runtime::spawn_blocking(move || PrismSpaceView {
        space_id: info.space_id.to_string(),
        space_name: info.space_name,
        storage_profile: profile.to_string(),
        settings: settings_for(profile),
        jobs: manager.list(profile),
        folder: destination(profile).map(|d| d.to_string_lossy().into_owned()),
    })
    .await
    .ok()
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub(crate) struct PrismFileInput {
    pub space_id: Option<String>,
    pub url: String,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_download_start(
    caller: WebviewWindow,
    input: PrismFileInput,
) -> PrismStartResult {
    if !allowed(&caller, "prism_download_start") {
        return PrismStartResult::Refused;
    }
    let (Some(info), Some(manager)) = (space_of(&caller, input.space_id).await, manager()) else {
        return PrismStartResult::Refused;
    };
    let profile = info.storage_profile;
    let (Ok(url), Some(dir)) = (
        zephium_prism::validate_url(&input.url),
        destination_of(profile).await,
    ) else {
        return PrismStartResult::Refused;
    };
    tauri::async_runtime::spawn_blocking(move || {
        match manager.start_file(
            profile,
            FileStart {
                url,
                dir,
                file_name: None,
                cookies: None,
                referer: None,
                user_agent: None,
                page: None,
            },
        ) {
            Ok(job) => PrismStartResult::Started { job: Box::new(job) },
            Err(_) => PrismStartResult::Refused,
        }
    })
    .await
    .unwrap_or(PrismStartResult::Refused)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PrismJobAction {
    Pause,
    Resume,
    Cancel,
    Remove,
    OpenFile,
    ShowInFolder,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub(crate) struct PrismJobActionInput {
    pub space_id: Option<String>,
    pub id: String,
    pub action: PrismJobAction,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_download_action(
    caller: WebviewWindow,
    input: PrismJobActionInput,
) -> bool {
    if !allowed(&caller, "prism_download_action") || input.id.len() > 64 {
        return false;
    }
    let (Some(info), Some(manager)) = (space_of(&caller, input.space_id).await, manager()) else {
        return false;
    };
    let profile = info.storage_profile;
    let id = input.id;
    if matches!(input.action, PrismJobAction::Resume) {
        return resume_job(manager, profile, &id).await;
    }
    tauri::async_runtime::spawn_blocking(move || match input.action {
        PrismJobAction::Pause => manager.pause(profile, &id).is_ok(),
        PrismJobAction::Resume => false,
        PrismJobAction::Cancel => manager.cancel(profile, &id).is_ok(),
        PrismJobAction::Remove => manager.remove(profile, &id).is_ok(),
        PrismJobAction::OpenFile | PrismJobAction::ShowInFolder => {
            let Some(path) = manager.completed_path(profile, &id).filter(|p| p.is_file()) else {
                return false;
            };
            #[cfg(target_os = "windows")]
            {
                crate::media::windows_shell_path(
                    &path,
                    matches!(input.action, PrismJobAction::ShowInFolder),
                )
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = path;
                false
            }
        }
    })
    .await
    .unwrap_or(false)
}

/// What the shown Space's jobs add to the floating download indicator. A
/// private Space has none.
pub(crate) async fn shown_in_indicator(
    caller: &WebviewWindow,
) -> Vec<zephium_core::download_indicator::DownloadIndicatorEntry> {
    let Some(info) = space_of(caller, None).await else {
        return Vec::new();
    };
    tauri::async_runtime::spawn_blocking(move || indicator::entries(info.storage_profile))
        .await
        .unwrap_or_default()
}

/// The file of a completed job of the named Space, or of the one shown.
pub(crate) async fn completed_file(
    caller: &WebviewWindow,
    space_id: Option<String>,
    id: String,
) -> Option<PathBuf> {
    if id.len() > 64 {
        return None;
    }
    let info = space_of(caller, space_id).await?;
    let manager = manager()?;
    tauri::async_runtime::spawn_blocking(move || manager.completed_path(info.storage_profile, &id))
        .await
        .ok()?
}

/// The folder downloads of a Space go to; the system's own for a private one,
/// which has no choice kept.
pub(crate) fn downloads_folder(profile: Option<ProfileId>) -> Option<PathBuf> {
    profile.map_or_else(downloads_dir, destination)
}

/// A downloads folder as the file manager is given it, while it exists. The
/// ending separator keeps it a folder: without one, Windows may start a
/// program of the same name beside it instead.
fn openable_folder(dir: &std::path::Path) -> Option<PathBuf> {
    dir.is_dir().then(|| dir.join(""))
}

/// Opens the folder the Space's downloads are saved in. The frame names only
/// the Space, never a path.
#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_open_folder(caller: WebviewWindow, space_id: Option<String>) -> bool {
    if !allowed(&caller, "prism_open_folder") {
        return false;
    }
    let Some(info) = space_of(&caller, space_id).await else {
        return false;
    };
    let profile = info.storage_profile;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(folder) = destination(profile).and_then(|dir| openable_folder(&dir)) else {
            return false;
        };
        #[cfg(target_os = "windows")]
        {
            crate::media::windows_shell_path(&folder, false)
        }
        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("/usr/bin/open")
                .arg(&folder)
                .status()
                .is_ok_and(|status| status.success())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = folder;
            false
        }
    })
    .await
    .unwrap_or(false)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PrismBulkAction {
    PauseAll,
    ResumeAll,
    ClearFinished,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_downloads_bulk(
    caller: WebviewWindow,
    space_id: Option<String>,
    action: PrismBulkAction,
) -> bool {
    if !allowed(&caller, "prism_downloads_bulk") {
        return false;
    }
    let (Some(info), Some(manager)) = (space_of(&caller, space_id).await, manager()) else {
        return false;
    };
    let profile = info.storage_profile;
    if matches!(action, PrismBulkAction::ResumeAll) {
        for id in manager.resumable(profile) {
            let _ = resume_job(manager, profile, &id).await;
        }
        return true;
    }
    tauri::async_runtime::spawn_blocking(move || {
        match action {
            PrismBulkAction::PauseAll => manager.pause_all(profile),
            PrismBulkAction::ResumeAll => {}
            PrismBulkAction::ClearFinished => {
                manager.clear_finished(profile);
            }
        }
        true
    })
    .await
    .unwrap_or(false)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_settings_save(
    caller: WebviewWindow,
    space_id: Option<String>,
    settings: PrismSettings,
    fallback_api_key: Option<String>,
    keep_existing_fallback_api_key: bool,
) -> Option<PrismSettings> {
    if !allowed(&caller, "prism_settings_save") {
        return None;
    }
    let info = space_of(&caller, space_id).await?;
    let manager = manager()?;
    let profile = info.storage_profile;
    // Not a secret field anyone could fill: bounded before it is sealed.
    let typed =
        fallback_api_key.filter(|k| k.len() <= 4 * zephium_prism::fallback::MAX_FALLBACK_KEY);
    tauri::async_runtime::spawn_blocking(move || {
        let previous = manager.settings(profile).fallback_api_key_sealed;
        let mut settings = settings;
        settings.fallback_api_key_sealed = fallback::sealed_for_save(
            profile,
            previous,
            typed.as_deref(),
            keep_existing_fallback_api_key,
        );
        let settings = settings.clamped();
        manager.save_settings(profile, settings.clone()).then(|| {
            remember_settings(profile, &settings);
            settings
        })
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_tools_status(caller: WebviewWindow) -> Option<ToolsView> {
    if !allowed(&caller, "prism_tools_status") {
        return None;
    }
    Some(manager()?.tools_status().await)
}

/// Installs or updates the managed tools in the background, reporting
/// progress events; queued one-click downloads start when it succeeds.
#[tauri::command]
#[specta::specta]
pub(crate) fn prism_tools_install_or_update(caller: WebviewWindow) -> bool {
    if !allowed(&caller, "prism_tools_install_or_update") {
        return false;
    }
    let Some(manager) = manager() else {
        return false;
    };
    if INSTALLING.swap(true, Ordering::AcqRel) {
        return true;
    }
    emit_tools(None, None, false);
    tauri::async_runtime::spawn(async move {
        let result = manager
            .install_tools(|progress| emit_tools(None, Some(progress), false))
            .await;
        INSTALLING.store(false, Ordering::Release);
        let (status, failed) = match result {
            Ok(status) => (status, false),
            Err(status) => {
                note("tools install failed");
                (status, true)
            }
        };
        let ready = status.ready;
        emit_tools(Some(status), None, failed);
        if ready {
            for (profile, start) in take_pending() {
                // The folder may have changed while the tools were fetched.
                let dir = destination_of(profile).await;
                emit_notice(start_pending(manager, profile, dir, start).await);
            }
        }
    });
    true
}

/// The tools' status with the newest yt-dlp release; installs nothing.
#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_tools_check_updates(caller: WebviewWindow) -> Option<ToolsView> {
    if !allowed(&caller, "prism_tools_check_updates") {
        return None;
    }
    let status = manager()?.check_tool_updates().await;
    emit_tools(Some(status.clone()), None, false);
    Some(status)
}

/// Updates one tool (yt-dlp, or ffmpeg with ffprobe) in the background,
/// reporting progress events like a first install.
#[tauri::command]
#[specta::specta]
pub(crate) fn prism_tool_update(caller: WebviewWindow, tool: zephium_prism::ToolChoice) -> bool {
    if !allowed(&caller, "prism_tool_update") {
        return false;
    }
    let Some(manager) = manager() else {
        return false;
    };
    if INSTALLING.swap(true, Ordering::AcqRel) {
        return true;
    }
    emit_tools(None, None, false);
    tauri::async_runtime::spawn(async move {
        let result = manager
            .update_tool(tool, |progress| emit_tools(None, Some(progress), false))
            .await;
        INSTALLING.store(false, Ordering::Release);
        let (status, failed) = match result {
            Ok(status) => (status, false),
            Err(status) => {
                note("tool update failed");
                (status, true)
            }
        };
        emit_tools(Some(status), None, failed);
    });
    true
}

/// The vendored Prism fork's pin against upstream's latest release.
#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_upstream_status(
    caller: WebviewWindow,
) -> Option<zephium_prism::UpstreamStatus> {
    if !allowed(&caller, "prism_upstream_status") {
        return None;
    }
    Some(manager()?.upstream_status().await)
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum PrismProbeResult {
    Found {
        probe: MediaProbeView,
    },
    Refused {
        reason: MediaRefusal,
        /// What the video tool said, made safe to show (never cookies,
        /// tokens or local paths).
        detail: Option<String>,
        /// What it comes down to, and what to look at.
        error: Option<PrismErrorCode>,
        help: Option<DownloadErrorHelp>,
        /// The Space's fallback API may try this TikTok or Instagram post.
        fallback_available: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub(crate) struct PrismProbeInput {
    pub space_id: Option<String>,
    pub tab_id: Option<String>,
    pub url: String,
    pub use_space_cookies: bool,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_media_probe(
    caller: WebviewWindow,
    input: PrismProbeInput,
) -> PrismProbeResult {
    let refused = |reason| PrismProbeResult::Refused {
        reason,
        detail: None,
        error: None,
        help: None,
        fallback_available: false,
    };
    if !allowed(&caller, "prism_media_probe") {
        return refused(MediaRefusal::Failed);
    }
    let (Some(info), Some(manager)) = (space_of(&caller, input.space_id).await, manager()) else {
        return refused(MediaRefusal::Failed);
    };
    let Ok(url) = zephium_prism::validate_url(&input.url) else {
        return refused(MediaRefusal::InvalidUrl);
    };
    let tab = input.tab_id.as_deref().and_then(ItemId::parse);
    let cookies = space_cookies(
        info.storage_profile,
        tab,
        url.as_str(),
        input.use_space_cookies,
    )
    .await;
    let sign_in = sign_in_use(
        zephium_prism::media_site(&url),
        input.use_space_cookies,
        cookies.as_deref(),
    );
    let agent = tab_user_agent(info.storage_profile, tab, zephium_prism::media_site(&url)).await;
    match manager
        .probe_media(
            info.storage_profile,
            url.as_str(),
            cookies,
            agent.as_deref(),
        )
        .await
    {
        Ok(probe) => PrismProbeResult::Found { probe },
        Err(failure) => PrismProbeResult::Refused {
            fallback_available: failure.reason != MediaRefusal::ToolsMissing
                && fallback::offered(
                    &cached_settings(info.storage_profile),
                    &url,
                    failure.detail.as_deref(),
                ),
            help: manager
                .help_with_probe(info.storage_profile, &failure, sign_in)
                .await,
            error: failure.code,
            reason: failure.reason,
            detail: failure.detail,
        },
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub(crate) struct PrismThumbnailInput {
    pub space_id: Option<String>,
    pub url: String,
}

/// A video thumbnail as a `data:` URL, fetched through the Space's proxy
/// without its cookies: the frame's CSP admits no remote images.
#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_thumbnail(
    caller: WebviewWindow,
    input: PrismThumbnailInput,
) -> Option<String> {
    if !allowed(&caller, "prism_thumbnail") {
        return None;
    }
    if input.url.len() > 4096 {
        return None;
    }
    let (Some(info), Some(manager)) = (space_of(&caller, input.space_id).await, manager()) else {
        return None;
    };
    tokio::time::timeout(
        THUMBNAIL_TIMEOUT,
        manager.fetch_thumbnail(info.storage_profile, &input.url),
    )
    .await
    .ok()
    .flatten()
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub(crate) struct PrismMediaInput {
    pub space_id: Option<String>,
    pub tab_id: Option<String>,
    pub url: String,
    pub preset: Option<VideoPreset>,
    pub title: Option<String>,
    pub thumbnail_url: Option<String>,
    pub subtitles: bool,
    pub use_space_cookies: bool,
    pub make_default: bool,
}

/// Downloads a video with the given preset, or the Space's default.
#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_media_download(
    caller: WebviewWindow,
    input: PrismMediaInput,
) -> PrismStartResult {
    if !allowed(&caller, "prism_media_download") {
        return PrismStartResult::Refused;
    }
    let (Some(info), Some(manager)) = (space_of(&caller, input.space_id).await, manager()) else {
        return PrismStartResult::Refused;
    };
    let profile = info.storage_profile;
    let Ok(url) = zephium_prism::validate_url(&input.url) else {
        return PrismStartResult::Refused;
    };
    let mut settings = settings_for(profile);
    if input.make_default {
        if let Some(preset) = input.preset {
            settings.default_video_quality = preset;
            settings.subtitles = input.subtitles;
            settings
                .set_space_cookies_for(zephium_prism::media_site(&url), input.use_space_cookies);
            let saved = settings.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                if manager.save_settings(profile, saved.clone()) {
                    remember_settings(profile, &saved);
                }
            })
            .await;
        }
    }
    let Some(dir) = destination_of(profile).await else {
        return PrismStartResult::Refused;
    };
    let tab = input.tab_id.as_deref().and_then(ItemId::parse);
    let cookies = space_cookies(profile, tab, url.as_str(), input.use_space_cookies).await;
    let site = zephium_prism::media_site(&url);
    let user_agent = tab_user_agent(profile, tab, site).await;
    let start = MediaStart {
        url,
        dir,
        preset: input.preset.unwrap_or(settings.default_video_quality),
        page_title: input.title,
        thumbnail_url: input
            .thumbnail_url
            .as_deref()
            .and_then(|t| zephium_prism::validate_url(t).ok())
            .map(|u| u.to_string()),
        sign_in: sign_in_use(site, input.use_space_cookies, cookies.as_deref()),
        sign_in_asked: input.use_space_cookies,
        cookies,
        user_agent,
        subtitles: input.subtitles,
        from_page: tab.is_some(),
    };
    if !manager.tools_status().await.ready {
        hold_for_tools(profile, Pending::Media(Box::new(start)));
        return PrismStartResult::NeedsTools;
    }
    match tauri::async_runtime::spawn_blocking(move || manager.start_media(profile, start)).await {
        Ok(Ok(job)) => PrismStartResult::Started { job: Box::new(job) },
        _ => PrismStartResult::Refused,
    }
}

async fn start_audio(
    manager: &'static PrismManager,
    profile: ProfileId,
    dir: PathBuf,
    batch: AudioBatch,
) -> Option<Vec<PrismJobView>> {
    tauri::async_runtime::spawn_blocking(move || manager.start_audio(profile, &dir, &batch).ok())
        .await
        .ok()
        .flatten()
}

/// Starts what waited for the media tools, in the Space's folder as it is
/// now, and answers with what to say about it.
async fn start_pending(
    manager: &'static PrismManager,
    profile: ProfileId,
    dir: Option<PathBuf>,
    start: Pending,
) -> PrismNotice {
    let started = match (dir, start) {
        (Some(dir), Pending::Media(start)) => manager
            .start_media(profile, MediaStart { dir, ..*start })
            .ok()
            .map(|job| (None, job)),
        (Some(dir), Pending::Audio(batch)) => {
            let list = batch
                .collection
                .as_ref()
                .filter(|_| batch.tracks.len() > 1)
                .and_then(AudioCollection::folder_name);
            start_audio(manager, profile, dir, batch)
                .await
                .and_then(|jobs| jobs.into_iter().next())
                .map(|job| (list, job))
        }
        (None, _) => None,
    };
    match started {
        Some((list, job)) => started_notice(&job, list.or_else(|| job.page_title.clone())),
        None => PrismNotice {
            kind: PrismNoticeKind::Refused,
            site: None,
            title: None,
            job_id: None,
            counts: None,
        },
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub(crate) struct PrismAudioLookupInput {
    pub space_id: Option<String>,
    pub tracks: Vec<AudioTrackView>,
    pub preset: VideoPreset,
    /// The list they were chosen from, as [`AudioLookupView`] named it.
    pub collection: Option<String>,
    pub collection_artist: Option<String>,
    pub collection_type: Option<CollectionType>,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum PrismAudioLookupResult {
    Started { jobs: Vec<PrismJobView> },
    NeedsTools,
    Refused,
}

/// Looks up the chosen songs by name and queues their audio, one job each;
/// several songs of an album or a playlist share a folder of its name.
#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_audio_lookup(
    caller: WebviewWindow,
    input: PrismAudioLookupInput,
) -> PrismAudioLookupResult {
    if !allowed(&caller, "prism_audio_lookup") || !input.preset.is_audio() {
        return PrismAudioLookupResult::Refused;
    }
    let (Some(info), Some(manager)) = (space_of(&caller, input.space_id).await, manager()) else {
        return PrismAudioLookupResult::Refused;
    };
    let profile = info.storage_profile;
    // Cleaned again: the frame hands back text that came from a page.
    let tracks = zephium_prism::lookup_tracks(
        input
            .tracks
            .iter()
            .take(zephium_prism::MAX_LOOKUP_TRACKS)
            .map(|t| (t.artist.as_str(), t.title.as_str())),
    );
    if tracks.is_empty() {
        return PrismAudioLookupResult::Refused;
    }
    let batch = AudioBatch {
        preset: input.preset,
        tracks,
        collection: collection_of(
            input.collection,
            input.collection_artist,
            input.collection_type,
        ),
    };
    if !manager.tools_status().await.ready {
        hold_for_tools(profile, Pending::Audio(batch));
        return PrismAudioLookupResult::NeedsTools;
    }
    let Some(dir) = destination_of(profile).await else {
        return PrismAudioLookupResult::Refused;
    };
    match start_audio(manager, profile, dir, batch).await {
        Some(jobs) => PrismAudioLookupResult::Started { jobs },
        None => PrismAudioLookupResult::Refused,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub(crate) struct PrismQuickInput {
    pub space_id: Option<String>,
    pub tab_id: Option<String>,
    pub url: String,
    pub page_title: Option<String>,
}

/// One-click download with the Space's default preset.
#[tauri::command]
#[specta::specta]
pub(crate) async fn prism_media_quick_download(
    caller: WebviewWindow,
    input: PrismQuickInput,
) -> PrismStartResult {
    if !allowed(&caller, "prism_media_quick_download") {
        return PrismStartResult::Refused;
    }
    let Some(info) = space_of(&caller, input.space_id).await else {
        return PrismStartResult::Refused;
    };
    let Ok(url) = zephium_prism::validate_url(&input.url) else {
        return PrismStartResult::Refused;
    };
    let media = DetectedMediaView {
        site: zephium_prism::media_site(&url),
        url: url.to_string(),
        title: input.page_title.map(|t| t.chars().take(300).collect()),
        thumbnail_url: None,
    };
    let tab = input.tab_id.as_deref().and_then(ItemId::parse);
    quick_download(info.storage_profile, tab, media, None).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_events_are_throttled_but_status_changes_are_not() {
        let job = |status| PrismJobView {
            id: "throttle-test".into(),
            kind: zephium_prism::PrismJobKind::File,
            url: "https://e.com/a".into(),
            file_name: "a".into(),
            dir: "d".into(),
            status,
            bytes_done: 0.0,
            total_bytes: None,
            speed_bps: 0.0,
            eta_secs: None,
            active_connections: 0,
            segments: Vec::new(),
            storage_profile: String::new(),
            media_site: None,
            thumbnail_url: None,
            page_title: None,
            format_preset: None,
            error: None,
            error_detail: None,
            error_help: None,
            sign_in: None,
            via_fallback: false,
            created_at: 0.0,
        };
        // No AppHandle in tests: only the throttle bookkeeping runs.
        emit_job(job(PrismStatus::Downloading));
        let first = last_emitted().lock().unwrap().get("throttle-test").copied();
        emit_job(job(PrismStatus::Downloading));
        let second = last_emitted().lock().unwrap().get("throttle-test").copied();
        assert_eq!(first.map(|f| f.0), second.map(|s| s.0), "throttled");
        emit_job(job(PrismStatus::Paused));
        let third = last_emitted().lock().unwrap().get("throttle-test").copied();
        assert_eq!(third.map(|t| t.1), Some(PrismStatus::Paused));
    }

    #[test]
    fn only_a_folder_that_exists_is_opened_and_always_as_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Downloads");
        assert_eq!(openable_folder(&folder), None);
        std::fs::create_dir(&folder).unwrap();
        // A program of the same name beside it is never what opens.
        std::fs::write(dir.path().join("Downloads.exe"), b"MZ").unwrap();
        let opened = openable_folder(&folder).unwrap();
        assert!(opened
            .to_string_lossy()
            .ends_with(std::path::MAIN_SEPARATOR));
        assert_eq!(openable_folder(&dir.path().join("Downloads.exe")), None);
    }

    #[test]
    fn post_images_are_saved_only_from_the_sites_own_cdn() {
        let photo_url = |raw: &str, site| zephium_prism::post_photo(raw, site).map(|(url, _)| url);
        let image_ext = zephium_prism::image_ext;
        let ig = MediaSite::Instagram;
        assert!(photo_url(
            "https://scontent-sin6-1.cdninstagram.com/v/t51/1_n.jpg?oh=sig",
            ig
        )
        .is_some());
        assert!(photo_url("https://instagram.fcgk1-1.fna.fbcdn.net/v/a.webp", ig).is_some());
        assert!(photo_url("http://scontent.cdninstagram.com/a.jpg", ig).is_none());
        assert!(photo_url("https://evil.example/cdninstagram.com/a.jpg", ig).is_none());
        assert!(photo_url("https://cdninstagram.com.evil.example/a.jpg", ig).is_none());
        assert!(photo_url("https://user:pw@scontent.cdninstagram.com/a.jpg", ig).is_none());
        // Each site's photos only from its own CDN.
        let tt = MediaSite::Tiktok;
        assert!(photo_url("https://p16-sign-sg.tiktokcdn.com/obj/a.jpeg", tt).is_some());
        assert!(photo_url("https://scontent.cdninstagram.com/a.jpg", tt).is_none());
        assert!(photo_url("https://p16-sign-sg.tiktokcdn.com/obj/a.jpeg", ig).is_none());
        assert!(photo_url("https://i.ytimg.com/vi/x/hq.jpg", MediaSite::Youtube).is_none());
        let webp = photo_url("https://scontent.cdninstagram.com/a/b.webp", ig).unwrap();
        assert_eq!(image_ext(&webp), "webp");
        let bare = photo_url("https://p16-sign-sg.tiktokcdn.com/obj/abc", tt).unwrap();
        assert_eq!(image_ext(&bare), "jpg");
    }

    #[test]
    fn a_press_saves_a_whole_post_only_where_there_is_one() {
        let named = |url: &str, images: usize, videos: usize| GrabbedMedia {
            url: url.into(),
            site: String::new(),
            title: None,
            thumbnail: None,
            images: vec!["https://e.com/a.jpg".into(); images],
            videos: vec!["https://e.com/v".into(); videos],
            total: 0,
            blocked: None,
        };
        let (quick, picker) = (MediaIntentKind::Quick, MediaIntentKind::Picker);
        let ig = "https://www.instagram.com/p/C1/";
        // Shift+click on a single Instagram video picks its quality.
        assert!(saves_whole_post(
            MediaSite::Instagram,
            quick,
            &named(ig, 0, 0)
        ));
        assert!(!saves_whole_post(
            MediaSite::Instagram,
            picker,
            &named(ig, 0, 0)
        ));
        assert!(saves_whole_post(
            MediaSite::Instagram,
            picker,
            &named(ig, 3, 0)
        ));
        let x = "https://x.com/a/status/1";
        assert!(!saves_whole_post(MediaSite::X, quick, &named(x, 0, 0)));
        assert!(!saves_whole_post(MediaSite::X, picker, &named(x, 0, 0)));
        assert!(saves_whole_post(MediaSite::X, picker, &named(x, 1, 1)));
        assert!(saves_whole_post(MediaSite::X, quick, &named(x, 0, 2)));
        let th = "https://www.threads.com/@a/post/C1";
        assert!(saves_whole_post(
            MediaSite::Threads,
            picker,
            &named(th, 0, 1)
        ));
        let page = "https://example.com/";
        assert!(!saves_whole_post(
            MediaSite::Video,
            quick,
            &named(page, 2, 0)
        ));
    }

    #[test]
    fn a_post_saved_in_part_says_how_much() {
        assert_eq!(left_out(5, 5), None);
        assert_eq!(
            left_out(5, 12),
            Some(PostCounts {
                saved: 5,
                total: 12
            })
        );
    }

    #[test]
    fn a_posts_files_share_its_caption_else_its_code() {
        assert_eq!(
            post_base(
                Some("  Sunset\n at   the bay "),
                "https://www.instagram.com/p/C1/"
            ),
            "Sunset at the bay"
        );
        assert_eq!(
            post_base(None, "https://www.instagram.com/maker/p/Cx_9-z/"),
            "Instagram Cx_9-z"
        );
        assert_eq!(
            post_base(
                Some(" "),
                "https://www.tiktok.com/@a/photo/7350000000000000777"
            ),
            "TikTok 7350000000000000777"
        );
        assert_eq!(
            post_base(None, "https://www.instagram.com/explore/"),
            "Post"
        );
        assert_eq!(
            post_base(None, "https://www.instagram.com/p/..%2F/"),
            "Post"
        );
        assert_eq!(
            post_base(Some(&"x".repeat(500)), "https://a.example/").len(),
            80
        );
        let base = post_base(
            Some("Ten photos: coast/day"),
            "https://www.instagram.com/p/C1/",
        );
        assert_eq!(
            zephium_prism::slide_file_name(&base, 0, "jpg"),
            "Ten photos_ coast_day_01.jpg"
        );
        assert!(instagram_post(
            &zephium_prism::Url::parse("https://www.instagram.com/p/C1/").unwrap()
        ));
        assert!(!instagram_post(
            &zephium_prism::Url::parse("https://www.instagram.com/reel/C1/").unwrap()
        ));
    }

    #[test]
    fn a_page_offers_only_cleaned_songs() {
        let track = |artist: &str, title: &str| zephium_engine::GrabbedTrack {
            artist: artist.into(),
            title: title.into(),
        };
        let mut named = zephium_engine::GrabbedTracks {
            collection: Some("Mix/Tape".into()),
            collection_artist: Some("AC/DC".into()),
            collection_type: Some(zephium_engine::GrabbedCollection::Album),
            tracks: vec![
                track("--exec", "calc"),
                track("A", "B"),
                track("a", "b"),
                track("-", "x"),
            ],
            total: 214,
        };
        let view = lookup_view(&named).unwrap();
        assert_eq!(view.total, 214);
        assert_eq!(view.tracks.len(), 2);
        assert_eq!(view.tracks[0].artist, "exec");
        assert_eq!(view.collection.as_deref(), Some("Mix/Tape"));
        assert_eq!(view.collection_artist.as_deref(), Some("AC/DC"));
        assert_eq!(view.collection_type, Some(CollectionType::Album));
        assert_eq!(view.folder.as_deref(), Some("AC-DC - Mix-Tape"));
        named.tracks = vec![track("-", "-")];
        assert_eq!(lookup_view(&named), None);
    }

    #[tokio::test]
    async fn songs_held_for_the_tools_keep_their_folder_and_are_called_audio() {
        let root = tempfile::tempdir().unwrap();
        let manager: &'static PrismManager = Box::leak(Box::new(PrismManager::new(
            root.path().join("tools"),
            Arc::new(zephium_prism::MemoryStore::default()),
            Arc::new(|_| PrismProxy::system()),
            Arc::new(|_| {}),
        )));
        let profile = ProfileId::generate();
        let songs = |count: usize| AudioBatch {
            preset: VideoPreset::Mp3_320k,
            tracks: zephium_prism::lookup_tracks([("A", "1"), ("A", "2")].into_iter().take(count)),
            collection: collection_of(
                Some("Road trip".into()),
                Some("Curator".into()),
                Some(CollectionType::Playlist),
            ),
        };
        let held = |batch: AudioBatch| {
            hold_for_tools(profile, Pending::Audio(batch));
            let mut mine: Vec<Pending> = take_pending()
                .into_iter()
                .filter_map(|(owner, start)| (owner == profile).then_some(start))
                .collect();
            assert_eq!(mine.len(), 1);
            mine.remove(0)
        };
        let base = Some(root.path().to_path_buf());
        let notice = start_pending(manager, profile, base.clone(), held(songs(2))).await;
        assert_eq!(notice.kind, PrismNoticeKind::AudioStarted);
        assert_eq!(notice.site, Some(MediaSite::Spotify));
        assert_eq!(notice.title.as_deref(), Some("Road trip"));
        let dirs: Vec<PathBuf> = manager
            .list(profile)
            .iter()
            .map(|job| PathBuf::from(&job.dir))
            .collect();
        assert_eq!(dirs, vec![root.path().join("Road trip"); 2]);

        let notice = start_pending(manager, profile, base, held(songs(1))).await;
        assert_eq!(notice.kind, PrismNoticeKind::AudioStarted);
        assert_eq!(notice.title.as_deref(), Some("A - 1"));
        let single = manager
            .list(profile)
            .into_iter()
            .find(|job| Some(&job.id) == notice.job_id.as_ref())
            .unwrap();
        assert_eq!(PathBuf::from(single.dir), root.path());

        // No folder to save in: nothing starts, and it says so.
        let notice = start_pending(manager, profile, None, held(songs(2))).await;
        assert_eq!(notice.kind, PrismNoticeKind::Refused);
    }

    #[tokio::test]
    async fn spotify_cookies_are_never_read() {
        // No engine here either way: what matters is that the site is
        // refused before one is looked for.
        let source = include_str!("prism_downloads.rs");
        let body = source.split("async fn space_cookies(").nth(1).unwrap();
        let refusal = body.find("site != MediaSite::Spotify").unwrap();
        assert!(refusal < body.find("ENGINE.get()").unwrap());
        let url = "https://open.spotify.com/track/1";
        let got = space_cookies(ProfileId::generate(), Some(ItemId::generate()), url, true).await;
        assert_eq!(got, None);
    }

    #[tokio::test]
    async fn a_plain_address_never_takes_a_sign_in_along() {
        let source = include_str!("prism_downloads.rs");
        let body = source.split("async fn space_cookies(").nth(1).unwrap();
        let refusal = body.find("starts_with(\"https://\")").unwrap();
        assert!(refusal < body.find("ENGINE.get()").unwrap());
        let url = "http://www.youtube.com/watch?v=abc";
        for tab in [None, Some(ItemId::generate())] {
            assert_eq!(
                space_cookies(ProfileId::generate(), tab, url, true).await,
                None
            );
        }
    }

    #[test]
    fn a_youtube_sign_in_is_known_by_its_cookies_names() {
        for (header, use_) in [
            (Some("PREF=1; LOGIN_INFO=x"), SignInUse::Sent),
            (Some("SAPISID=x"), SignInUse::Sent),
            // What YouTube gives every visitor is no sign-in.
            (
                Some("VISITOR_INFO1_LIVE=x; PREF=LOGIN_INFO"),
                SignInUse::Unread,
            ),
            (Some("LOGIN_INFO="), SignInUse::Unread),
            (None, SignInUse::Unread),
        ] {
            assert_eq!(sign_in_use(MediaSite::Youtube, true, header), Some(use_));
            assert_eq!(
                sign_in_use(MediaSite::Youtube, false, header),
                Some(SignInUse::Off)
            );
            for site in [MediaSite::Spotify, MediaSite::Instagram] {
                assert_eq!(sign_in_use(site, true, header), None);
            }
        }
    }

    #[test]
    fn every_way_to_start_again_reads_the_sign_in_anew() {
        let source = include_str!("prism_downloads.rs");
        let code = source.split("mod tests {").next().unwrap();
        // Neither the row's button nor the one for all of them goes past it.
        assert_eq!(
            code.matches("resume_job(manager, profile, &id).await")
                .count(),
            2
        );
        assert!(!code.contains("manager.resume(") && !code.contains("manager.resume_all("));
    }

    #[test]
    fn cached_settings_default_until_read() {
        let profile = ProfileId::generate();
        assert_eq!(cached_settings(profile), PrismSettings::default());
        let custom = PrismSettings {
            floating_button: false,
            ..PrismSettings::default()
        };
        remember_settings(profile, &custom);
        assert!(!cached_settings(profile).floating_button);
    }

    #[test]
    fn prism_saves_to_the_picked_folder_and_only_falls_back_without_one() {
        let system = || Some(PathBuf::from(r"C:\Users\me\Downloads"));
        let unset = DownloadPreferences::default();
        assert_eq!(
            destination_for(&unset, system, |_, _| panic!("nothing was picked")),
            system()
        );

        let picked = DownloadPreferences {
            directory: Some(r"\\?\D:\Files".into()),
            directory_identity: Some("volume:file".into()),
            ..Default::default()
        };
        assert_eq!(
            destination_for(
                &picked,
                || panic!("the picked folder wins"),
                |path, identity| {
                    [r"\\?\D:\Files", r"D:\Files"]
                        .map(std::path::Path::new)
                        .contains(&path)
                        && identity == "volume:file"
                }
            ),
            Some(PathBuf::from(r"D:\Files"))
        );
        // `Files.` is another folder than Win32's reading of it: the exact
        // path is kept when the short one leads elsewhere.
        let dotted = DownloadPreferences {
            directory: Some(r"\\?\D:\Files.".into()),
            ..picked.clone()
        };
        assert_eq!(
            destination_for(
                &dotted,
                || panic!("the picked folder wins"),
                |path, _| path == std::path::Path::new(r"\\?\D:\Files.")
            ),
            Some(PathBuf::from(r"\\?\D:\Files."))
        );

        // A folder that is gone or was swapped is refused, never replaced by
        // the system one behind the person's back.
        assert_eq!(
            destination_for(&picked, || panic!("no silent fallback"), |_, _| false),
            None
        );
        let unverified = DownloadPreferences {
            directory_identity: None,
            ..picked
        };
        assert_eq!(
            destination_for(&unverified, || panic!("no silent fallback"), |_, _| true),
            None
        );
    }

    /// The system folder is only ever the fallback of `destination`.
    #[test]
    fn no_download_goes_to_the_system_folder_directly() {
        for source in [
            include_str!("prism_downloads.rs"),
            include_str!("prism_downloads/fallback.rs"),
        ] {
            let production = source.split("#[cfg(test)]").next().unwrap();
            assert!(!production.contains("= downloads_dir()"));
            assert!(!production.contains("downloads_dir())"));
        }
    }

    #[test]
    fn a_folder_that_is_not_the_picked_one_is_not_recognized() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("files");
        std::fs::create_dir(&folder).unwrap();
        assert!(!zephium_engine::is_picked_download_directory(
            &folder, "0:0"
        ));
        assert!(!zephium_engine::is_picked_download_directory(
            &root.path().join("missing"),
            "0:0"
        ));
    }

    #[test]
    fn only_a_short_drive_path_loses_its_verbatim_prefix() {
        assert_eq!(plain_path(r"\\?\D:\Files"), PathBuf::from(r"D:\Files"));
        for kept in [r"D:\Files", r"\\?\UNC\server\share", "/Users/me/Files"] {
            assert_eq!(plain_path(kept), PathBuf::from(kept));
        }
        let long = format!(r"\\?\D:\{}", "a".repeat(240));
        assert_eq!(plain_path(&long), PathBuf::from(&long));
    }

    /// The browser's own download, from the hand-over to the finished file.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_download_taken_over_lands_in_the_picked_folder() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let root = tempfile::tempdir().unwrap();
        let picked = root.path().join("Berkas saya");
        std::fs::create_dir(&picked).unwrap();
        let manager = PrismManager::new(
            root.path().join("tools"),
            Arc::new(zephium_prism::MemoryStore::default()),
            Arc::new(|_| PrismProxy {
                mode: PrismProxyMode::Direct,
                ..PrismProxy::system()
            }),
            Arc::new(|_| {}),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let _ = socket.read(&mut [0; 4096]).await;
                    let head =
                        "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nisi: ";
                    let _ = socket.write_all(head.as_bytes()).await;
                });
            }
        });
        let request = zephium_engine::PrismHandoffRequest {
            storage_profile: ProfileId::generate(),
            url: format!("http://{at}/arsip.bin"),
            file_name: Some("arsip.bin".into()),
            total_bytes: Some(5),
            cookies: None,
        };
        let notice = take_browser_download_with(Some(&manager), Some(picked.clone()), request);
        assert_eq!(notice.kind, PrismNoticeKind::FileTakenOver);
        let saved = picked.join("arsip.bin");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !saved.is_file() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(std::fs::read(&saved).unwrap(), b"isi: ");
        // Nothing of it is anywhere else, and nothing half done is left.
        let names = |dir: &std::path::Path| -> Vec<_> {
            let entries = std::fs::read_dir(dir).unwrap();
            entries.map(|entry| entry.unwrap().file_name()).collect()
        };
        assert_eq!(names(&picked), ["arsip.bin"]);
        assert!(!names(root.path()).contains(&"arsip.bin".into()));
    }

    #[test]
    fn refused_browser_handoff_emits_danger_notice_without_leaking_secrets() {
        let secret_url = "http://insecure.example/debian.iso?token=super_secret_token";
        let secret_cookie = "session=top_secret_cookie_value";
        let notice = take_browser_download_with(
            None,
            Some(PathBuf::from("C:\\Downloads")),
            zephium_engine::PrismHandoffRequest {
                storage_profile: ProfileId::generate(),
                url: secret_url.into(),
                file_name: Some("debian.iso".into()),
                total_bytes: Some(700_000_000),
                cookies: Some(secret_cookie.into()),
            },
        );
        assert_eq!(notice.kind, PrismNoticeKind::Refused);
        assert_eq!(notice.site, None);
        assert_eq!(notice.title, None);
        assert_eq!(notice.job_id, None);
        let serialized = serde_json::to_string(&notice).unwrap();
        assert!(!serialized.contains("super_secret_token"));
        assert!(!serialized.contains("top_secret_cookie_value"));
        assert!(!serialized.contains("insecure.example"));

        // Missing destination directory also produces a visible Refused notice.
        let no_dir = take_browser_download_with(
            None,
            None,
            zephium_engine::PrismHandoffRequest {
                storage_profile: ProfileId::generate(),
                url: "https://cdimage.debian.org/debian-cd/current/amd64/iso-cd/debian.iso".into(),
                file_name: Some("debian.iso".into()),
                total_bytes: Some(700_000_000),
                cookies: Some(secret_cookie.into()),
            },
        );
        assert_eq!(no_dir.kind, PrismNoticeKind::Refused);
        assert_eq!(no_dir.title, None);
    }

    #[test]
    fn youtube_always_opens_picker_while_tiktok_and_instagram_auto_download() {
        // YouTube always routes to the QualityPicker even when auto-download is on.
        assert_eq!(
            decide_media_intent(MediaSite::Youtube, MediaIntentKind::Quick, true),
            MediaIntentAction::Picker
        );
        assert_eq!(
            decide_media_intent(MediaSite::Youtube, MediaIntentKind::Picker, true),
            MediaIntentAction::Picker
        );
        assert_eq!(
            decide_media_intent(MediaSite::Youtube, MediaIntentKind::Quick, false),
            MediaIntentAction::Picker
        );

        // TikTok and Instagram still support fast 1-click download, and open
        // picker on explicit picker intent (Shift+click / right-click) or when
        // auto-download is turned off.
        for site in [MediaSite::Tiktok, MediaSite::Instagram] {
            assert_eq!(
                decide_media_intent(site, MediaIntentKind::Quick, true),
                MediaIntentAction::QuickDownload
            );
            assert_eq!(
                decide_media_intent(site, MediaIntentKind::Picker, true),
                MediaIntentAction::Picker
            );
            assert_eq!(
                decide_media_intent(site, MediaIntentKind::Quick, false),
                MediaIntentAction::Picker
            );
        }
    }
}
