use super::*;

type Log = Arc<Mutex<Vec<Projection>>>;

#[derive(Default)]
struct PeekChrome(Mutex<Vec<ItemId>>);

impl GeometryChrome for PeekChrome {
    fn position(&self, _frame: ChromeFrame) -> bool {
        true
    }
}

impl PresentationChrome for PeekChrome {
    fn apply_tab_for_presentation(
        &self,
        _presentation: ChromePresentation,
        _done: ChromePresentationCallback,
    ) -> ChromePresentationDispatch {
        ChromePresentationDispatch::Applied
    }

    fn apply_peek_presentation(
        &self,
        _window: WindowId,
        presentation: ChromePresentation,
        _done: ChromePresentationCallback,
    ) -> ChromePresentationDispatch {
        assert_eq!(presentation.active, Some(presentation.id));
        self.0.lock().unwrap().push(presentation.id);
        ChromePresentationDispatch::Applied
    }
}

struct Peek {
    shell: Shell,
    engine: Arc<FakeEngine>,
    chrome: Arc<PeekChrome>,
    screen: Screen,
    log: Log,
}

fn peek() -> Peek {
    let engine = Arc::new(FakeEngine::default());
    engine
        .hosts_mini_windows
        .store(true, std::sync::atomic::Ordering::Release);
    let chrome = Arc::new(PeekChrome::default());
    let screen: Screen = Arc::new(Mutex::new(ItemsState {
        projection_revision: String::new(),
        profile: None,
        spaces: Vec::new(),
        active_space_id: None,
        nodes: Vec::new(),
        tabs: Vec::new(),
        active: None,
        split_group: None,
    }));
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let (sink, record) = (screen.clone(), log.clone());
    let mut shell = Shell::new_with_failure(
        engine.clone(),
        Arc::new(FakeStore::default()),
        Arc::new(ImmediateAllowAllCompiler),
        Box::new(|_| {}),
        chrome.clone(),
        Box::new(move |projection| {
            record.lock().unwrap().push(projection.clone());
            apply_projection(&mut sink.lock().unwrap(), projection);
        }),
    );
    shell.handle(Command::SetWindowSize(Size::new(1200.0, 800.0)));
    shell.handle(Command::Bootstrap);
    Peek {
        shell,
        engine,
        chrome,
        screen,
        log,
    }
}

impl Peek {
    /// Shows an ordinary page in the tab in front.
    fn page(&mut self, url: &str) -> ItemId {
        let page = active_id(&self.screen);
        self.shell.handle(Command::OpenUrl {
            input: url.into(),
            new_tab: false,
        });
        commit_url(&mut self.shell, page, url);
        present_committed(&mut self.shell, page, url);
        page
    }

    fn ask(&mut self, from: ItemId, url: &str) {
        self.shell
            .handle(Command::Engine(EngineEvent::LinkPeekRequested {
                id: from,
                url: url.into(),
                in_place: false,
            }));
    }

    /// The preview the chrome shows now.
    fn view(&self) -> Option<zephium_ipc::PeekView> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find_map(|projection| match projection {
                Projection::Peek(view) => Some(view.clone()),
                _ => None,
            })
            .flatten()
    }

    fn previewed(&self) -> (WindowId, ItemId) {
        let view = self.view().expect("a preview");
        let tab = view.mini.tab.expect("its page");
        (view.mini.window, ItemId::parse(&tab.id).unwrap())
    }

    fn act(&mut self, action: crate::MiniAction) -> OperationDisposition {
        let window = self.view().expect("a preview").mini.window;
        self.shell
            .handle_operation(Command::Mini { window, action })
    }

    fn tabs(&self) -> usize {
        last(&self.screen).tabs.len()
    }

    fn closed(&self, page: ItemId) -> bool {
        self.engine
            .calls()
            .iter()
            .any(|call| call == &format!("close {page}"))
    }
}

/// Taken, whether or not native work is still on its way.
fn done(result: &OperationDisposition) -> bool {
    matches!(
        result.outcome,
        OperationOutcome::Applied | OperationOutcome::Deferred
    )
}

#[test]
fn a_link_opens_over_its_tab_and_is_verified_by_the_main_chrome() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    let tabs = peek.tabs();

    peek.ask(opener, "https://two.example/");

    let (window, page) = peek.previewed();
    assert_eq!(peek.tabs(), tabs, "no tab was added");
    assert_eq!(active_id(&peek.screen), opener);
    let calls = peek.engine.calls();
    let floated = calls
        .iter()
        .position(|call| call == &format!("float@{window}"))
        .expect("given its place");
    let laid_out = calls
        .iter()
        .position(|call| call == &format!("layout@{window} {page}"))
        .expect("laid out");
    assert!(floated < laid_out);

    commit_url(&mut peek.shell, page, "https://two.example/");
    present_committed(&mut peek.shell, page, "https://two.example/");
    assert_eq!(peek.chrome.0.lock().unwrap().as_slice(), [page]);
    let layout = peek.view().unwrap().layout.expect("shown");
    assert!(layout.page.width < layout.area.width && layout.page.height < layout.area.height);
}

