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
    /// Links people were sent: those leaving a messaging or mail site.
    #[default]
    Smart,
    /// Those, and links on any site that open a tab of their own or leave it.
    External,
    /// Only from the page's menu.
    Menu,
    Off,
}

impl LinkPeek {
    /// The stored preference; anything unknown is the default.
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("external") => Self::External,
            Some("menu") => Self::Menu,
            Some("off") => Self::Off,
            _ => Self::Smart,
        }
    }

    pub fn automatic(self) -> bool {
        matches!(self, Self::Smart | Self::External)
    }
}

/// What a value the preference once had is called now; none for one it has.
pub fn renamed_trigger(value: &str) -> Option<&'static str> {
    match value {
        "smart" | "external" | "menu" | "off" => None,
        "auto-all" => Some("external"),
        _ => Some("smart"),
    }
}

/// The choice of links, with what the person changed about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeekRules {
    pub mode: LinkPeek,
    /// Links on messaging and mail sites are among them.
    pub messages: bool,
    /// Links on a search engine's pages never are.
    pub skip_search: bool,
}

impl PeekRules {
    pub const DEFAULT: Self = Self {
        mode: LinkPeek::Smart,
        messages: true,
        skip_search: true,
    };

    /// Takes the stored value of a preference; true when it is one of these.
    pub fn apply(&mut self, key: &str, value: Option<&str>) -> bool {
        let on = value != Some("false");
        match key {
            "peek.trigger" => self.mode = LinkPeek::parse(value),
            "peek.messages" => self.messages = on,
            "peek.skip-search" => self.skip_search = on,
            _ => return false,
        }
        true
    }
}

