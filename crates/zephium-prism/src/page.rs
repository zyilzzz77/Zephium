//! Files a web page's script named: the pictures and clips of a post, and
//! images under the pointer. The page picks the address, so these may only
//! come from the public web (redirects and DNS included), must be what they
//! say they are, and never carry the Space's cookies.

use prism_engine::public::is_public_https;
use prism_engine::PageFile;
use url::Url;

use crate::policy::{media_site, validate_url, MediaSite};

/// Where a page-named file came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageSource {
    pub kind: PageFile,
    pub site: Option<MediaSite>,
    pub title: Option<String>,
    /// Asked for once when the first address is refused (403) or gone
    /// (404): a site's own smaller copy.
    pub alternate: Option<Url>,
}

/// The page address a site's CDN expects as Referer.
pub fn site_referer(site: MediaSite) -> Option<&'static str> {
    Some(match site {
        MediaSite::Instagram => "https://www.instagram.com/",
        MediaSite::Tiktok => "https://www.tiktok.com/",
        MediaSite::Facebook => "https://www.facebook.com/",
        MediaSite::Threads => "https://www.threads.com/",
        MediaSite::X => "https://x.com/",
        MediaSite::Reddit => "https://www.reddit.com/",
        MediaSite::Youtube | MediaSite::Spotify | MediaSite::Video => return None,
    })
}

/// `scheme://host/` of a web page, never its path or query.
pub fn origin_referer(page: &str) -> Option<String> {
    let url = validate_url(page).ok()?;
    Some(format!("{}/", url.origin().ascii_serialization()))
}

/// How a stored job remembers it was page-named: the kind and the origin
/// it sent as Referer, both needed when it is resumed after a restart.
pub(crate) fn stored_source(kind: PageFile, referer: Option<&str>) -> String {
    let kind = match kind {
        PageFile::Image => "page_image",
        PageFile::Video => "page_video",
    };
    match referer.and_then(origin_referer) {
        Some(origin) => format!("{kind} {origin}"),
        None => kind.to_string(),
    }
}

pub(crate) fn parse_source(stored: &str) -> Option<(PageFile, Option<String>)> {
    let (kind, referer) = match stored.split_once(' ') {
        Some((kind, referer)) => (kind, origin_referer(referer)),
        None => (stored, None),
    };
    let kind = match kind {
        "page_image" => PageFile::Image,
        "page_video" => PageFile::Video,
        _ => return None,
    };
    Some((kind, referer))
}

fn on(host: &str, domains: &[&str]) -> bool {
    domains
        .iter()
        .any(|d| host == *d || host.strip_suffix(d).is_some_and(|h| h.ends_with('.')))
}

/// The CDNs a site keeps its posts' pictures and clips on.
fn cdns(site: MediaSite) -> &'static [&'static str] {
    match site {
        MediaSite::Instagram | MediaSite::Threads => &["cdninstagram.com", "fbcdn.net"],
        MediaSite::Facebook => &["fbcdn.net"],
        MediaSite::X => &["pbs.twimg.com"],
        MediaSite::Reddit => &["i.redd.it", "preview.redd.it", "external-preview.redd.it"],
        MediaSite::Tiktok => &[
            "tiktokcdn.com",
            "tiktokcdn-us.com",
            "tiktokcdn-eu.com",
            "ibyteimg.com",
            "byteimg.com",
            "tiktokv.com",
        ],
        MediaSite::Youtube | MediaSite::Spotify | MediaSite::Video => &[],
    }
}

/// `raw`, if it is a public `https` file on `site`'s own CDN.
fn cdn_url(raw: &str, site: MediaSite) -> Option<Url> {
    let url = validate_url(raw).ok().filter(is_public_https)?;
    on(url.host_str()?, cdns(site)).then_some(url)
}