#[test]
fn a_preview_shares_the_storage_of_the_space_it_was_opened_from() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    peek.ask(opener, "https://two.example/");
    let (_, page) = peek.previewed();
    assert_eq!(
        peek.shell.storage_profile_of_item(page),
        peek.shell.storage_profile_of_item(opener)
    );
    assert_eq!(
        peek.shell.partition_of(page),
        peek.shell.partition_of(opener)
    );
}

#[test]
fn there_is_one_preview_and_its_own_links_stay_in_it() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    peek.ask(opener, "https://two.example/");
    let (window, page) = peek.previewed();
    let tabs = peek.tabs();

    // Both a new window and another preview asked for inside go on in it.
    peek.shell
        .handle(Command::Engine(EngineEvent::NewWindowRequested {
            id: page,
            url: "https://three.example/".into(),
        }));
    peek.ask(page, "https://four.example/");
    assert_eq!(peek.previewed(), (window, page));
    assert_eq!(peek.tabs(), tabs);
    let calls = peek.engine.calls();
    for host in ["three", "four"] {
        assert!(
            calls
                .iter()
                .any(|call| call.contains(&page.to_string()) && call.contains(host)),
            "{host}"
        );
    }

    // One asked for from the tab beneath takes its place, and it is gone.
    peek.ask(opener, "https://five.example/");
    let (next, other) = peek.previewed();
    assert!(next != window && other != page);
    assert!(peek.closed(page));
    assert_eq!(peek.shell.mini.windows.len(), 1);
}

#[test]
fn closing_ends_the_page_and_gives_the_tab_the_keyboard_back() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    peek.ask(opener, "https://two.example/");
    let (window, page) = peek.previewed();

    let result = peek.act(crate::MiniAction::Close);

    assert!(done(&result));
    assert!(peek.view().is_none());
    assert!(peek.closed(page));
    assert!(peek.shell.items.tab(page).is_none());
    assert!(peek.shell.mini.windows.is_empty());
    let calls = peek.engine.calls();
    assert!(calls.contains(&format!("release@{window}")));
    assert_eq!(
        calls.iter().rfind(|call| call.starts_with("focus ")),
        Some(&format!("focus {opener}"))
    );
}

#[test]
fn a_preview_ends_with_the_tab_it_lies_over() {
    for leave in [
        Command::Run("tab.new".into()),
        Command::ShowBrowserPage(Some(crate::BrowserPage::Settings)),
        Command::Run("window.newPrivate".into()),
        Command::Run("tab.close".into()),
    ] {
        let mut peek = peek();
        let opener = peek.page("https://one.example/");
        peek.ask(opener, "https://two.example/");
        let (_, page) = peek.previewed();
        let what = format!("{leave:?}");
        peek.shell.handle(leave);
        assert!(peek.view().is_none(), "{what}");
        assert!(peek.closed(page), "{what}");
    }
}

#[test]
fn keeping_a_preview_makes_its_live_page_a_tab_beside_the_one_beneath() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    peek.ask(opener, "https://two.example/");
    let (_, page) = peek.previewed();
    commit_url(&mut peek.shell, page, "https://two.example/");
    present_committed(&mut peek.shell, page, "https://two.example/");
    let space = peek.shell.windows.focused().unwrap().space;

    let result = peek.act(crate::MiniAction::OpenInMain);

    assert!(done(&result));
    assert!(peek.view().is_none());
    assert_eq!(active_id(&peek.screen), page);
    assert_eq!(
        peek.shell.items.get(page).map(|item| item.placement),
        Some(Placement::Space {
            space,
            section: SpaceSection::Today
        })
    );
    assert!(!peek.closed(page), "the page goes on");
    let created = format!("create {page} ");
    let calls = peek.engine.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.starts_with(&created))
            .count(),
        1
    );
}

#[test]
fn a_preview_can_be_kept_beside_the_tab_in_a_split() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    peek.ask(opener, "https://two.example/");
    let (_, page) = peek.previewed();

    let result = peek.act(crate::MiniAction::OpenInSplit);

    assert!(done(&result));
    assert!(peek.view().is_none());
    let mut panes = peek.engine.last_layout();
    panes.sort();
    let mut wanted = vec![opener.to_string(), page.to_string()];
    wanted.sort();
    assert_eq!(panes, wanted);
}

