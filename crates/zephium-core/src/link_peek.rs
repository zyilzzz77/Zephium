//! Which clicked links open in a preview over their page by themselves.
//!
//! What was clicked is reported from the page's document; what becomes of it
//! is decided here. Anything not known to be a person's plain click on a link
//! goes its usual way, so a site's own windows keep working.

use serde::Deserialize;
use url::Url;

/// Links longer than this are left to the page.
pub const MAX_LINK_BYTES: usize = 8 * 1024;

/// What the person chose for links.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkPeek {
    /// Links that would open a tab of their own, or that leave the site.
    #[default]
    Auto,
    /// Every link to another page.
    All,
    /// Only from the page's menu.
    Menu,
    Off,
}

impl LinkPeek {
    /// The stored preference; anything unknown is the default.
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("auto-all") => Self::All,
            Some("menu") => Self::Menu,
            Some("off") => Self::Off,
            _ => Self::Auto,
        }
    }

    pub fn automatic(self) -> bool {
        matches!(self, Self::Auto | Self::All)
    }
}

/// A link the person pressed, as its document described it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PressedLink {
    pub href: String,
    /// The main button or Enter, with no key held.
    pub plain: bool,
    /// The link saves what it leads to.
    pub download: bool,
    /// The page asked to stay in touch with what the link opens.
    pub opener: bool,
}

/// How the page would open the link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    /// In place of the page.
    Here,
    /// In a window of its own; `sized` when the page gave its measures.
    Window { sized: bool },
}

/// The address a preview may show for a link on the page at `committed`: an
/// ordinary web page, and not a place further down the same one.
pub fn previewable(link: &str, committed: Option<&str>) -> Option<Url> {
    let link = Url::parse(link)
        .ok()
        .filter(|_| link.len() <= MAX_LINK_BYTES)?;
    let web = matches!(link.scheme(), "http" | "https")
        && link.username().is_empty()
        && link.password().is_none()
        && crate::navigation::is_allowed(&link);
    let within = link.fragment().is_some()
        && committed
            .and_then(|page| Url::parse(page).ok())
            .is_some_and(|page| same_page(&page, &link));
    (web && !within).then_some(link)
}

fn same_page(left: &Url, right: &Url) -> bool {
    let bare = |url: &Url| {
        let mut url = url.clone();
        url.set_fragment(None);
        url
    };
    bare(left) == bare(right)
}

/// The site a host belongs to: its registrable domain, or the host itself.
fn site(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    psl::domain_str(&host).map_or_else(|| host.clone(), ToOwned::to_owned)
}

/// Where a search engine's own hop leads, when the address says so.
fn destination(link: &Url) -> Option<Url> {
    let host = link.host_str()?;
    let hop = (site(host).starts_with("google.") && link.path() == "/url")
        || (site(host) == "bing.com" && link.path() == "/ck/a")
        || (site(host) == "duckduckgo.com" && link.path() == "/l/");
    if !hop {
        return None;
    }
    link.query_pairs()
        .filter(|(name, _)| matches!(name.as_ref(), "q" | "url" | "uddg"))
        .find_map(|(_, value)| {
            Url::parse(&value)
                .ok()
                .filter(|url| matches!(url.scheme(), "http" | "https"))
        })
}

/// Whether `link` leads off the site of `page`.
fn leaves(page: &Url, link: &Url) -> bool {
    if destination(link).is_some() || link.path() == "/ck/a" && leads_from_bing(link) {
        return true;
    }
    match (page.host_str(), link.host_str()) {
        (Some(page), Some(link)) => site(page) != site(link),
        _ => true,
    }
}

/// Bing encodes where its hop leads, so only the hop itself is known.
fn leads_from_bing(link: &Url) -> bool {
    link.host_str().is_some_and(|host| site(host) == "bing.com")
}