impl Default for PeekRules {
    fn default() -> Self {
        Self::DEFAULT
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

/// Whether `host` is `known` or under it.
fn under(host: &str, known: &str) -> bool {
    host == known
        || host
            .strip_suffix(known)
            .is_some_and(|rest| rest.ends_with('.'))
}

/// Sites, and the paths on them, where people are sent links.
const MESSAGES: &[(&str, &str)] = &[
    ("web.whatsapp.com", "/"),
    ("web.telegram.org", "/"),
    ("discord.com", "/channels"),
    ("ptb.discord.com", "/channels"),
    ("canary.discord.com", "/channels"),
    ("app.slack.com", "/"),
    ("messenger.com", "/"),
    ("facebook.com", "/messages"),
    ("instagram.com", "/direct"),
    ("x.com", "/messages"),
    ("x.com", "/i/chat"),
    ("twitter.com", "/messages"),
    ("chat.line.biz", "/"),
    ("messages.google.com", "/"),
    ("chat.google.com", "/"),
    ("teams.microsoft.com", "/"),
    ("teams.live.com", "/"),
    ("mail.google.com", "/"),
    ("outlook.live.com", "/"),
    ("outlook.office.com", "/"),
    ("outlook.office365.com", "/"),
    ("outlook.cloud.microsoft", "/"),
    ("mail.yahoo.com", "/"),
    ("mail.proton.me", "/"),
];

/// Whether `page` is a messaging or mail page.
pub fn carries_messages(page: &Url) -> bool {
    let Some(host) = page.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let host = host.strip_prefix("www.").unwrap_or(&host);
    MESSAGES.iter().any(|(known, path)| {
        host == *known
            && (*path == "/"
                || page
                    .path()
                    .strip_prefix(path)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
    })
}

/// Search engines whose every page is one of results.
const SEARCH_HOSTS: &[&str] = &[
    "bing.com",
    "duckduckgo.com",
    "search.brave.com",
    "search.yahoo.com",
    "search.yahoo.co.jp",
    "ecosia.org",
    "startpage.com",
    "perplexity.ai",
    "kagi.com",
    "baidu.com",
];

/// Whether `page` is a search engine's: a list of places to go to.
pub fn searches(page: &Url) -> bool {
    let Some(host) = page.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let site = site(&host);
    let google = site.starts_with("google.")
        && (host == site || host.strip_prefix("www.") == Some(site.as_str()))
        && matches!(
            page.path().trim_end_matches('/'),
            "" | "/search" | "/url" | "/webhp" | "/imgres"
        );
    google || site.starts_with("yandex.") || SEARCH_HOSTS.iter().any(|known| under(&host, known))
}

/// Where a site's own hop leads, when the address says so.
fn destination(link: &Url) -> Option<Url> {
    let host = link.host_str()?;
    let hop = (site(host).starts_with("google.") && link.path() == "/url")
        || (site(host) == "bing.com" && link.path() == "/ck/a")
        || (site(host) == "duckduckgo.com" && link.path() == "/l/")
        || matches!(
            host,
            "l.facebook.com" | "l.instagram.com" | "l.messenger.com"
        )
        || under(host, "safelinks.protection.outlook.com");
    if !hop {
        return None;
    }
    link.query_pairs()
        .filter(|(name, _)| matches!(name.as_ref(), "q" | "url" | "uddg" | "u"))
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

/// Hosts that sign people in, whatever the path.
const SIGN_IN_HOSTS: &[&str] = &[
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
];
/// Hosts that take people's money.
const PAY_HOSTS: &[&str] = &[
    "paypal.com",
    "checkout.stripe.com",
    "buy.stripe.com",
    "pay.google.com",
    "midtrans.com",
    "xendit.co",
    "doku.com",
];
/// First labels of hosts kept for signing in, and for paying.
const SIGN_IN_LABELS: &[&str] = &[
    "login", "signin", "signup", "auth", "oauth", "sso", "idp", "accounts",
];
const PAY_LABELS: &[&str] = &["checkout", "pay", "payment", "payments"];
/// Path parts that do the same on any host.
const SIGN_IN_PARTS: &[&str] = &[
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
];
const PAY_PARTS: &[&str] = &["checkout"];

fn known_by(url: &Url, hosts: &[&str], labels: &[&str], parts: &[&str]) -> bool {
    let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let first = host.split('.').next().unwrap_or_default();
    hosts.iter().any(|known| under(&host, known))
        || (host.split('.').count() > 2 && labels.contains(&first))
        || url
            .path_segments()
            .into_iter()
            .flatten()
            .any(|part| parts.iter().any(|known| part.eq_ignore_ascii_case(known)))
}

fn signs_in(url: &Url) -> bool {
    let asks = |name: &str| url.query_pairs().any(|(key, _)| key == name);
    known_by(url, SIGN_IN_HOSTS, SIGN_IN_LABELS, SIGN_IN_PARTS)
        || (asks("client_id") && (asks("redirect_uri") || asks("response_type")))
}

/// Whether a window a page opened is there to sign the person in. Taking
/// money is not: that keeps a real tab.
pub fn sign_in_window(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && !known_by(&url, PAY_HOSTS, PAY_LABELS, PAY_PARTS)
            // `auth` alone is how sites name the door to their providers.
            && (signs_in(&url) || known_by(&url, &[], &[], &["auth"]))
    })
}

/// Whether an address belongs to signing in or paying. Those talk to the page
/// they came from, or bring the person back to it, so they keep a real tab.
pub fn signs_in_or_pays(url: &Url) -> bool {
    signs_in(url) || known_by(url, PAY_HOSTS, PAY_LABELS, PAY_PARTS)
}

/// Whether a link the person pressed opens in a preview by itself.
pub fn previews(
    rules: PeekRules,
    link: &PressedLink,
    target: &str,
    opening: Opening,
    committed: Option<&str>,
) -> bool {
    if !rules.mode.automatic()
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
    if carries_messages(&page) {
        return rules.messages && leaves(&page, &to);
    }
    if rules.mode != LinkPeek::External || (rules.skip_search && searches(&page)) {
        return false;
    }
    match opening {
        Opening::Window { .. } => true,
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

    fn rules(mode: LinkPeek) -> PeekRules {
        PeekRules {
            mode,
            ..PeekRules::DEFAULT
        }
    }

    fn opens(mode: LinkPeek, href: &str, opening: Opening) -> bool {
        previews(rules(mode), &link(href), href, opening, PAGE)
    }

    fn from(rules: PeekRules, page: &str, href: &str) -> [bool; 2] {
        [WINDOW, Opening::Here]
            .map(|opening| previews(rules, &link(href), href, opening, Some(page)))
    }

    #[test]
    fn links_on_a_search_engines_pages_open_as_ever() {
        let out = "https://other.org/";
        for page in [
            "https://www.google.com/search?q=x",
            "https://www.google.co.id/search?q=x&udm=2",
            "https://google.com/",
            "https://www.google.com/url?q=x",
            "https://www.bing.com/search?q=x",
            "https://duckduckgo.com/?q=x",
            "https://html.duckduckgo.com/html/?q=x",
            "https://search.brave.com/search?q=x",
            "https://search.yahoo.com/search?p=x",
            "https://id.search.yahoo.com/search?p=x",
            "https://yandex.ru/search/?text=x",
            "https://yandex.com/search/?text=x",
            "https://www.ecosia.org/search?q=x",
            "https://www.startpage.com/do/search",
            "https://www.perplexity.ai/search/x",
            "https://kagi.com/search?q=x",
            "https://www.baidu.com/s?wd=x",
        ] {
            for mode in [LinkPeek::Smart, LinkPeek::External] {
                assert_eq!(from(rules(mode), page, out), [false; 2], "{page}");
            }
            let asked = PeekRules {
                skip_search: false,
                ..rules(LinkPeek::External)
            };
            assert_eq!(from(asked, page, out), [true; 2], "{page}");
        }
        for page in [
            "https://news.google.com/",
            "https://notbing.com/",
            "https://google.evil.test/search?q=x",
        ] {
            assert_eq!(from(rules(LinkPeek::External), page, out), [true; 2]);
        }
    }

    #[test]
    fn links_people_were_sent_are_previewed() {
        for (page, href) in [
            ("https://web.whatsapp.com/", "https://other.org/a"),
            ("https://web.telegram.org/k/#1", "https://other.org/a"),
            ("https://discord.com/channels/1/2", "https://other.org/a"),
            ("https://app.slack.com/client/T/C", "https://other.org/a"),
            (
                "https://mail.google.com/mail/u/0/#inbox/x",
                "https://www.google.com/url?q=https://other.org/&source=gmail",
            ),
            (
                "https://outlook.live.com/mail/0/",
                "https://nam01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fother.org",
            ),
            ("https://outlook.office.com/mail/", "https://other.org/a"),
            (
                "https://www.instagram.com/direct/t/1/",
                "https://l.instagram.com/?u=https%3A%2F%2Fother.org%2F",
            ),
            ("https://x.com/messages/1", "https://t.co/abc"),
        ] {
            assert_eq!(from(PeekRules::DEFAULT, page, href), [true; 2], "{page}");
            for mode in [LinkPeek::Menu, LinkPeek::Off] {
                assert_eq!(from(rules(mode), page, href), [false; 2], "{page}");
            }
            for mode in [LinkPeek::Smart, LinkPeek::External] {
                let without = PeekRules {
                    messages: false,
                    ..rules(mode)
                };
                assert_eq!(from(without, page, href), [false; 2], "{page}");
            }
        }
        // The site's own pages, signing in, and the rest of such a site.
        for (page, href) in [
            (
                "https://app.slack.com/client/T",
                "https://a.slack.com/files/1",
            ),
            ("https://web.whatsapp.com/", "https://accounts.google.com/x"),
            (
                "https://www.instagram.com/direct/t/1/",
                "https://l.instagram.com/?u=https%3A%2F%2Faccounts.google.com%2Fx",
            ),
            ("https://x.com/home", "https://t.co/abc"),
            ("https://x.com/messagesx", "https://t.co/abc"),
            ("https://web.whatsapp.com.evil.test/", "https://other.org/"),
            ("https://news.test/", "https://other.org/"),
        ] {
            assert_eq!(from(PeekRules::DEFAULT, page, href), [false; 2], "{page}");
        }
    }

    #[test]
    fn only_windows_that_sign_in_count_as_such() {
        for yes in [
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=1",
            "https://github.com/login/oauth/authorize",
            "https://app.firebaseapp.com/__/auth/handler?apiKey=1",
            "https://site.test/auth/google",
        ] {
            assert!(sign_in_window(yes), "{yes}");
        }
        for no in [
            "https://www.paypal.com/signin",
            "https://shop.org/checkout/login",
            "https://site.test/author/x",
            "https://site.test/share",
            "about:blank",
            "javascript:login()",
            "",
        ] {
            assert!(!sign_in_window(no), "{no}");
        }
    }

    #[test]
    fn each_preference_changes_its_own_rule() {
        let mut rules = PeekRules::DEFAULT;
        assert!(rules.apply("peek.trigger", Some("external")));
        assert!(rules.apply("peek.messages", Some("false")));
        assert!(rules.apply("peek.skip-search", Some("false")));
        assert!(!rules.apply("peek.logins", Some("false")));
        assert_eq!(
            rules,
            PeekRules {
                mode: LinkPeek::External,
                messages: false,
                skip_search: false,
            }
        );
        for key in ["peek.trigger", "peek.messages", "peek.skip-search"] {
            assert!(rules.apply(key, None));
        }
        assert_eq!(rules, PeekRules::DEFAULT);
    }

    #[test]
    fn links_to_a_new_tab_or_another_site_are_previewed() {
        for href in ["https://www.example.com/c", "https://other.org/"] {
            assert!(opens(LinkPeek::External, href, WINDOW), "{href}");
        }
        assert!(opens(
            LinkPeek::External,
            "https://other.org/x",
            Opening::Here
        ));
        for same in ["https://www.example.com/c", "https://docs.example.com/"] {
            assert!(!opens(LinkPeek::External, same, Opening::Here), "{same}");
            assert!(!opens(LinkPeek::Smart, same, WINDOW), "{same}");
        }
        // Sites under one public ending are strangers to each other.
        let page = Some("https://one.github.io/");
        let to = "https://two.github.io/";
        assert!(previews(
            rules(LinkPeek::External),
            &link(to),
            to,
            Opening::Here,
            page
        ));
    }

    #[test]
    fn a_search_engines_hop_counts_as_where_it_leads() {
        let all = PeekRules {
            skip_search: false,
            ..rules(LinkPeek::External)
        };
        let google = Some("https://www.google.co.id/search?q=x");
        let hop = |to: &str| {
            let href = format!("https://www.google.co.id/url?sa=t&url={to}");
            previews(all, &link(&href), &href, Opening::Here, google)
        };
        assert!(hop("https%3A%2F%2Fother.org%2F"));
        assert!(!hop("https%3A%2F%2Faccounts.google.com%2Fx"));
        let own = "https://www.google.co.id/search?q=y";
        assert!(!previews(all, &link(own), own, Opening::Here, google));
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
            assert!(!opens(LinkPeek::External, href, WINDOW), "{href}");
            assert!(!opens(LinkPeek::External, href, Opening::Here), "{href}");
        }
        // Nor does anything on such a page open over it.
        let to = "https://other.org/";
        assert!(!previews(
            rules(LinkPeek::External),
            &link(to),
            to,
            WINDOW,
            Some("https://accounts.google.com/signin")
        ));
        for ordinary in [
            "https://notpaypal.com/",
            "https://id.org/",
            "https://id.wikipedia.org/wiki/Kopi",
            "https://a.org/logins",
        ] {
            assert!(opens(LinkPeek::External, ordinary, WINDOW), "{ordinary}");
        }
    }

    #[test]
    fn what_is_not_a_plain_press_of_that_link_goes_its_usual_way() {
        let to = "https://other.org/";
        let ask = |change: fn(&mut PressedLink)| {
            let mut link = link(to);
            change(&mut link);
            previews(rules(LinkPeek::External), &link, to, WINDOW, PAGE)
        };
        assert!(ask(|_| {}));
        assert!(!ask(|link| link.plain = false));
        assert!(!ask(|link| link.download = true));
        assert!(!ask(|link| link.opener = true));
        assert!(!ask(|link| link.href = "https://else.org/".into()));
        assert!(!opens(
            LinkPeek::External,
            to,
            Opening::Window { sized: true }
        ));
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
            assert!(!opens(LinkPeek::External, no, WINDOW), "{no}");
        }
    }

    #[test]
    fn unknown_choices_are_the_default_and_old_ones_have_a_new_name() {
        for (now, mode) in [
            ("smart", LinkPeek::Smart),
            ("external", LinkPeek::External),
            ("menu", LinkPeek::Menu),
            ("off", LinkPeek::Off),
        ] {
            assert_eq!(LinkPeek::parse(Some(now)), mode);
            assert_eq!(renamed_trigger(now), None);
        }
        assert_eq!(renamed_trigger("auto-all"), Some("external"));
        for old in ["auto", "shift", "alt", ""] {
            assert_eq!(LinkPeek::parse(Some(old)), LinkPeek::Smart);
            assert_eq!(renamed_trigger(old), Some("smart"));
        }
        assert_eq!(LinkPeek::parse(None), LinkPeek::Smart);
    }
}
