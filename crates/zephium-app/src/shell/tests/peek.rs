use super::*;

type Log = Arc<Mutex<Vec<Projection>>>;

/// What the engine had been asked by the time the chrome heard of the
/// preview: the calls so far, and where the last layout put its pages.
struct Told {
    view: Option<zephium_ipc::PeekView>,
    calls: Vec<String>,
    region: Option<Rect>,
}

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
    told: Arc<Mutex<Vec<Told>>>,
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
    let told = Arc::new(Mutex::new(Vec::new()));
    let (sink, record) = (screen.clone(), log.clone());
    let (asked, hear) = (engine.clone(), told.clone());
    let mut shell = Shell::new_with_failure(
        engine.clone(),
        Arc::new(FakeStore::default()),
        Arc::new(ImmediateAllowAllCompiler),
        Box::new(|_| {}),
        chrome.clone(),
        Box::new(move |projection| {
            record.lock().unwrap().push(projection.clone());
            if let Projection::Peek(view) = &projection {
                hear.lock().unwrap().push(Told {
                    view: view.clone(),
                    calls: asked.calls(),
                    region: asked
                        .layout_regions
                        .lock()
                        .unwrap()
                        .last()
                        .copied()
                        .flatten(),
                });
            }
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
        told,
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
fn the_engine_ends_the_page_before_the_chrome_hears_of_it() {
    for end in [
        None,
        Some(Command::Run("tab.new".into())),
        Some(Command::Run("tab.close".into())),
        Some(Command::Run("window.newPrivate".into())),
        Some(Command::ShowBrowserPage(Some(crate::BrowserPage::Settings))),
    ] {
        let what = format!("{end:?}");
        let mut peek = peek();
        let opener = peek.page("https://one.example/");
        peek.ask(opener, "https://two.example/");
        let (window, page) = peek.previewed();
        match end {
            Some(command) => peek.shell.handle(command),
            None => assert!(done(&peek.act(crate::MiniAction::Close))),
        }
        let told = peek.told.lock().unwrap();
        let ended = told
            .iter()
            .filter(|told| told.view.is_none())
            .collect::<Vec<_>>();
        assert_eq!(ended.len(), 1, "{what}");
        let at = |call: String| ended[0].calls.iter().position(|made| *made == call);
        let closed = at(format!("close {page}")).expect(&what);
        let released = at(format!("release@{window}")).expect(&what);
        assert!(closed < released, "{what}");
    }
}

#[test]
fn a_preview_closed_and_asked_for_again_at_once_is_one_live_preview() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    let mut gone = Vec::new();
    for round in 0..3 {
        peek.ask(opener, "https://two.example/");
        let (window, page) = peek.previewed();
        assert_eq!(peek.shell.mini.windows.len(), 1, "{round}");
        assert_eq!(peek.shell.mini.windows.keys().next(), Some(&window));
        assert!(!peek.closed(page) && peek.shell.items.tab(page).is_some());
        gone.push((window, page));
        if round < 2 {
            assert!(done(&peek.act(crate::MiniAction::Close)));
        }
    }
    let (open, _) = gone.pop().unwrap();
    // A late word of the first page changes nothing of the one open.
    let (_, first) = gone[0];
    commit_url(&mut peek.shell, first, "https://two.example/");
    assert_eq!(peek.previewed().0, open);
    let calls = peek.engine.calls();
    for (window, page) in gone {
        assert!(window != open && peek.closed(page));
        assert!(peek.shell.items.tab(page).is_none());
        assert!(peek.shell.windows.get(window).is_none());
        // Nothing is laid out in a window once it was released.
        let released = calls
            .iter()
            .position(|call| *call == format!("release@{window}"))
            .expect("released");
        assert!(!calls[released..]
            .iter()
            .any(|call| call.starts_with(&format!("layout@{window} "))));
    }
    assert!(!calls.contains(&format!("release@{open}")));
}

#[test]
fn the_chrome_hears_of_a_place_once_the_page_was_sent_there() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    peek.ask(opener, "https://two.example/");
    peek.told.lock().unwrap().clear();
    let to = |peek: &mut Peek, wanted: &str| {
        let told = std::mem::take(&mut *peek.told.lock().unwrap());
        let view = told
            .iter()
            .find_map(|told| Some((told.view.as_ref()?, told.region)))
            .expect(wanted);
        let page = view.0.layout.as_ref().map(|layout| {
            let page = &layout.page;
            Rect::new(page.x, page.y, page.width, page.height)
        });
        assert_eq!(view.1, page, "{wanted}");
        page
    };
    peek.place([20, 30, 500, 400], false);
    assert!(to(&mut peek, "put somewhere").is_some());
    assert!(done(&peek.act(crate::MiniAction::Resize)));
    assert!(to(&mut peek, "filled").is_some());
    peek.shell
        .handle(Command::SetWindowSize(Size::new(900.0, 700.0)));
    assert!(to(&mut peek, "in a smaller window").is_some());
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
fn a_chrome_loaded_anew_finds_the_previewed_page_as_a_tab() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    peek.ask(opener, "https://two.example/");
    let (_, page) = peek.previewed();
    let tabs = peek.tabs();

    peek.shell.handle(Command::Bootstrap);

    assert!(peek.view().is_none());
    assert!(peek.shell.mini.windows.is_empty());
    assert!(!peek.closed(page), "nothing of it is lost");
    assert_eq!(active_id(&peek.screen), opener);
    assert_eq!(peek.tabs(), tabs + 1);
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

    // One in its place, straight after, is no less private.
    let made = |peek: &Peek, page: ItemId| {
        let calls = peek.engine.calls();
        let created = format!("create {page} ");
        calls
            .iter()
            .filter(|call| call.starts_with(&created))
            .all(|call| call.ends_with("[ephemeral]"))
            && calls.iter().any(|call| call.starts_with(&created))
    };
    assert!(made(&peek, page));
    peek.act(crate::MiniAction::Close);
    peek.ask(opener, "https://two.example/");
    let (_, page) = peek.previewed();
    assert!(made(&peek, page));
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

impl Peek {
    fn set(&mut self, key: &str, value: &str) {
        let taken = self.shell.handle_operation(Command::SetAppSetting {
            key: key.into(),
            value: value.into(),
        });
        assert!(done(&taken), "{key}={value}");
    }

    /// Page `from` opened a window; whether the shell took it in, and it.
    fn window_opened(&mut self, from: ItemId, signs_in: bool, foreground: bool) -> (ItemId, bool) {
        let child = ItemId::generate();
        let (send, receive) = std::sync::mpsc::channel();
        self.shell
            .handle(Command::Engine(EngineEvent::NativeTabOpened {
                id: from,
                child,
                foreground,
                signs_in,
                adoption: zephium_core::ports::engine::NativeTabAdoption::new(move |taken| {
                    let _ = send.send(taken);
                }),
            }));
        (child, receive.recv().unwrap())
    }

    fn place(&mut self, at: [i32; 4], settled: bool) -> zephium_ipc::PeekLayoutView {
        let [x, y, width, height] = at;
        let frame = zephium_core::layout::PeekFrame::new(x, y, width, height).unwrap();
        assert!(done(&self.act(crate::MiniAction::Place { frame, settled })));
        self.view().unwrap().layout.expect("shown")
    }
}

/// The card from the corner of the pages it lies over.
fn card(layout: &zephium_ipc::PeekLayoutView) -> [i32; 4] {
    [
        layout.card.x - layout.area.x,
        layout.card.y - layout.area.y,
        layout.card.width,
        layout.card.height,
    ]
    .map(|side| side.round() as i32)
}

#[test]
fn signing_in_lies_over_the_page_and_goes_when_it_closes_itself() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    let tabs = peek.tabs();
    let calls = peek.engine.calls().len();

    let (child, taken) = peek.window_opened(opener, true, true);

    assert!(taken);
    let (window, page) = peek.previewed();
    assert_eq!(page, child);
    assert_eq!(peek.tabs(), tabs);
    assert_eq!(active_id(&peek.screen), opener);
    // The page the engine made is the one shown: never a new one, which its
    // opener would know nothing of, nor the address loaded again.
    let since = peek.engine.calls().split_off(calls);
    assert!(!since
        .iter()
        .any(|call| call.starts_with("create ") || call.starts_with("navigate ")));
    assert!(since
        .iter()
        .any(|call| call == &format!("layout@{window} {child}")));

    peek.shell
        .handle(Command::Engine(EngineEvent::NativeTabCloseRequested {
            id: child,
        }));
    assert!(peek.view().is_none());
    assert!(peek.closed(child));
    assert_eq!(active_id(&peek.screen), opener);
    assert_eq!(peek.tabs(), tabs);
}

#[test]
fn a_sign_in_under_way_waits_as_a_tab_while_another_is_looked_at() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    let (child, _) = peek.window_opened(opener, true, true);
    let tabs = peek.tabs();

    peek.shell.handle(Command::Run("tab.new".into()));

    assert!(peek.view().is_none());
    assert!(!peek.closed(child));
    assert!(peek.shell.mini.windows.is_empty());
    assert!(matches!(
        peek.shell.items.get(child).map(|item| item.placement),
        Some(Placement::Space { .. })
    ));
    assert_ne!(active_id(&peek.screen), child);
    assert_eq!(peek.tabs(), tabs + 2);
    // Done, it still goes by itself.
    peek.shell
        .handle(Command::Engine(EngineEvent::NativeTabCloseRequested {
            id: child,
        }));
    assert!(peek.closed(child));
}

