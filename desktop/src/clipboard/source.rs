//! Where a copy was made: which program or page put it on the clipboard, and
//! whether that may be recorded at all. Decided before the content is read.
//!
//! Only a program's name and a site's host are ever kept, never a path or a
//! whole address: those carry account names, tokens and private ids.

use zephium_core::ids::ProfileId;
use zephium_store::clipboard::ClipboardSource;

/// The runtime every WebView2 application runs its pages in.
const WEBVIEW_HOST: &str = "msedgewebview2.exe";
const MAX_TITLE_CHARS: usize = 120;
const MAX_APP_CHARS: usize = 80;

/// Why a copy was not recorded. Diagnostics carry only these codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Skip {
    /// A private window is what the person is looking at.
    PrivateShown,
    /// A private page made the copy.
    PrivateOwner,
    /// Private tabs were left a moment ago, and it may have been made there.
    PrivateRecent,
    /// Nobody certain made it, and it may have been a private page.
    OwnerUnknown,
    /// The program asked clipboard monitors to leave it alone.
    Excluded,
    /// The history put it there itself.
    Own,
    Busy,
    Changed,
    Empty,
    TooLarge,
    Unsupported,
    Malformed,
    /// The key entries are sealed with does not open for this account.
    Locked,
    Store,
    Backlog,
}

impl Skip {
    pub(super) const fn code(self) -> &'static str {
        match self {
            Self::PrivateShown => "private_shown",
            Self::PrivateOwner => "private_owner",
            Self::PrivateRecent => "private_recent",
            Self::OwnerUnknown => "owner_unknown",
            Self::Excluded => "excluded",
            Self::Own => "own",
            Self::Busy => "busy",
            Self::Changed => "changed",
            Self::Empty => "empty",
            Self::TooLarge => "too_large",
            Self::Unsupported => "unsupported",
            Self::Malformed => "malformed",
            Self::Locked => "locked",
            Self::Store => "store",
            Self::Backlog => "backlog",
        }
    }
}

/// Whose pages a browser process serves, as the engine tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pages {
    Regular(ProfileId),
    Private,
}

/// Everything known about who made a copy, before a byte of it is read.
#[derive(Clone, Debug, Default)]
pub(super) struct Facts {
    pub private_open: bool,
    pub private_shown: bool,
    /// Private tabs are shown, or were until a moment ago.
    pub private_recent: bool,
    /// The clipboard named its owner; otherwise the program is only the one
    /// that was in front.
    pub owner_named: bool,
    /// The program is this one, or serves its interface.
    pub ours: bool,
    /// The program was started by this one.
    pub child_of_ours: bool,
    pub pages: Option<Pages>,
    /// The program's file name.
    pub exe: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    /// A regular Space's page, or the browser's own interface.
    Zephium(Option<ProfileId>),
    Windows,
    Unknown,
}

/// Refuses whatever is, or could be, a private copy.
pub(super) fn classify(facts: &Facts) -> Result<Origin, Skip> {
    if facts.private_shown {
        return Err(Skip::PrivateShown);
    }
    if facts.pages == Some(Pages::Private) {
        return Err(Skip::PrivateOwner);
    }
    // A screenshot shows whatever was on the screen, and its tool can copy it
    // long after: one may be of private tabs for as long as there are any.
    if (facts.private_open || facts.private_recent)
        && facts.exe.as_deref().is_some_and(takes_screenshots)
    {
        return Err(Skip::PrivateRecent);
    }
    if facts.private_open && !facts.owner_named {
        return Err(Skip::OwnerUnknown);
    }
    if let Some(Pages::Regular(profile)) = facts.pages {
        return Ok(Origin::Zephium(Some(profile)));
    }
    // What the window shows can change before a copy is judged. Only one made
    // for certain by a regular page or another program is not from there: the
    // browser's own copies of an address or a link say nothing of whose it was.
    if facts.private_recent && (facts.ours || !facts.owner_named || facts.exe.is_none()) {
        return Err(Skip::PrivateRecent);
    }
    if facts.ours {
        return Ok(Origin::Zephium(None));
    }
    match facts.exe.as_deref() {
        // A page process of ours that serves no open page: it may have been a
        // private window that closed right after the copy.
        Some(_) if facts.child_of_ours => Err(Skip::OwnerUnknown),
        Some(_) => Ok(Origin::Windows),
        None if facts.private_open => Err(Skip::OwnerUnknown),
        None => Ok(Origin::Unknown),
    }
}