/// A post's picture at its full size, with the page's own copy as the
/// alternate where the full one is a guess.
pub fn post_photo(raw: &str, site: MediaSite) -> Option<(Url, Option<Url>)> {
    let url = cdn_url(raw, site)?;
    match site {
        // `/media/<id>?format=jpg&name=small`; anything else on that host
        // is an avatar, a card or a video's cover.
        MediaSite::X => {
            if !url.path().starts_with("/media/") {
                return None;
            }
            let mut full = url.clone();
            let kept: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(k, _)| k != "name")
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            full.query_pairs_mut()
                .clear()
                .extend_pairs(kept)
                .append_pair("name", "orig");
            let alternate = (full != url).then_some(url);
            Some((full, alternate))
        }
        MediaSite::Reddit => match reddit_original(&url) {
            Some(full) => Some((full, Some(url))),
            None => Some((url, None)),
        },
        _ => Some((url, None)),
    }
}

/// `preview.redd.it/<slug>-v0-<id>.jpg?width=…` → `i.redd.it/<id>.jpg`.
fn reddit_original(url: &Url) -> Option<Url> {
    if url.host_str() != Some("preview.redd.it") {
        return None;
    }
    let name = url.path().strip_prefix('/')?;
    let name = name.rsplit_once("-v0-").map_or(name, |(_, own)| own);
    let (id, ext) = name.split_once('.')?;
    let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric());
    (plain(id) && plain(ext))
        .then(|| Url::parse(&format!("https://i.redd.it/{id}.{ext}")).ok())
        .flatten()
}

/// One clip of a post, as the page names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PostClip {
    /// A page of the site yt-dlp reads.
    Page(Url),
    /// The file itself, on the site's CDN.
    File(Url),
}

pub fn post_clip(raw: &str, site: MediaSite) -> Option<PostClip> {
    if site == MediaSite::Threads {
        // No reader for its pages: only a file the page itself plays.
        return cdn_url(raw, site).map(PostClip::File);
    }
    let url = validate_url(raw).ok().filter(is_public_https)?;
    (site != MediaSite::Video && media_site(&url) == site).then_some(PostClip::Page(url))
}

/// A picture's extension as its address gives it (`.png`, or X's
/// `?format=png`), else `jpg`; the server's answer corrects it.
pub fn image_ext(url: &Url) -> String {
    let known = |e: &str| {
        let e = e.to_ascii_lowercase();
        matches!(
            e.as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif" | "heic"
        )
        .then_some(e)
    };
    url.query_pairs()
        .find(|(k, _)| k == "format")
        .and_then(|(_, v)| known(&v))
        .or_else(|| url.path().rsplit_once('.').and_then(|(_, e)| known(e)))
        .unwrap_or_else(|| "jpg".into())
}