#[test]
fn links_of_a_sign_in_do_not_lead_it_away() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    let (child, _) = peek.window_opened(opener, true, true);
    let tabs = peek.tabs();
    peek.shell
        .handle(Command::Engine(EngineEvent::NewWindowRequested {
            id: child,
            url: "https://help.example/".into(),
        }));
    assert_eq!(peek.previewed().1, child);
    assert_eq!(peek.tabs(), tabs + 1);
    assert!(!peek
        .engine
        .calls()
        .iter()
        .any(|call| call.contains(&child.to_string()) && call.contains("help.example")));
}

#[test]
fn other_windows_and_unwanted_sign_ins_are_tabs_as_before() {
    for (key, value) in [("peek.logins", "false"), ("peek.trigger", "off")] {
        let mut peek = peek();
        let opener = peek.page("https://one.example/");
        let tabs = peek.tabs();
        for (signs_in, foreground) in [(false, true), (true, false)] {
            assert!(peek.window_opened(opener, signs_in, foreground).1);
            assert!(peek.view().is_none());
        }
        peek.set(key, value);
        assert!(peek.window_opened(opener, true, true).1);
        assert!(peek.view().is_none());
        assert_eq!(peek.tabs(), tabs + 3);
    }
}

#[test]
fn a_private_sign_in_stays_private_wherever_it_waits() {
    let mut peek = peek();
    peek.shell.handle(Command::Run("window.newPrivate".into()));
    let opener = peek.page("https://one.example/");
    let private = peek.shell.profile_of_item(opener);
    let (child, taken) = peek.window_opened(opener, true, true);
    assert!(taken);
    assert_eq!(peek.previewed().1, child);
    assert_eq!(peek.shell.profile_of_item(child), private);
    peek.shell.handle(Command::Run("tab.new".into()));
    assert_eq!(peek.shell.profile_of_item(child), private);
    assert!(peek.shell.private_shown());
}