#[test]
fn a_private_preview_never_leaves_the_private_window() {
    let mut peek = peek();
    peek.page("https://one.example/");
    let regular = peek.shell.windows.focused().unwrap().profile;
    peek.shell.handle(Command::Run("window.newPrivate".into()));
    let opener = peek.page("https://secret.example/");
    let (private, space) = {
        let main = peek.shell.windows.focused().unwrap();
        (main.profile, main.space)
    };
    assert_ne!(private, regular);

    peek.ask(opener, "https://two.example/");
    let (_, page) = peek.previewed();
    assert_eq!(peek.shell.profile_of_item(page), Some(private));
    assert!(matches!(
        peek.shell.partition_of(page),
        Partition::Ephemeral(_)
    ));
    assert_eq!(
        peek.shell.partition_of(page),
        peek.shell.partition_of(opener)
    );

    // Kept, it is a private tab, and the window stays private.
    peek.act(crate::MiniAction::OpenInMain);
    assert!(peek.shell.private_shown());
    assert_eq!(
        peek.shell.items.get(page).map(|item| item.placement),
        Some(Placement::Space {
            space,
            section: SpaceSection::Today
        })
    );

    // Leaving the private tabs ends a preview over one of them.
    peek.ask(page, "https://three.example/");
    let (_, over) = peek.previewed();
    peek.shell.handle(Command::Run("window.showRegular".into()));
    assert!(peek.view().is_none());
    assert!(peek.closed(over));
}

#[test]
fn only_a_shown_page_opens_a_preview_and_only_of_a_web_page() {
    let mut peek = peek();
    let behind = peek.page("https://one.example/");
    peek.shell.handle(Command::Run("tab.new".into()));
    let front = peek.page("https://two.example/");
    assert_ne!(front, behind);

    peek.ask(behind, "https://three.example/");
    assert!(peek.view().is_none());
    peek.ask(front, "file:///C:/Windows/win.ini");
    assert!(peek.view().is_none());
    assert!(!peek
        .engine
        .calls()
        .iter()
        .any(|call| call.contains("win.ini")));
}

#[test]
fn while_open_the_preview_is_the_page_in_front() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    let before = peek.shell.window_context().unwrap();
    assert_eq!((before.tab, before.beneath), (Some(opener), None));

    peek.ask(opener, "https://two.example/");
    let (_, page) = peek.previewed();
    commit_url(&mut peek.shell, page, "https://two.example/");
    let context = peek.shell.window_context().unwrap();
    assert_eq!((context.tab, context.beneath), (Some(page), Some(opener)));
    assert_eq!(context.page.unwrap().url, "https://two.example/");
}

#[test]
fn a_preview_fills_the_pages_area_and_floats_again() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    peek.ask(opener, "https://two.example/");
    let floating = peek.view().unwrap();
    assert!(!floating.expanded);

    assert!(done(&peek.act(crate::MiniAction::Resize)));
    let full = peek.view().unwrap();
    let layout = full.layout.expect("shown");
    assert!(full.expanded);
    assert_eq!(layout.card, layout.area);
    assert_eq!(layout.page.width, layout.area.width);
    // Its bar is never under the page.
    assert_eq!(
        layout.page.y,
        layout.area.y + zephium_core::layout::PEEK_BAR_HEIGHT
    );

    // The window's size carries through, whichever way it is shown.
    peek.shell
        .handle(Command::SetWindowSize(Size::new(900.0, 700.0)));
    let smaller = peek.view().unwrap();
    assert!(smaller.expanded);
    assert!(smaller.layout.unwrap().page.width < layout.page.width);

    assert!(done(&peek.act(crate::MiniAction::Resize)));
    let back = peek.view().unwrap();
    assert!(!back.expanded);
    let back = back.layout.unwrap();
    assert!(back.page.y > back.card.y && back.card.y > back.area.y);
    assert!(done(&peek.act(crate::MiniAction::Close)));
    assert!(peek.view().is_none());
}

#[test]
fn a_link_no_preview_can_show_goes_where_the_page_meant_it_to() {
    let mut peek = peek();
    let page = peek.page("https://one.example/");
    peek.engine
        .hosts_mini_windows
        .store(false, std::sync::atomic::Ordering::Release);
    let tabs = peek.tabs();
    peek.shell
        .handle(Command::Engine(EngineEvent::LinkPeekRequested {
            id: page,
            url: "https://two.example/".into(),
            in_place: true,
        }));
    assert_eq!(peek.tabs(), tabs, "the same tab goes there");
    assert!(peek
        .engine
        .calls()
        .iter()
        .any(|call| call.contains(&page.to_string()) && call.contains("https://two.example/")));
    peek.ask(page, "https://three.example/");
    assert_eq!(peek.tabs(), tabs + 1);
}