/// Whether `page` is an image search: Google, Bing or DuckDuckGo.
pub fn image_search(page: &str) -> bool {
    let Ok(url) = validate_url(page) else {
        return false;
    };
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let has = |key: &str, value: &str| url.query_pairs().any(|(k, v)| k == key && v == value);
    // `google.com`, `google.co.id`, never `google.evil.example`.
    let google = host.strip_prefix("google.").is_some_and(|tld| {
        let labels: Vec<&str> = tld.split('.').collect();
        match labels.as_slice() {
            [one] => *one == "com" || one.len() == 2,
            [second, country] => matches!(*second, "com" | "co") && country.len() == 2,
            _ => false,
        }
    });
    if google {
        return url.path() == "/imgres"
            || (url.path() == "/search" && (has("udm", "2") || has("tbm", "isch")));
    }
    match host {
        "bing.com" | "cn.bing.com" => url.path().starts_with("/images/"),
        "duckduckgo.com" => has("ia", "images") || has("iax", "images"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(raw: &str, site: MediaSite) -> Option<(String, Option<String>)> {
        post_photo(raw, site).map(|(u, a)| (u.to_string(), a.map(|a| a.to_string())))
    }

    #[test]
    fn x_photos_are_asked_for_at_full_size_and_nothing_else_on_the_host_is() {
        let small = "https://pbs.twimg.com/media/GabC-1_x?format=png&name=small";
        assert_eq!(
            photo(small, MediaSite::X),
            Some((
                "https://pbs.twimg.com/media/GabC-1_x?format=png&name=orig".into(),
                Some(small.into())
            ))
        );
        let (url, _) = post_photo(small, MediaSite::X).unwrap();
        assert_eq!(image_ext(&url), "png");
        for raw in [
            "https://pbs.twimg.com/profile_images/1/a_normal.jpg",
            "https://pbs.twimg.com/ext_tw_video_thumb/1/pu/img/a.jpg",
            "https://pbs.twimg.com.evil.example/media/a?format=jpg",
            "http://pbs.twimg.com/media/a?format=jpg",
            "https://127.0.0.1/media/a?format=jpg",
        ] {
            assert_eq!(photo(raw, MediaSite::X), None, "{raw}");
        }
    }

    #[test]
    fn reddit_previews_lead_to_the_original_with_the_preview_kept() {
        let preview = "https://preview.redd.it/my-cat-v0-ab12cd34ef.jpg?width=640&auto=webp&s=1f";
        assert_eq!(
            photo(preview, MediaSite::Reddit),
            Some((
                "https://i.redd.it/ab12cd34ef.jpg".into(),
                Some(preview.into())
            ))
        );
        let plain = "https://preview.redd.it/ab12cd34ef.png?width=640";
        assert_eq!(
            photo(plain, MediaSite::Reddit).unwrap().0,
            "https://i.redd.it/ab12cd34ef.png"
        );
        let external = "https://external-preview.redd.it/x_Y-z.jpg?s=1";
        assert_eq!(
            photo(external, MediaSite::Reddit),
            Some((external.into(), None))
        );
        let own = "https://i.redd.it/ab12cd34ef.gif";
        assert_eq!(photo(own, MediaSite::Reddit), Some((own.into(), None)));
        assert_eq!(photo("https://redd.it/ab.jpg", MediaSite::Reddit), None);
    }

    #[test]
    fn clips_are_the_sites_own_pages_and_threads_only_plays_files() {
        let page = "https://x.com/a/status/1/video/2";
        assert_eq!(
            post_clip(page, MediaSite::X),
            Some(PostClip::Page(page.parse().unwrap()))
        );
        assert_eq!(post_clip("https://evil.example/v", MediaSite::X), None);
        assert_eq!(post_clip("https://e.com/v", MediaSite::Video), None);
        let file = "https://scontent-cgk1-1.cdninstagram.com/o1/v/a.mp4?_nc=1";
        assert_eq!(
            post_clip(file, MediaSite::Threads),
            Some(PostClip::File(file.parse().unwrap()))
        );
        let post = "https://www.threads.com/@a/post/Cx1";
        assert_eq!(post_clip(post, MediaSite::Threads), None);
    }

    #[test]
    fn a_stored_source_keeps_the_kind_and_only_the_origin() {
        let stored = stored_source(
            PageFile::Image,
            Some("https://www.google.com/search?q=secret"),
        );
        assert_eq!(stored, "page_image https://www.google.com/");
        assert_eq!(
            parse_source(&stored),
            Some((PageFile::Image, Some("https://www.google.com/".into())))
        );
        assert_eq!(
            parse_source(&stored_source(PageFile::Video, None)),
            Some((PageFile::Video, None))
        );
        assert_eq!(parse_source("best_mp4_1080p"), None);
    }

    #[test]
    fn image_searches_are_told_from_the_rest_of_the_web() {
        for page in [
            "https://www.google.com/search?q=cat&udm=2",
            "https://www.google.co.id/search?tbm=isch&q=cat",
            "https://www.google.de/imgres?imgurl=x",
            "https://www.bing.com/images/search?q=cat",
            "https://duckduckgo.com/?q=cat&iax=images&ia=images",
        ] {
            assert!(image_search(page), "{page}");
        }
        for page in [
            "https://www.google.com/search?q=cat",
            "https://google.evil.example/search?udm=2",
            "https://google.evil/search?udm=2",
            "https://www.bing.com/search?q=cat",
            "https://duckduckgo.com/?q=cat",
            "https://example.com/images/",
        ] {
            assert!(!image_search(page), "{page}");
        }
    }
}