#[test]
fn a_preview_goes_where_it_is_put_and_never_out_of_reach() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    peek.ask(opener, "https://two.example/");
    let (window, _) = peek.previewed();

    assert_eq!(
        card(&peek.place([20, 30, 500, 400], false)),
        [20, 30, 500, 400]
    );
    let layout = peek.place([9000, 9000, 500, 400], false);
    assert_eq!(layout.card.x + 500.0, layout.area.x + layout.area.width);
    assert_eq!(layout.card.y + 400.0, layout.area.y + layout.area.height);
    let least = card(&peek.place([0, 0, 1, 1], false));
    assert_eq!(least, [0, 0, 360, 280]);
    let most = peek.place([0, 0, 9000, 9000], false);
    assert_eq!(most.card, most.area);

    // Filled and back, it has the very place it had.
    peek.place([20, 30, 500, 400], true);
    assert!(done(&peek.act(crate::MiniAction::Resize)));
    let full = peek.view().unwrap().layout.unwrap();
    assert_eq!(full.card, full.area);
    assert_eq!(full.floating.width, 500.0);
    assert!(done(&peek.act(crate::MiniAction::Resize)));
    let back = peek.view().unwrap().layout.unwrap();
    assert_eq!(card(&back), [20, 30, 500, 400]);
    assert_eq!(back.floating, back.card);

    // Taken hold of while filled, it floats.
    assert!(done(&peek.act(crate::MiniAction::Resize)));
    peek.place([40, 0, 500, 400], false);
    assert!(!peek.view().unwrap().expanded);
    assert_eq!(peek.previewed().0, window);
}

