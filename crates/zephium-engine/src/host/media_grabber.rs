//! The media grabber: a nonce-keyed page script finds downloadable videos
//! and records presses of its in-page Download pill; the host polls the
//! visible tab and hands bounded, re-validated results to an observer. Page
//! output is untrusted data, never authority: the observer re-validates
//! every URL before anything is downloaded.

use std::sync::{Arc, OnceLock, RwLock};

use serde_json::Value;
use zephium_core::ids::{ItemId, ProfileId};

#[cfg(target_os = "windows")]
const SCRIPT_TEMPLATE: &str = include_str!("media_grabber_script.js");
#[cfg(target_os = "windows")]
const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(700);
const MAX_MEDIA: usize = 16;
const MAX_INTENTS: usize = 8;
const MAX_URL: usize = 4096;
const MAX_TITLE_CHARS: usize = 300;
const MAX_RAW: usize = 512 * 1024;
/// Most items of one post (a carousel, a photo post) a press may name.
pub const MAX_POST_IMAGES: usize = 30;
/// Most songs of one playlist or album a press may name.
pub const MAX_GRABBED_TRACKS: usize = 50;
/// The one site whose songs are named, never fetched.
const TRACKS_HOST: &str = "open.spotify.com";

/// One video the page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrabbedMedia {
    pub url: String,
    pub site: String,
    pub title: Option<String>,
    pub thumbnail: Option<String>,
    /// A photo post's images themselves (an Instagram post or carousel, a
    /// TikTok photo post), in order: `https` addresses, saved as files once
    /// the host has checked each one's CDN. At most [`MAX_POST_IMAGES`].
    pub images: Vec<String>,
    /// A post's clips besides `url`: pages of the site, or files its page
    /// plays. The host checks which each one is.
    pub videos: Vec<String>,
    /// How many items the page says the post has; 0 when it does not.
    pub total: u32,
    pub blocked: Option<GrabBlocked>,
}

/// Something under the button that no address reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrabBlocked {
    /// A video the page feeds from memory (`blob:`), with no page yt-dlp
    /// reads.
    BlobVideo,
    /// An image kept inside the page itself (`data:` or `blob:`).
    InlineImage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaIntentKind {
    Quick,
    Picker,
    /// One image on a page of any site: `media.images` names it, and
    /// `media.url` its page's site.
    Image,
}

/// Which in-page buttons a Space shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MediaGrabButtons {
    pub videos: bool,
    pub search_images: bool,
    pub web_images: bool,
}

/// A song as the page's text names it. Untrusted text, only bounded here:
/// the host cleans it before it can name a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrabbedTrack {
    pub artist: String,
    pub title: String,
}

/// What a press on Spotify lists its songs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrabbedCollection {
    Album,
    Playlist,
}

/// The songs of a press on Spotify: names only, never an audio address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrabbedTracks {
    /// The playlist's or album's name; `None` for the song now playing.
    pub collection: Option<String>,
    /// The album's artist, when the page names one.
    pub collection_artist: Option<String>,
    pub collection_type: Option<GrabbedCollection>,
    /// At most [`MAX_GRABBED_TRACKS`], in the page's order.
    pub tracks: Vec<GrabbedTrack>,
    /// How many songs the page says the list has.
    pub total: u32,
}

/// A trusted press of the pill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaIntent {
    pub kind: MediaIntentKind,
    pub media: GrabbedMedia,
    /// Set for every press on Spotify and for no other site's.
    pub tracks: Option<GrabbedTracks>,
    /// The address the tab itself shows, from the browser and never from the
    /// page's script.
    pub page: Option<String>,
}

/// What one poll of a tab found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaGrabObserved {
    pub tab_id: ItemId,
    pub storage_profile: ProfileId,
    pub media: Vec<GrabbedMedia>,
    pub intents: Vec<MediaIntent>,
}

pub type MediaGrabObserver = Arc<dyn Fn(MediaGrabObserved) + Send + Sync>;
/// Which buttons a Space shows.
pub type MediaGrabPolicy = Arc<dyn Fn(ProfileId) -> MediaGrabButtons + Send + Sync>;

struct Hooks {
    observer: MediaGrabObserver,
    policy: MediaGrabPolicy,
}

fn hooks() -> &'static RwLock<Option<Hooks>> {
    static HOOKS: OnceLock<RwLock<Option<Hooks>>> = OnceLock::new();
    HOOKS.get_or_init(|| RwLock::new(None))
}