/// What the system says of windows and the processes behind them.
pub(super) trait Desktop {
    type Window: Copy;
    fn process_of(&self, window: Self::Window) -> Option<u32>;
    /// The file name of a process's program.
    fn exe_of(&self, process: u32) -> Option<String>;
    /// The windows inside one, each with the name of its class.
    fn inside(&self, window: Self::Window) -> Vec<(Self::Window, String)>;
}

const FRAME_HOST: &str = "ApplicationFrameHost.exe";
/// The class of a Store app's own window, inside the frame drawn around it.
const CORE_WINDOW: &str = "Windows.UI.Core.CoreWindow";

/// Parts of the system that show the windows of others or put their copies on
/// the clipboard for them. None of them ever is where a copy was made.
fn stands_in(exe: &str) -> bool {
    [FRAME_HOST, "RuntimeBroker.exe", "svchost.exe"]
        .iter()
        .any(|known| exe.eq_ignore_ascii_case(known))
}

/// The process whose content a window shows. A Store app's frame belongs to
/// the system's frame host, and the app is a window of its own inside it.
fn shown_by<D: Desktop>(desktop: &D, window: D::Window) -> Option<u32> {
    let host = desktop.process_of(window)?;
    let framed = desktop
        .exe_of(host)
        .is_some_and(|exe| exe.eq_ignore_ascii_case(FRAME_HOST));
    if !framed {
        return Some(host);
    }
    let mut other = None;
    for (window, class) in desktop.inside(window) {
        let Some(process) = desktop.process_of(window).filter(|id| *id != host) else {
            continue;
        };
        if class == CORE_WINDOW {
            return Some(process);
        }
        other = other.or(Some(process));
    }
    other.or(Some(host))
}

/// The process that made the current copy, and whether the clipboard named it
/// or it is only the one in front. Neither is a part of the system that acted
/// for another program: then nobody is named.
pub(super) fn maker<D: Desktop>(
    desktop: &D,
    owner: Option<D::Window>,
    front: Option<D::Window>,
) -> (Option<u32>, bool) {
    let itself = |window| {
        shown_by(desktop, window)
            .filter(|process| !desktop.exe_of(*process).is_some_and(|exe| stands_in(&exe)))
    };
    match owner.and_then(itself) {
        Some(process) => (Some(process), true),
        None => (front.and_then(itself), false),
    }
}

/// Whether a program is one of Windows' own screenshot tools: today's Snipping
/// Tool, and the two that did its work on earlier versions.
pub(super) fn takes_screenshots(exe: &str) -> bool {
    [
        "SnippingTool.exe",
        "ScreenClippingHost.exe",
        "ScreenSketch.exe",
    ]
    .iter()
    .any(|known| exe.eq_ignore_ascii_case(known))
}

pub(super) fn is_webview_host(exe: &str) -> bool {
    exe.eq_ignore_ascii_case(WEBVIEW_HOST)
}

/// `host` or `host:port` of a web address. The user name, path, query and
/// fragment never leave this function.
pub(super) fn site_host(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str().filter(|host| !host.is_empty())?;
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

/// One line of at most `max` characters, or nothing.
fn line(text: &str, max: usize) -> Option<String> {
    let mut out = String::new();
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()) {
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.chars().count() > max {
            let mut cut: String = out.chars().take(max - 1).collect();
            cut.push('…');
            return Some(cut);
        }
    }
    (!out.is_empty()).then_some(out)
}

pub(super) fn site_title(title: &str) -> Option<String> {
    line(title, MAX_TITLE_CHARS)
}

/// The file name of a program's path, on either separator.
pub(super) fn file_name(path: &str) -> Option<String> {
    let name = path.rsplit(['\\', '/']).next()?;
    line(name, MAX_APP_CHARS).filter(|name| !name.contains(['?', '#', '@']))
}

/// The name people know a program by: what its file describes itself as, or
/// its file name without the extension.
pub(super) fn app_name(described: Option<&str>, exe: &str) -> Option<String> {
    let described = described
        .and_then(|name| line(name, MAX_APP_CHARS))
        // Some builds leave their own path or file name in the description.
        .filter(|name| !name.contains(['\\', '/']) && !name.to_ascii_lowercase().ends_with(".exe"));
    described.or_else(|| {
        let stem = exe
            .len()
            .checked_sub(4)
            .filter(|at| {
                exe.get(*at..)
                    .is_some_and(|end| end.eq_ignore_ascii_case(".exe"))
            })
            .and_then(|at| exe.get(..at))
            .unwrap_or(exe);
        let mut spaced = stem.replace(['_', '-'], " ");
        if let Some(first) = spaced.get(..1).map(str::to_uppercase) {
            spaced.replace_range(..1, &first);
        }
        line(&spaced, MAX_APP_CHARS)
    })
}