#[test]
fn the_next_preview_opens_where_the_last_was_left() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    peek.ask(opener, "https://two.example/");
    let first = card(&peek.view().unwrap().layout.unwrap());
    // On its way it is nowhere yet.
    peek.place([5, 6, 640, 480], false);
    assert_eq!(peek.shell.store.app_setting("peek.frame"), None);
    peek.place([20, 30, 500, 400], true);
    assert_eq!(
        peek.shell.store.app_setting("peek.frame").as_deref(),
        Some("20,30,500,400")
    );
    peek.ask(opener, "https://three.example/");
    let shown = |peek: &Peek| card(&peek.view().unwrap().layout.unwrap());
    assert_eq!(shown(&peek), [20, 30, 500, 400]);

    // A smaller window holds it whole.
    peek.shell
        .handle(Command::SetWindowSize(Size::new(700.0, 420.0)));
    let small = peek.view().unwrap().layout.unwrap();
    assert!(small.card.x + small.card.width <= small.area.x + small.area.width);
    assert!(small.card.y + small.card.height <= small.area.y + small.area.height);
    peek.shell
        .handle(Command::SetWindowSize(Size::new(1200.0, 800.0)));
    assert_eq!(shown(&peek), [20, 30, 500, 400]);

    // Put back, the open one goes to the middle at once.
    peek.set("peek.frame", "");
    assert_eq!(shown(&peek), first);

    // Not remembered, a place holds for the one that was put there.
    peek.set("peek.remember", "false");
    peek.place([20, 30, 500, 400], true);
    assert_eq!(shown(&peek), [20, 30, 500, 400]);
    peek.ask(opener, "https://four.example/");
    assert_eq!(shown(&peek), first);
}

#[test]
fn another_applications_link_is_previewed_only_when_asked_for() {
    let mut peek = peek();
    let opener = peek.page("https://one.example/");
    let tabs = peek.tabs();
    let open = |peek: &mut Peek, urls: &[&str]| {
        peek.shell.handle(Command::OpenExternal(
            urls.iter().map(ToString::to_string).collect(),
        ));
    };
    open(&mut peek, &["https://two.example/"]);
    assert!(peek.view().is_none());
    assert_eq!(peek.tabs(), tabs + 1);

    let effects = peek.shell.focus_tab(opener);
    peek.shell.commit(effects);
    peek.set("peek.external", "true");
    open(&mut peek, &["https://three.example/"]);
    assert!(peek.view().is_some());
    assert_eq!(peek.tabs(), tabs + 1);
    // Several at once, or a sign-in, are tabs.
    open(&mut peek, &["https://a.example/", "https://b.example/"]);
    assert_eq!(peek.tabs(), tabs + 3);
    open(&mut peek, &["https://accounts.google.com/x"]);
    assert_eq!(peek.tabs(), tabs + 4);
    assert!(peek.view().is_none());
}