pub(crate) fn set_hooks(observer: MediaGrabObserver, policy: MediaGrabPolicy) {
    *hooks().write().unwrap_or_else(|p| p.into_inner()) = Some(Hooks { observer, policy });
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn buttons_for(profile: ProfileId) -> MediaGrabButtons {
    hooks()
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(|h| (h.policy)(profile))
        .unwrap_or_default()
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn emit(event: MediaGrabObserved) {
    let observer = hooks()
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(|h| h.observer.clone());
    if let Some(observer) = observer {
        observer(event);
    }
}

/// Whether `url` belongs to the site `page` shows: the same host, or one a
/// subdomain of the other, ignoring a leading `www.` or `m.`.
fn same_site(page: &str, url: &str) -> bool {
    fn host(raw: &str) -> Option<String> {
        let rest = raw
            .strip_prefix("https://")
            .or_else(|| raw.strip_prefix("http://"))?;
        let authority = rest.split(['/', '?', '#']).next()?;
        if authority.contains('@') {
            return None;
        }
        let host = authority.rsplit_once(':').map_or(authority, |(h, port)| {
            if port.chars().all(|c| c.is_ascii_digit()) {
                h
            } else {
                authority
            }
        });
        let host = host.to_ascii_lowercase();
        let host = host
            .strip_prefix("www.")
            .or_else(|| host.strip_prefix("m."))
            .unwrap_or(&host)
            .to_string();
        (!host.is_empty()).then_some(host)
    }
    let (Some(page), Some(url)) = (host(page), host(url)) else {
        return false;
    };
    page == url || page.ends_with(&format!(".{url}")) || url.ends_with(&format!(".{page}"))
}

/// A press for `media` on a tab showing `page`: the media must belong to
/// that site (a photo post's image comes from the site's CDN, but the post
/// it names must be the site's).
fn intent_admitted(page: &str, media: &GrabbedMedia) -> bool {
    same_site(page, &media.url)
}

fn web_url(raw: Option<String>) -> Option<String> {
    let raw = raw?;
    if raw.len() > MAX_URL {
        return None;
    }
    let url = url::Url::parse(&raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.to_string())
}

fn field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

/// A bounded line of page text; `None` when blank.
fn text_of(value: &Value, key: &str) -> Option<String> {
    let text: String = value
        .get(key)?
        .as_str()?
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE_CHARS)
        .collect();
    (!text.trim().is_empty()).then_some(text)
}

fn names_tracks(media: &GrabbedMedia) -> bool {
    url::Url::parse(&media.url)
        .is_ok_and(|u| u.scheme() == "https" && u.host_str() == Some(TRACKS_HOST))
}

/// The songs a press names, bounded; `None` without any.
fn tracks_of(raw: &Value) -> Option<GrabbedTracks> {
    let named = raw.get("tracks")?.as_array()?;
    let tracks: Vec<GrabbedTrack> = named
        .iter()
        .take(MAX_GRABBED_TRACKS)
        .filter_map(|track| {
            Some(GrabbedTrack {
                artist: text_of(track, "artist")?,
                title: text_of(track, "title")?,
            })
        })
        .collect();
    if tracks.is_empty() {
        return None;
    }
    let total = raw
        .get("total")
        .and_then(Value::as_u64)
        .and_then(|t| u32::try_from(t).ok())
        .unwrap_or(0)
        .max(tracks.len() as u32);
    Some(GrabbedTracks {
        collection: text_of(raw, "collection"),
        collection_artist: text_of(raw, "collectionArtist"),
        collection_type: match raw.get("collectionType").and_then(Value::as_str) {
            Some("album") => Some(GrabbedCollection::Album),
            Some("playlist") => Some(GrabbedCollection::Playlist),
            _ => None,
        },
        tracks,
        total,
    })
}

fn media_of(raw: &Value) -> Option<GrabbedMedia> {
    let url = web_url(field(raw, "url"))?;
    let site = match raw.get("site").and_then(Value::as_str) {
        Some(
            s @ ("youtube" | "tiktok" | "instagram" | "facebook" | "spotify" | "threads" | "x"
            | "reddit"),
        ) => s.to_string(),
        _ => "video".to_string(),
    };
    let title = text_of(raw, "title");
    Some(GrabbedMedia {
        url,
        site,
        title,
        thumbnail: web_url(field(raw, "thumbnail")),
        images: addresses_of(raw, "images"),
        videos: addresses_of(raw, "videos"),
        total: raw
            .get("total")
            .and_then(Value::as_u64)
            .map_or(0, |t| t.min(1_000) as u32),
        blocked: match raw.get("blocked").and_then(Value::as_str) {
            Some("blob_video") => Some(GrabBlocked::BlobVideo),
            Some("inline_image") => Some(GrabBlocked::InlineImage),
            _ => None,
        },
    })
}

/// A post's file addresses under `key`: `https` only, deduplicated, bounded.
fn addresses_of(raw: &Value, key: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .take(MAX_POST_IMAGES * 2)
    {
        let Some(url) = web_url(item.as_str().map(str::to_string)) else {
            continue;
        };
        if url.starts_with("https://") && !out.contains(&url) {
            out.push(url);
        }
        if out.len() >= MAX_POST_IMAGES {
            break;
        }
    }
    out
}

/// Parses a drain result: JSON-encoded (WebView2 returns the string value
/// as JSON), bounded, every URL re-checked.
pub(crate) fn parse_drain(raw: &str) -> (Vec<GrabbedMedia>, Vec<MediaIntent>) {
    if raw.len() > MAX_RAW {
        return (Vec::new(), Vec::new());
    }
    let inner = serde_json::from_str::<String>(raw).unwrap_or_else(|_| raw.to_string());
    let Ok(drain) = serde_json::from_str::<Value>(&inner) else {
        return (Vec::new(), Vec::new());
    };
    let list = |key: &str| {
        drain
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let media = list("media")
        .iter()
        .take(MAX_MEDIA)
        .filter_map(media_of)
        .collect();
    let intents = list("intents")
        .iter()
        .take(MAX_INTENTS)
        .filter_map(|i| {
            let kind = match i.get("kind").and_then(Value::as_str) {
                Some("quick") => MediaIntentKind::Quick,
                Some("picker") => MediaIntentKind::Picker,
                Some("image") => MediaIntentKind::Image,
                _ => return None,
            };
            let raw = i.get("media")?;
            let media = media_of(raw)?;
            // Spotify's own media is never downloadable: a press there must
            // name songs, and no other page may name any.
            let tracks = tracks_of(raw).filter(|_| names_tracks(&media));
            if tracks.is_none() && (names_tracks(&media) || media.site == "spotify") {
                return None;
            }
            // An image press names exactly one image, or says why it cannot.
            let one = media.images.len() == 1 || media.blocked == Some(GrabBlocked::InlineImage);
            if kind == MediaIntentKind::Image && !one {
                return None;
            }
            Some(MediaIntent {
                kind,
                media,
                tracks,
                page: None,
            })
        })
        .collect();
    (media, intents)
}

/// Per-view grabber state.
#[derive(Default)]
pub(super) struct MediaGrabSlot {
    #[cfg(target_os = "windows")]
    nonce: Option<String>,
    #[cfg(target_os = "windows")]
    poll: Option<crate::platform::imp::ContentPolicyTimeout>,
    #[cfg(target_os = "windows")]
    in_flight: bool,
    #[cfg(target_os = "windows")]
    last_media: Vec<GrabbedMedia>,
}

#[cfg(target_os = "windows")]
impl MediaGrabSlot {
    pub(super) fn new_enabled() -> (Self, String) {
        let raw = windows_core::GUID::new()
            .map(|g| g.to_u128())
            .unwrap_or_else(|_| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(7)
                    ^ (u128::from(std::process::id()) << 64)
            });
        let nonce = format!("__zephium_mg_{raw:032x}__");
        let script = SCRIPT_TEMPLATE.replace("__ZEPHIUM_MG_KEY__", &nonce);
        (
            Self {
                nonce: Some(nonce),
                poll: None,
                in_flight: false,
                last_media: Vec::new(),
            },
            script,
        )
    }
}

#[cfg(target_os = "windows")]
impl super::EngineHost {
    pub(super) fn sync_media_grabber_for_visible_tab(&mut self, id: ItemId) {
        let Some(view) = self.views.get(&id) else {
            return;
        };
        if view.media_grab.nonce.is_none() || view.media_grab.poll.is_some() {
            return;
        }
        if !self.hidden.contains(&id) {
            self.schedule_media_grab_poll(id);
        }
    }

    pub(super) fn pause_media_grabber_poll(&mut self, id: ItemId) {
        if let Some(view) = self.views.get_mut(&id) {
            view.media_grab.poll = None;
        }
    }

    fn schedule_media_grab_poll(&mut self, id: ItemId) {
        if self.hidden.contains(&id) {
            self.pause_media_grabber_poll(id);
            return;
        }
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        if view.media_grab.nonce.is_none() {
            return;
        }
        view.media_grab.poll =
            crate::platform::imp::schedule_browser_timeout(POLL_INTERVAL, move || {
                let _ = super::try_with(move |host| host.poll_media_grabber(id));
            });
    }

    fn poll_media_grabber(&mut self, id: ItemId) {
        if self.hidden.contains(&id) {
            self.pause_media_grabber_poll(id);
            return;
        }
        let Some(partition) = self.partitions.get(&id).copied() else {
            return;
        };
        if matches!(partition, super::Partition::Ephemeral(_)) {
            return;
        }
        let profile = partition.profile();
        let show = buttons_for(profile);
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        view.media_grab.poll = None;
        if view.media_grab.in_flight {
            self.schedule_media_grab_poll(id);
            return;
        }
        let Some(nonce) = view.media_grab.nonce.clone() else {
            return;
        };
        view.media_grab.in_flight = true;
        let script = format!(
            "globalThis[{nonce:?}]?.drain({}, {}, {}) ?? \"{{}}\"",
            show.videos, show.search_images, show.web_images
        );
        let started = view
            .view
            .evaluate_script_with_callback(&script, move |raw| {
                let _ =
                    super::try_with(move |host| host.handle_media_grab_drain(id, profile, &raw));
            });
        if started.is_err() {
            if let Some(view) = self.views.get_mut(&id) {
                view.media_grab.in_flight = false;
            }
            self.schedule_media_grab_poll(id);
        }
    }

    fn handle_media_grab_drain(&mut self, id: ItemId, profile: ProfileId, raw: &str) {
        let (media, mut intents) = parse_drain(raw);
        // The page shares the script's world and could forge a press: an
        // intent counts only for media of the site the tab itself shows, and
        // never on a site this Space blocked from downloading.
        if !intents.is_empty() {
            let page = self
                .views
                .get(&id)
                .and_then(|view| view.navigation.committed_snapshot())
                .map(|(_, page)| page);
            let blocked = page.as_deref().is_some_and(|page| {
                self.downloads
                    .as_ref()
                    .is_some_and(|downloads| downloads.site_blocked(profile, page))
            });
            intents.retain(|intent| {
                !blocked
                    && page
                        .as_deref()
                        .is_some_and(|page| intent_admitted(page, &intent.media))
            });
            for intent in &mut intents {
                intent.page = page.clone();
            }
        }
        let changed = self.views.get_mut(&id).is_some_and(|view| {
            view.media_grab.in_flight = false;
            let changed = view.media_grab.last_media != media;
            if changed {
                view.media_grab.last_media = media.clone();
            }
            changed
        });
        let still_ours = self.partitions.get(&id).is_some_and(|p| {
            p.profile() == profile && !matches!(p, super::Partition::Ephemeral(_))
        });
        if still_ours && (changed || !intents.is_empty()) {
            emit(MediaGrabObserved {
                tab_id: id,
                storage_profile: profile,
                media,
                intents,
            });
        }
        self.schedule_media_grab_poll(id);
    }
}

/// Answers once with a tab's `Cookie` header for `url`, from the tab's own
/// Space cookie manager; `None` when the tab is gone, private, in another
/// Space, or has none.
pub type PageCookiesDone = Box<dyn FnOnce(Option<String>) + Send>;

#[cfg(target_os = "windows")]
impl super::EngineHost {
    pub(crate) fn page_cookies(
        &mut self,
        tab: ItemId,
        expected: ProfileId,
        url: String,
        done: PageCookiesDone,
    ) {
        use std::cell::RefCell;
        use std::rc::Rc;
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_2;
        use windows::core::Interface as _;
        use wry::WebViewExtWindows;
        let ours = self.partitions.get(&tab).is_some_and(|p| {
            p.profile() == expected && !matches!(p, super::Partition::Ephemeral(_))
        });
        let Some(view) = self.views.get(&tab).filter(|_| ours) else {
            return done(None);
        };
        if web_url(Some(url.clone())).is_none() {
            return done(None);
        }
        // The page script's data is untrusted: a page could name any site.
        // Space cookies go only to the site the tab itself shows.
        let page = view.navigation.committed_snapshot().map(|(_, page)| page);
        if !page.as_deref().is_some_and(|page| same_site(page, &url)) {
            return done(None);
        }
        // SAFETY: the live controller of this view, on its UI thread.
        let manager = unsafe { view.view.controller().CoreWebView2() }
            .ok()
            .and_then(|core| core.cast::<ICoreWebView2_2>().ok())
            .and_then(|core| unsafe { core.CookieManager() }.ok());
        let Some(manager) = manager else {
            return done(None);
        };
        let slot = Rc::new(RefCell::new(Some(done)));
        let callback = slot.clone();
        let handler =
            webview2_com::GetCookiesCompletedHandler::create(Box::new(move |status, cookies| {
                if let Some(done) = callback.borrow_mut().take() {
                    let header = status
                        .ok()
                        .and(cookies)
                        .and_then(|list| super::downloads::cookie_header(&list));
                    done(header);
                }
                Ok(())
            }));
        let value = windows_core::HSTRING::from(url.as_str());
        // SAFETY: URL and handler outlive the call; the handler runs on this thread.
        if unsafe { manager.GetCookies(windows_core::PCWSTR(value.as_ptr()), &handler) }.is_err() {
            if let Some(done) = slot.borrow_mut().take() {
                done(None);
            }
        }
    }

    /// The User-Agent a tab of `expected` sends, from its native settings
    /// (never from the page): sites that bind their cookies to it get the
    /// same from yt-dlp. `None` for a private or another Space's tab.
    pub(crate) fn page_user_agent(&mut self, tab: ItemId, expected: ProfileId) -> Option<String> {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings2;
        use windows::core::Interface as _;
        use wry::WebViewExtWindows;
        let ours = self.partitions.get(&tab).is_some_and(|p| {
            p.profile() == expected && !matches!(p, super::Partition::Ephemeral(_))
        });
        let view = self.views.get(&tab).filter(|_| ours)?;
        // SAFETY: the live controller of this view, on its UI thread.
        let settings = unsafe { view.view.controller().CoreWebView2() }
            .ok()
            .and_then(|core| unsafe { core.Settings() }.ok())
            .and_then(|s| s.cast::<ICoreWebView2Settings2>().ok())?;
        let mut raw = windows::core::PWSTR::null();
        // SAFETY: the out-pointer is ours; the string is freed by take_string.
        unsafe { settings.UserAgent(&mut raw) }.ok()?;
        super::downloads::take_string(raw, 1024)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drains_are_bounded_and_every_url_rechecked() {
        let raw = serde_json::to_string(
            &serde_json::json!({
                "media": [
                    {"url": "https://www.youtube.com/watch?v=abc", "site": "youtube", "title": "A\u{0007}B", "thumbnail": "javascript:alert(1)"},
                    {"url": "file:///C:/x.mp4", "site": "video"},
                    {"url": "https://u:p@e.com/v", "site": "video"},
                    {"url": "https://e.com/v.mp4", "site": "evil"}
                ],
                "intents": [
                    {"kind": "quick", "media": {"url": "https://www.tiktok.com/@a/video/1", "site": "tiktok"}},
                    {"kind": "exec", "media": {"url": "https://e.com"}},
                    {"kind": "picker", "media": {"url": "--exec=calc"}}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let (media, intents) = parse_drain(&raw);
        assert_eq!(media.len(), 2);
        assert_eq!(media[0].title.as_deref(), Some("AB"));
        assert_eq!(media[0].thumbnail, None);
        assert_eq!(media[1].site, "video");
        assert_eq!(intents.len(), 1);
        assert_eq!(intents[0].kind, MediaIntentKind::Quick);
        assert_eq!(parse_drain("not json"), (Vec::new(), Vec::new()));
        assert_eq!(parse_drain(&"x".repeat(MAX_RAW + 1)).0.len(), 0);
    }

    #[test]
    fn a_posts_images_are_kept_only_as_https_addresses_in_order_and_bounded() {
        let many: Vec<String> = (0..50)
            .map(|i| format!("https://scontent.cdninstagram.com/v/{i}.jpg"))
            .collect();
        let raw = serde_json::json!({
            "media": [
                {"url": "https://www.instagram.com/p/C1/", "site": "instagram",
                 "images": ["https://scontent.cdninstagram.com/v/1.jpg",
                            "http://scontent.cdninstagram.com/v/2.jpg",
                            "javascript:alert(1)",
                            "https://scontent.cdninstagram.com/v/3.jpg",
                            "https://scontent.cdninstagram.com/v/1.jpg", 7]},
                {"url": "https://www.instagram.com/p/C2/", "site": "instagram", "images": many},
                {"url": "https://www.instagram.com/p/C3/", "site": "instagram", "images": "x"},
                {"url": "https://www.youtube.com/watch?v=abc", "site": "youtube"}
            ],
            "intents": []
        })
        .to_string();
        let (media, _) = parse_drain(&raw);
        assert_eq!(
            media[0].images,
            [
                "https://scontent.cdninstagram.com/v/1.jpg",
                "https://scontent.cdninstagram.com/v/3.jpg"
            ]
        );
        assert_eq!(media[1].images.len(), MAX_POST_IMAGES);
        assert!(media[2].images.is_empty());
        assert!(media[3].images.is_empty());
    }

    #[test]
    fn a_spotify_press_names_bounded_songs_and_no_other_site_can() {
        let press = |url: &str, site: &str, extra: Value| {
            let mut media = serde_json::json!({"url": url, "site": site});
            if let (Some(to), Some(from)) = (media.as_object_mut(), extra.as_object()) {
                to.extend(from.clone());
            }
            let raw = serde_json::json!({
                "media": [],
                "intents": [{"kind": "picker", "media": media}]
            });
            parse_drain(&raw.to_string()).1
        };
        let songs = |n: usize| -> Vec<Value> {
            (0..n)
                .map(|i| serde_json::json!({"artist": "A", "title": format!("S{i}")}))
                .collect()
        };
        let list = "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M";
        let found = press(
            list,
            "spotify",
            serde_json::json!({
                "collection": "Mix\u{0}", "collectionArtist": "x".repeat(5000),
                "collectionType": "album", "total": 214, "tracks": songs(80)
            }),
        );
        let tracks = found[0].tracks.as_ref().unwrap();
        assert_eq!(tracks.tracks.len(), MAX_GRABBED_TRACKS);
        assert_eq!(tracks.total, 214);
        assert_eq!(tracks.collection.as_deref(), Some("Mix"));
        let artist = tracks.collection_artist.as_deref();
        assert_eq!(artist.map(str::len), Some(MAX_TITLE_CHARS));
        assert_eq!(tracks.collection_type, Some(GrabbedCollection::Album));

        let odd = press(
            list,
            "spotify",
            serde_json::json!({"collectionType": "../x", "total": -4, "tracks": [
                {"artist": "A"}, {"artist": " ", "title": "x"}, 7,
                {"artist": "x".repeat(5000), "title": "T"}
            ]}),
        );
        let tracks = odd[0].tracks.as_ref().unwrap();
        assert_eq!((tracks.tracks.len(), tracks.total), (1, 1));
        assert_eq!(
            (&tracks.collection_artist, tracks.collection_type),
            (&None, None)
        );
        assert_eq!(tracks.tracks[0].artist.len(), MAX_TITLE_CHARS);

        // No songs: nothing to do, and never the page's own address.
        assert!(press(list, "spotify", serde_json::json!({"tracks": []})).is_empty());
        assert!(press(list, "video", serde_json::json!({})).is_empty());
        for url in [
            "https://evil.example/",
            "http://open.spotify.com/",
            "https://open.spotify.com.evil.example/",
        ] {
            let tracks = serde_json::json!({"tracks": songs(1)});
            assert!(press(url, "spotify", tracks.clone()).is_empty(), "{url}");
            assert!(press(url, "video", tracks)
                .iter()
                .all(|i| i.tracks.is_none()));
        }
    }

    #[test]
    fn an_image_press_names_one_image_and_a_post_its_clips_and_count() {
        let press = |kind: &str, extra: Value| {
            let mut media = serde_json::json!({"url": "https://x.com/a/status/1", "site": "x"});
            if let (Some(to), Some(from)) = (media.as_object_mut(), extra.as_object()) {
                to.extend(from.clone());
            }
            let raw = serde_json::json!({
                "media": [], "intents": [{"kind": kind, "media": media}]
            });
            parse_drain(&raw.to_string()).1
        };
        let image = "https://cdn.example/a.jpg";
        let found = press("image", serde_json::json!({"images": [image]}));
        assert_eq!(found[0].kind, MediaIntentKind::Image);
        assert_eq!(found[0].page, None, "only the browser names the page");
        for images in [
            serde_json::json!([]),
            serde_json::json!(["data:image/png;base64,AA"]),
            serde_json::json!(["http://cdn.example/a.jpg"]),
            serde_json::json!([image, "https://cdn.example/b.jpg"]),
        ] {
            assert!(press("image", serde_json::json!({ "images": images })).is_empty());
        }
        let inline = press("image", serde_json::json!({"blocked": "inline_image"}));
        assert_eq!(inline[0].media.blocked, Some(GrabBlocked::InlineImage));

        let post = press(
            "quick",
            serde_json::json!({
                "images": [image], "total": 99_999, "blocked": "other",
                "videos": ["https://x.com/a/status/1/video/2", "blob:https://x.com/1", 4]
            }),
        );
        let media = &post[0].media;
        assert_eq!(media.site, "x");
        assert_eq!(media.videos, ["https://x.com/a/status/1/video/2"]);
        assert_eq!((media.total, media.blocked), (1_000, None));
    }

    #[test]
    fn a_press_counts_only_for_the_site_the_tab_shows() {
        let media = |url: &str| GrabbedMedia {
            url: url.into(),
            site: "video".into(),
            title: None,
            thumbnail: None,
            images: Vec::new(),
            videos: Vec::new(),
            total: 0,
            blocked: None,
        };
        let page = "https://www.tiktok.com/foryou";
        assert!(intent_admitted(
            page,
            &media("https://www.tiktok.com/@a/video/1")
        ));
        assert!(!intent_admitted(
            page,
            &media("https://www.youtube.com/watch?v=x")
        ));
        assert!(!intent_admitted(
            "https://evil.example/",
            &media("https://www.instagram.com/p/C1/")
        ));
    }

    #[test]
    fn space_cookies_stay_with_the_site_the_tab_shows() {
        let page = "https://www.youtube.com/watch?v=abc";
        assert!(same_site(page, "https://www.youtube.com/watch?v=abc"));
        assert!(same_site(page, "https://youtube.com/shorts/x"));
        assert!(same_site(
            "https://m.facebook.com/watch",
            "https://www.facebook.com/reel/1"
        ));
        assert!(same_site(
            "https://www.instagram.com/",
            "https://instagram.com:443/reel/x/"
        ));
        assert!(!same_site(page, "https://accounts.google.com/"));
        assert!(!same_site(page, "https://youtube.com.evil.example/"));
        assert!(!same_site(page, "https://evilyoutube.com/"));
        assert!(!same_site(
            "https://evil.example/",
            "https://user@www.youtube.com/"
        ));
        assert!(!same_site("file:///c:/x", "https://www.youtube.com/"));
    }

    #[test]
    fn the_script_reaches_the_page_only_through_drain() {
        let script = include_str!("media_grabber_script.js");
        assert!(script.contains("mode: \"closed\""));
        assert!(script.contains("event.isTrusted"));
        assert!(script.contains("enumerable: false"));
        assert!(!script.contains("postMessage"));
        assert!(!script.contains("eval("));
        // Results are assembled from primitives with captured methods, so a
        // page's Array or toJSON overrides cannot rewrite them.
        assert!(!script.contains("stringify({"));
        assert!(script.contains("apply(arraySplice, intents"));
        // Styled through element.style only: a page's style-src cannot strip
        // it; feeds are followed by observation, not by events on the video.
        assert!(!script.contains("[\"style\"]"));
        assert!(!script.contains("innerHTML"));
        assert!(script.contains("NativeMutationObserver"));
        // The page-address override is a test seam the browser never fills.
        assert!(script.contains("const PAGE_OVERRIDE = /*__ZEPHIUM_MG_PAGE__*/ null;"));
        assert!(!SCRIPT_TEMPLATE
            .replace("__ZEPHIUM_MG_KEY__", "k")
            .contains("PAGE_OVERRIDE = {"));
    }
}
