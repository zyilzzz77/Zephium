//! A press of the in-page button on one image: saved by the download engine
//! or refused with a reason, never handed back to the browser's own download.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use zephium_core::ids::{ItemId, ProfileId};
use zephium_engine::GrabBlocked;
use zephium_prism::{
    FileStart, PageFile, PageSource, PrismErrorCode, PrismJobView, PrismSettings, PrismStatus,
};

use super::{
    destination_of, emit_notice, manager, note, settings_for, tab_agent, PrismNotice,
    PrismNoticeKind,
};

/// Jobs whose failure the person hears about: they pressed one image and
/// are looking at it.
fn watched() -> &'static Mutex<HashSet<String>> {
    static WATCHED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    WATCHED.get_or_init(|| Mutex::new(HashSet::new()))
}

fn notice(kind: PrismNoticeKind, title: Option<String>, job_id: Option<String>) -> PrismNotice {
    PrismNotice {
        kind,
        site: None,
        title,
        job_id,
        counts: None,
    }
}

/// What to say when a pressed image failed.
fn failure(error: Option<PrismErrorCode>) -> PrismNoticeKind {
    match error {
        Some(PrismErrorCode::Forbidden | PrismErrorCode::Authentication) => {
            PrismNoticeKind::ImageForbidden
        }
        Some(PrismErrorCode::NotAFile) => PrismNoticeKind::ImageNotAnImage,
        _ => PrismNoticeKind::ImageFailed,
    }
}

/// Follows the pressed images' jobs to their end.
pub(super) fn job_changed(job: &PrismJobView) {
    if !matches!(
        job.status,
        PrismStatus::Completed | PrismStatus::Cancelled | PrismStatus::Failed
    ) {
        return;
    }
    let ours = watched()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&job.id);
    if ours && job.status == PrismStatus::Failed {
        emit_notice(notice(
            failure(job.error),
            Some(job.file_name.clone()),
            Some(job.id.clone()),
        ));
    }
}

/// Whether the Space shows the button on images of `page`.
fn offered(settings: &PrismSettings, page: &str) -> bool {
    if zephium_prism::image_search(page) {
        settings.image_button_search
    } else {
        settings.image_button_web
    }
}

/// The image's own name, else what the page calls it.
fn image_name(url: &zephium_prism::Url, title: Option<&str>) -> String {
    let own = zephium_prism::name_from_url(url).filter(|name| {
        name.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty()
                && matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif" | "heic" | "bmp"
                )
        })
    });
    own.unwrap_or_else(|| {
        let title: String = title
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default()
            .chars()
            .take(80)
            .collect();
        let stem = if title.is_empty() { "Image" } else { &title };
        // A title is text, not a path.
        format!(
            "{}.{}",
            stem.replace(['/', '\\'], " "),
            zephium_prism::image_ext(url)
        )
    })
}

pub(super) async fn image_download(
    profile: ProfileId,
    tab: ItemId,
    page: Option<&str>,
    media: &zephium_engine::GrabbedMedia,
) {
    let Some(page) = page.filter(|page| offered(&settings_for(profile), page)) else {
        note("image intent refused: turned off");
        return;
    };
    if media.blocked == Some(GrabBlocked::InlineImage) {
        emit_notice(notice(PrismNoticeKind::ImageInline, None, None));
        return;
    }
    let refused = || notice(PrismNoticeKind::ImageFailed, None, None);
    let url = media
        .images
        .first()
        .and_then(|raw| zephium_prism::validate_url(raw).ok());
    let (Some(url), Some(manager), Some(dir)) = (url, manager(), destination_of(profile).await)
    else {
        emit_notice(refused());
        return;
    };
    let start = FileStart {
        file_name: Some(image_name(&url, media.title.as_deref())),
        url,
        dir,
        cookies: None,
        // Where the tab really is, and no more than its origin.
        referer: zephium_prism::origin_referer(page),
        user_agent: tab_agent(profile, tab).await,
        page: Some(PageSource {
            kind: PageFile::Image,
            site: None,
            title: None,
            alternate: None,
        }),
    };
    match manager.start_file(profile, start) {
        Ok(job) => {
            {
                let mut watched = watched().lock().unwrap_or_else(|p| p.into_inner());
                if watched.len() < 1024 {
                    watched.insert(job.id.clone());
                }
            }
            emit_notice(notice(
                PrismNoticeKind::ImageStarted,
                Some(job.file_name.clone()),
                Some(job.id),
            ));
        }
        Err(_) => {
            note("image refused");
            emit_notice(refused());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_searches_and_other_pages_follow_their_own_setting() {
        let search = "https://www.google.com/search?q=cat&udm=2";
        let page = "https://example.com/gallery";
        let settings = PrismSettings::default();
        assert!(offered(&settings, search));
        assert!(!offered(&settings, page));
        let settings = PrismSettings {
            image_button_search: false,
            image_button_web: true,
            ..PrismSettings::default()
        };
        assert!(!offered(&settings, search));
        assert!(offered(&settings, page));
    }

    #[test]
    fn a_refused_image_says_why() {
        for (code, kind) in [
            (PrismErrorCode::Forbidden, PrismNoticeKind::ImageForbidden),
            (PrismErrorCode::NotAFile, PrismNoticeKind::ImageNotAnImage),
            (PrismErrorCode::Network, PrismNoticeKind::ImageFailed),
        ] {
            assert_eq!(failure(Some(code)), kind);
        }
    }

    #[test]
    fn an_image_keeps_its_own_name_else_the_pages() {
        let name = |url: &str, title: Option<&str>| {
            image_name(&zephium_prism::Url::parse(url).unwrap(), title)
        };
        assert_eq!(name("https://e.com/a/My%20cat.PNG?w=1", None), "My cat.PNG");
        assert_eq!(
            name("https://e.com/image?id=7", Some("A cat / dog")),
            "A cat   dog.jpg"
        );
        assert_eq!(name("https://e.com/", None), "Image.jpg");
    }
}