/// The browser's own page a copy came from, as the interface names it.
fn own_page_title(page: &str) -> Option<&'static str> {
    Some(match page {
        "settings" => "Settings",
        "extensions" => "Extensions",
        "history" => "History",
        "downloads" => "Downloads",
        "work" => "Work",
        "tasks" => "Tasks",
        "notes" => "Notes",
        "time" => "Time",
        "source" => "Page source",
        _ => return None,
    })
}

/// The page in front when a copy was made in the browser.
#[derive(Clone, Debug, Default)]
pub(super) struct Front {
    /// The regular webpage in front: its storage, address and title.
    pub page: Option<(ProfileId, String, String)>,
    pub own_page: Option<&'static str>,
}

/// A copy made in the browser. The page in front is named only when it is
/// the one whose process made the copy; another Space's never is.
pub(super) fn zephium(profile: Option<ProfileId>, front: &Front) -> ClipboardSource {
    let page = profile.and_then(|profile| {
        front
            .page
            .as_ref()
            .filter(|(storage, _, _)| *storage == profile)
    });
    let site_host = page.and_then(|(_, address, _)| site_host(address));
    let site_title = match (page, profile) {
        (Some((_, _, title)), _) if site_host.is_some() => site_title(title),
        (None, None) => front
            .own_page
            .and_then(own_page_title)
            .map(ToOwned::to_owned),
        _ => None,
    };
    ClipboardSource {
        kind: Some("zephium".into()),
        app: Some("Zephium".into()),
        app_exe: None,
        site_host,
        site_title,
    }
}

pub(super) fn windows(described: Option<&str>, exe: &str) -> ClipboardSource {
    match app_name(described, exe) {
        Some(app) => ClipboardSource {
            kind: Some("windows".into()),
            app: Some(app),
            app_exe: file_name(exe),
            ..ClipboardSource::default()
        },
        None => unknown(),
    }
}