/// Hosts that sign people in or take their money, whatever the path.
const TRUSTED_HANDS: &[&str] = &[
    "accounts.google.com",
    "accounts.youtube.com",
    "myaccount.google.com",
    "login.microsoftonline.com",
    "login.live.com",
    "login.windows.net",
    "account.microsoft.com",
    "appleid.apple.com",
    "idmsa.apple.com",
    "id.apple.com",
    "auth0.com",
    "okta.com",
    "onelogin.com",
    "paypal.com",
    "checkout.stripe.com",
    "buy.stripe.com",
    "pay.google.com",
    "midtrans.com",
    "xendit.co",
    "doku.com",
];
/// First labels of hosts kept for signing in or paying.
const TRUSTED_LABELS: &[&str] = &[
    "login", "signin", "signup", "auth", "oauth", "sso", "idp", "accounts", "id", "checkout",
    "pay", "payment", "payments",
];
/// Path parts that do the same on any host.
const TRUSTED_PARTS: &[&str] = &[
    "oauth",
    "oauth2",
    "authorize",
    "login",
    "log-in",
    "signin",
    "sign-in",
    "sign_in",
    "signup",
    "sign-up",
    "sso",
    "saml",
    "saml2",
    "openid",
    "openid-connect",
    "checkout",
];

/// Whether an address belongs to signing in or paying. Those talk to the page
/// they came from, or bring the person back to it, so they keep a real tab.
pub fn signs_in_or_pays(url: &Url) -> bool {
    let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let on = |known: &str| {
        host == known
            || host
                .strip_suffix(known)
                .is_some_and(|rest| rest.ends_with('.'))
    };
    let labels = host.split('.').count();
    let first = host.split('.').next().unwrap_or_default();
    if TRUSTED_HANDS.iter().any(|known| on(known))
        || (labels > 2 && TRUSTED_LABELS.contains(&first))
    {
        return true;
    }
    let parts = url.path_segments().into_iter().flatten().any(|part| {
        TRUSTED_PARTS
            .iter()
            .any(|known| part.eq_ignore_ascii_case(known))
    });
    let asks = |name: &str| url.query_pairs().any(|(key, _)| key == name);
    parts || (asks("client_id") && (asks("redirect_uri") || asks("response_type")))
}