pub(super) fn unknown() -> ClipboardSource {
    ClipboardSource {
        kind: Some("unknown".into()),
        ..ClipboardSource::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(exe: &str) -> Facts {
        Facts {
            owner_named: true,
            exe: Some(exe.into()),
            ..Facts::default()
        }
    }

    #[test]
    fn only_windows_own_tools_take_screenshots() {
        for tool in [
            "SnippingTool.exe",
            "screenclippinghost.EXE",
            "ScreenSketch.exe",
        ] {
            assert!(takes_screenshots(tool), "{tool}");
            // Taken over a private window, one is refused like any copy.
            let private = Facts {
                private_open: true,
                private_shown: true,
                ..program(tool)
            };
            assert_eq!(classify(&private), Err(Skip::PrivateShown));
            // It may be of private tabs set aside, or left a moment ago.
            for facts in [
                Facts {
                    private_open: true,
                    ..program(tool)
                },
                Facts {
                    private_recent: true,
                    ..program(tool)
                },
            ] {
                assert_eq!(classify(&facts), Err(Skip::PrivateRecent), "{tool}");
            }
            assert_eq!(classify(&program(tool)), Ok(Origin::Windows));
        }
        for other in ["mspaint.exe", "SnippingTool.exe.bak", "svchost.exe", ""] {
            assert!(!takes_screenshots(other), "{other}");
        }
    }

    #[test]
    fn a_private_copy_is_refused_by_either_layer() {
        let profile = ProfileId::from(1);
        // What the window shows, whoever made the copy.
        for facts in [
            program("notepad.exe"),
            Facts {
                pages: Some(Pages::Regular(profile)),
                ..program(WEBVIEW_HOST)
            },
        ] {
            let shown = Facts {
                private_open: true,
                private_shown: true,
                ..facts
            };
            assert_eq!(classify(&shown), Err(Skip::PrivateShown));
        }
        // Whose process made it, whatever the window shows.
        let owner = Facts {
            pages: Some(Pages::Private),
            ..program(WEBVIEW_HOST)
        };
        assert_eq!(classify(&owner), Err(Skip::PrivateOwner));
    }

    #[test]
    fn a_copy_heard_of_just_after_leaving_private_tabs_is_refused() {
        let left = |facts: Facts| {
            classify(&Facts {
                private_recent: true,
                ..facts
            })
        };
        // The browser's own copies: an address, a link's, a page's title.
        let ours = Facts {
            ours: true,
            ..program("zephium.exe")
        };
        assert_eq!(left(ours.clone()), Err(Skip::PrivateRecent));
        assert_eq!(classify(&ours), Ok(Origin::Zephium(None)));
        // The private window is gone already, and its process with it.
        let gone = Facts {
            owner_named: true,
            ..Facts::default()
        };
        assert_eq!(left(gone), Err(Skip::PrivateRecent));
        let unnamed = Facts {
            owner_named: false,
            ..program("notepad.exe")
        };
        assert_eq!(left(unnamed), Err(Skip::PrivateRecent));
        // What was certainly made elsewhere is kept all the same.
        assert_eq!(left(program("notepad.exe")), Ok(Origin::Windows));
        let profile = ProfileId::from(3);
        let page = Facts {
            pages: Some(Pages::Regular(profile)),
            ..program(WEBVIEW_HOST)
        };
        assert_eq!(left(page), Ok(Origin::Zephium(Some(profile))));
    }

    /// Windows by number: whose each is, its class, and the one it is inside.
    struct Simulated {
        windows: Vec<(u32, u32, &'static str, Option<u32>)>,
        programs: Vec<(u32, &'static str)>,
    }

    impl Desktop for Simulated {
        type Window = u32;
        fn process_of(&self, window: u32) -> Option<u32> {
            let found = self.windows.iter().find(|(id, ..)| *id == window)?;
            Some(found.1)
        }
        fn exe_of(&self, process: u32) -> Option<String> {
            let found = self.programs.iter().find(|(id, _)| *id == process)?;
            Some(found.1.into())
        }
        fn inside(&self, window: u32) -> Vec<(u32, String)> {
            self.windows
                .iter()
                .filter(|(.., within)| *within == Some(window))
                .map(|(id, _, class, _)| (*id, (*class).into()))
                .collect()
        }
    }

    #[test]
    fn a_store_app_is_found_inside_the_frame_the_system_draws() {
        let desktop = Simulated {
            windows: vec![
                (1, 10, "ApplicationFrameWindow", None),
                (2, 10, "ApplicationFrameTitleBarWindow", Some(1)),
                // Another program's helper window can be in there as well.
                (3, 30, "ApplicationFrameInputSinkWindow", Some(1)),
                (4, 20, CORE_WINDOW, Some(1)),
                (5, 40, "Notepad", None),
                (6, 50, "ClipboardBroker", None),
                // A frame whose app is asleep has none of its windows inside.
                (7, 10, "ApplicationFrameWindow", None),
                (8, 10, "ApplicationFrameTitleBarWindow", Some(7)),
                // An app drawn by its own process, without a core window.
                (9, 10, "ApplicationFrameWindow", None),
                (11, 60, "ReactRoot", Some(9)),
            ],
            programs: vec![
                (10, "applicationframehost.EXE"),
                (20, "CalculatorApp.exe"),
                (30, "TextInputHost.exe"),
                (40, "Notepad.exe"),
                (50, "RuntimeBroker.exe"),
                (60, "Store.exe"),
            ],
        };
        // Named by the clipboard, directly or through its frame.
        assert_eq!(maker(&desktop, Some(5), None), (Some(40), true));
        assert_eq!(maker(&desktop, Some(1), Some(5)), (Some(20), true));
        assert_eq!(maker(&desktop, Some(4), Some(5)), (Some(20), true));
        assert_eq!(maker(&desktop, Some(9), None), (Some(60), true));
        // The broker copied for the app in front, which is only likely.
        assert_eq!(maker(&desktop, Some(6), Some(1)), (Some(20), false));
        assert_eq!(maker(&desktop, None, Some(5)), (Some(40), false));
        // Nobody certain is nobody, and never the system's own part.
        assert_eq!(maker(&desktop, Some(6), Some(7)), (None, false));
        assert_eq!(maker(&desktop, Some(7), None), (None, false));
        assert_eq!(maker(&desktop, Some(99), Some(98)), (None, false));
    }

    #[test]
    fn an_uncertain_owner_is_refused_while_a_private_window_exists() {
        for facts in [
            Facts {
                owner_named: false,
                ..program("notepad.exe")
            },
            Facts::default(),
            Facts {
                owner_named: true,
                ..Facts::default()
            },
        ] {
            let open = Facts {
                private_open: true,
                ..facts.clone()
            };
            assert_eq!(classify(&open), Err(Skip::OwnerUnknown));
            assert!(classify(&facts).is_ok());
        }
        // A named program elsewhere is still certain.
        let named = Facts {
            private_open: true,
            ..program("notepad.exe")
        };
        assert_eq!(classify(&named), Ok(Origin::Windows));
    }

    #[test]
    fn a_page_process_that_serves_nothing_any_more_is_refused() {
        // The private window may have closed right after the copy.
        let gone = Facts {
            child_of_ours: true,
            ..program(WEBVIEW_HOST)
        };
        assert_eq!(classify(&gone), Err(Skip::OwnerUnknown));
        // Another program's WebView2 is that program's.
        assert_eq!(classify(&program(WEBVIEW_HOST)), Ok(Origin::Windows));
    }

    #[test]
    fn regular_pages_and_the_interface_are_the_browser() {
        let profile = ProfileId::from(7);
        let page = Facts {
            child_of_ours: true,
            pages: Some(Pages::Regular(profile)),
            ..program(WEBVIEW_HOST)
        };
        assert_eq!(classify(&page), Ok(Origin::Zephium(Some(profile))));
        let interface = Facts {
            ours: true,
            child_of_ours: true,
            ..program(WEBVIEW_HOST)
        };
        assert_eq!(classify(&interface), Ok(Origin::Zephium(None)));
        assert_eq!(classify(&Facts::default()), Ok(Origin::Unknown));
    }

    #[test]
    fn an_address_leaves_only_its_host() {
        for (address, host) in [
            (
                "https://github.com/me/repo?token=abc#frag",
                Some("github.com"),
            ),
            (
                "https://user:pass@open.spotify.com/track/1",
                Some("open.spotify.com"),
            ),
            (
                "http://localhost:5173/callback?code=x",
                Some("localhost:5173"),
            ),
            ("https://example.com:443/", Some("example.com")),
            ("http://[::1]:8080/a", Some("[::1]:8080")),
            ("file:///C:/Users/me/a.txt", None),
            ("data:text/html,secret", None),
            ("chrome-extension://abc/page.html", None),
            ("about:blank", None),
            ("not an address", None),
        ] {
            assert_eq!(site_host(address).as_deref(), host, "{address}");
        }
    }

    #[test]
    fn a_page_is_named_only_when_its_own_process_made_the_copy() {
        let (here, elsewhere) = (ProfileId::from(1), ProfileId::from(2));
        let front = Front {
            page: Some((
                here,
                "https://github.com/me?token=1".into(),
                "  Pull\u{7} request\n #12 ".into(),
            )),
            own_page: None,
        };
        let source = zephium(Some(here), &front);
        assert_eq!(source.kind.as_deref(), Some("zephium"));
        assert_eq!(source.app.as_deref(), Some("Zephium"));
        assert_eq!(source.site_host.as_deref(), Some("github.com"));
        assert_eq!(source.site_title.as_deref(), Some("Pull request #12"));
        for source in [zephium(Some(elsewhere), &front), zephium(None, &front)] {
            assert_eq!((source.site_host, source.site_title), (None, None));
        }
        let settings = Front {
            page: None,
            own_page: Some("notes"),
        };
        let source = zephium(None, &settings);
        assert_eq!(source.site_title.as_deref(), Some("Notes"));
        assert_eq!(source.site_host, None);
    }

    #[test]
    fn a_program_is_a_friendly_name_without_its_path() {
        let source = windows(
            Some("Visual Studio Code"),
            "C:\\Users\\someone\\AppData\\Local\\Programs\\Code.exe",
        );
        assert_eq!(source.kind.as_deref(), Some("windows"));
        assert_eq!(source.app.as_deref(), Some("Visual Studio Code"));
        assert_eq!(source.app_exe.as_deref(), Some("Code.exe"));

        assert_eq!(
            app_name(None, "snipping_tool.EXE").as_deref(),
            Some("Snipping tool")
        );
        assert_eq!(
            app_name(Some("  "), "notepad.exe").as_deref(),
            Some("Notepad")
        );
        assert_eq!(
            app_name(Some("C:\\build\\app.exe"), "app.exe").as_deref(),
            Some("App")
        );
        assert_eq!(app_name(None, "ünï.exe").as_deref(), Some("ünï"));
        assert_eq!(windows(None, "").kind.as_deref(), Some("unknown"));
    }

    #[test]
    fn long_titles_are_cut_to_one_line() {
        let title = site_title(&"judul panjang ".repeat(40)).unwrap();
        assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
        assert!(title.ends_with('…'));
        assert_eq!(site_title(" \n\t "), None);
    }
}