/// Whether a link the person pressed opens in a preview by itself.
pub fn previews(
    mode: LinkPeek,
    link: &PressedLink,
    target: &str,
    opening: Opening,
    committed: Option<&str>,
) -> bool {
    if !mode.automatic()
        || !link.plain
        || link.download
        || link.opener
        || link.href != target
        || opening == (Opening::Window { sized: true })
    {
        return false;
    }
    let (Some(to), Some(page)) = (
        previewable(target, committed),
        committed.and_then(|page| Url::parse(page).ok()),
    ) else {
        return false;
    };
    if signs_in_or_pays(&to)
        || signs_in_or_pays(&page)
        || destination(&to).is_some_and(|to| signs_in_or_pays(&to))
    {
        return false;
    }
    match opening {
        Opening::Window { .. } => true,
        Opening::Here if mode == LinkPeek::All => !same_page(&page, &to),
        Opening::Here => leaves(&page, &to),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: Option<&str> = Some("https://www.example.com/a?b=1");
    const WINDOW: Opening = Opening::Window { sized: false };

    fn link(href: &str) -> PressedLink {
        PressedLink {
            href: href.into(),
            plain: true,
            download: false,
            opener: false,
        }
    }

    fn opens(mode: LinkPeek, href: &str, opening: Opening) -> bool {
        previews(mode, &link(href), href, opening, PAGE)
    }

    #[test]
    fn links_to_a_new_tab_or_another_site_are_previewed() {
        for href in ["https://www.example.com/c", "https://other.org/"] {
            assert!(opens(LinkPeek::Auto, href, WINDOW), "{href}");
        }
        assert!(opens(LinkPeek::Auto, "https://other.org/x", Opening::Here));
        for same in ["https://www.example.com/c", "https://docs.example.com/"] {
            assert!(!opens(LinkPeek::Auto, same, Opening::Here), "{same}");
            assert!(opens(LinkPeek::All, same, Opening::Here), "{same}");
        }
        // Sites under one public ending are strangers to each other.
        let page = Some("https://one.github.io/");
        let to = "https://two.github.io/";
        assert!(previews(LinkPeek::Auto, &link(to), to, Opening::Here, page));
    }

    #[test]
    fn a_search_engines_hop_counts_as_where_it_leads() {
        let google = Some("https://www.google.co.id/search?q=x");
        let hop = |to: &str| {
            let href = format!("https://www.google.co.id/url?sa=t&url={to}");
            previews(LinkPeek::Auto, &link(&href), &href, Opening::Here, google)
        };
        assert!(hop("https%3A%2F%2Fother.org%2F"));
        assert!(!hop("https%3A%2F%2Faccounts.google.com%2Fx"));
        let own = "https://www.google.co.id/search?q=y";
        assert!(!previews(
            LinkPeek::Auto,
            &link(own),
            own,
            Opening::Here,
            google
        ));
    }

    #[test]
    fn signing_in_and_paying_keep_their_own_tab() {
        for href in [
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=1",
            "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            "https://appleid.apple.com/auth/authorize",
            "https://github.com/login/oauth/authorize?client_id=1",
            "https://any.org/connect?client_id=1&redirect_uri=x",
            "https://tenant.okta.com/app",
            "https://www.paypal.com/checkoutnow",
            "https://shop.org/checkout",
            "https://auth.any.org/",
        ] {
            assert!(!opens(LinkPeek::Auto, href, WINDOW), "{href}");
            assert!(!opens(LinkPeek::All, href, Opening::Here), "{href}");
        }
        // Nor does anything on such a page open over it.
        let to = "https://other.org/";
        assert!(!previews(
            LinkPeek::All,
            &link(to),
            to,
            WINDOW,
            Some("https://accounts.google.com/signin")
        ));
        for ordinary in [
            "https://notpaypal.com/",
            "https://id.org/",
            "https://a.org/logins",
        ] {
            assert!(opens(LinkPeek::Auto, ordinary, WINDOW), "{ordinary}");
        }
    }

    #[test]
    fn what_is_not_a_plain_press_of_that_link_goes_its_usual_way() {
        let to = "https://other.org/";
        let ask = |change: fn(&mut PressedLink)| {
            let mut link = link(to);
            change(&mut link);
            previews(LinkPeek::All, &link, to, WINDOW, PAGE)
        };
        assert!(ask(|_| {}));
        assert!(!ask(|link| link.plain = false));
        assert!(!ask(|link| link.download = true));
        assert!(!ask(|link| link.opener = true));
        assert!(!ask(|link| link.href = "https://else.org/".into()));
        assert!(!opens(LinkPeek::All, to, Opening::Window { sized: true }));
        for mode in [LinkPeek::Menu, LinkPeek::Off] {
            assert!(!opens(mode, to, WINDOW));
        }
    }

    #[test]
    fn only_another_web_page_can_be_previewed() {
        for ok in [
            "https://www.example.com/c",
            "http://other.test/",
            "https://www.example.com/c#part",
        ] {
            assert!(previewable(ok, PAGE).is_some(), "{ok}");
        }
        for no in [
            "javascript:alert(1)",
            "mailto:a@b.test",
            "tel:+62",
            "data:text/html,x",
            "blob:https://example.test/1",
            "file:///C:/a",
            "about:blank",
            "https://user:pass@example.test/",
            "https://www.example.com/a?b=1#part",
            "",
        ] {
            assert!(previewable(no, PAGE).is_none(), "{no}");
            assert!(!opens(LinkPeek::All, no, WINDOW), "{no}");
        }
    }

    #[test]
    fn unknown_choices_are_the_default() {
        assert_eq!(LinkPeek::parse(Some("menu")), LinkPeek::Menu);
        assert_eq!(LinkPeek::parse(Some("off")), LinkPeek::Off);
        assert_eq!(LinkPeek::parse(Some("auto-all")), LinkPeek::All);
        for old in [None, Some("shift"), Some("alt"), Some("")] {
            assert_eq!(LinkPeek::parse(old), LinkPeek::Auto);
        }
    }
}
