//! Link previews: a link opened over the tab it is on, to be read and closed,
//! or kept as a tab. A preview is a mini window's page laid out in the main
//! window, in the storage of the Space it was opened from, private ones
//! included. There is one at most, and it ends with whatever it lies over.

use super::*;
use zephium_core::layout::{PeekFrame, PeekLayout};

/// The person's choices about previews that are not about which link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PeekPreferences {
    /// Links and pages may open in one without being asked to.
    automatic: bool,
    /// A window a page opens to sign the person in lies in one.
    logins: bool,
    /// So does a link another application hands over.
    external: bool,
    /// Where the person put one is where the next opens.
    remember: bool,
    frame: Option<PeekFrame>,
}

impl Default for PeekPreferences {
    fn default() -> Self {
        Self {
            automatic: true,
            logins: true,
            external: false,
            remember: true,
            frame: None,
        }
    }
}

impl PeekPreferences {
    pub(super) fn apply(&mut self, key: &str, value: &str) {
        match key {
            "peek.trigger" => {
                self.automatic = zephium_core::link_peek::LinkPeek::parse(Some(value)).automatic()
            }
            "peek.logins" => self.logins = value == "true",
            "peek.external" => self.external = value == "true",
            "peek.remember" => self.remember = value == "true",
            "peek.frame" => self.frame = PeekFrame::parse(value),
            _ => {}
        }
    }
}

/// Where a new preview would lie, and whose it would be.
struct PeekRoom {
    profile: ProfileId,
    space: SpaceId,
    opener: ItemId,
    frame: Option<PeekFrame>,
    layout: PeekLayout,
}

#[derive(Debug)]
pub(super) struct PeekOrigin {
    /// The tab it lies over.
    opener: ItemId,
    /// Where it lies now, as the chrome was told. None while something of the
    /// browser's own covers the pages.
    layout: std::cell::Cell<Option<PeekLayout>>,
    /// It fills the pages' area, its bar still above it.
    expanded: std::cell::Cell<bool>,
    /// Where the person put it; none lies in the middle.
    frame: std::cell::Cell<Option<PeekFrame>>,
}

impl PeekOrigin {
    pub(super) fn view(&self, mini: zephium_ipc::MiniView) -> zephium_ipc::PeekView {
        let rect = |rect: Rect| zephium_ipc::PeekRect {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        };
        zephium_ipc::PeekView {
            mini,
            expanded: self.expanded.get(),
            layout: self.layout.get().map(|layout| zephium_ipc::PeekLayoutView {
                area: rect(layout.area),
                card: rect(layout.card),
                page: rect(layout.page),
                floating: rect(layout::peek_card(layout.area, self.frame.get())),
            }),
        }
    }
}

impl Shell {
    pub(super) fn peek_window(&self) -> Option<WindowId> {
        self.mini
            .windows
            .iter()
            .find(|(_, mini)| mini.peek().is_some())
            .map(|(window, _)| *window)
    }

    /// The page a preview shows.
    pub(super) fn peek_page(&self) -> Option<ItemId> {
        let window = self.peek_window()?;
        self.mini.windows.get(&window).map(|mini| mini.page)
    }

    /// The preview showing page `id`, when it is one.
    pub(super) fn peek_showing(&self, id: ItemId) -> Option<WindowId> {
        self.mini_window_of(id)
            .filter(|window| self.peek_window() == Some(*window))
    }

    /// Opens a link of page `source` over it. Where no preview can be shown
    /// the link opens as the page would have had it: `in_place` of itself, or
    /// as any other new window does.
    pub(super) fn open_peek(&mut self, source: ItemId, url: &str, in_place: bool) {
        if let Some(window) = self.peek_showing(source) {
            let _ = self.navigate_mini(window, url);
            return;
        }
        if self.begin_peek(source, url) {
            return;
        }
        if in_place && self.items.tab(source).is_some() {
            let effects = self.items.navigate(source, url);
            self.commit(effects);
        } else {
            self.open_linked_tab(source, url);
        }
    }

    /// Opens one link another application handed over as a preview, over the
    /// regular page in front. False leaves it to open as such links do.
    pub(super) fn open_external_peek(&mut self, urls: &[String]) -> bool {
        let wanted = &self.tab_preferences.peek;
        let [url] = urls else {
            return false;
        };
        if !(wanted.automatic && wanted.external) || self.private_shown() {
            return false;
        }
        let active = self
            .windows
            .focused()
            .and_then(|main| main.active)
            .filter(|id| self.items.tab(*id).is_some_and(TabState::has_view));
        let (Some(active), Some(url)) = (active, navigation::external_target(url)) else {
            return false;
        };
        !zephium_core::link_peek::signs_in_or_pays(&url) && self.begin_peek(active, url.as_str())
    }

    fn begin_peek(&mut self, source: ItemId, url: &str) -> bool {
        let web = url::Url::parse(url).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https") && navigation::is_allowed(&url)
        });
        let Some(room) = self.peek_room(source).filter(|_| web) else {
            return false;
        };
        let page = ItemId::generate();
        let Some(window) = self.float_page(page, &room) else {
            return false;
        };
        self.project_mini(window);
        let effects = self.items.navigate(page, url);
        self.commit(effects);
        true
    }

    /// Shows the window page `source` opened to sign the person in as a
    /// preview over it. The engine built its page as that one's child, so the
    /// two stay in touch. False leaves the adoption to be answered elsewhere.
    pub(super) fn adopt_peek(
        &mut self,
        source: ItemId,
        child: ItemId,
        adoption: &zephium_core::ports::engine::NativeTabAdoption,
    ) -> bool {
        let wanted = &self.tab_preferences.peek;
        if !(wanted.automatic && wanted.logins)
            || self.mini_window_of(source).is_some()
            || self.items.get(child).is_some()
        {
            return false;
        }
        let Some(room) = self.peek_room(source) else {
            return false;
        };
        let Some(window) = self.float_page(child, &room) else {
            return false;
        };
        // Nothing is laid out until the engine has its answer.
        if let Some(mini) = self.mini.windows.get_mut(&window) {
            mini.attached = false;
        }
        if !self.items.adopt_native_view(child) {
            let _ = self.close_mini(window);
            return false;
        }
        self.record_view_creation(child);
        self.items.clear_blocked_popup(source);
        self.native_openers.insert(
            child,
            NativeOpener {
                source,
                activate_when_presentable: false,
                linked: true,
            },
        );
        self.project_tab(source);
        self.project_mini(window);
        self.commit(Vec::new());
        adoption.finish(true);
        if let Some(mini) = self.mini.windows.get_mut(&window) {
            mini.attached = true;
        }
        let _ = self.relayout();
        true
    }

    /// The room for a preview asked for by page `source`, which must be one
    /// in front, in the Space it is in.
    fn peek_room(&self, source: ItemId) -> Option<PeekRoom> {
        let (profile, space, opener) = self
            .windows
            .focused()
            .and_then(|main| Some((main.profile, main.space, main.active?)))?;
        let shown = self
            .visible_tree()
            .is_some_and(|tree| tree.contains(source));
        let allowed = shown
            && self.bootstrapped
            && self.engine.hosts_peek()
            && self.item_in_scope(source, profile, space)
            && !self.profile_deletion_quarantines(profile)
            && self.items.view_ids().len() < LIVE_VIEW_ABSOLUTE_LIMIT;
        let wanted = &self.tab_preferences.peek;
        let frame = wanted.frame.filter(|_| wanted.remember);
        let layout = self.peek_layout(false, frame).filter(|_| allowed)?;
        Some(PeekRoom {
            profile,
            space,
            opener,
            frame,
            layout,
        })
    }

    /// Gives `page` a preview of its own, in place of the one open.
    fn float_page(&mut self, page: ItemId, room: &PeekRoom) -> Option<WindowId> {
        if let Some(open) = self.peek_window() {
            let _ = self.close_mini(open);
        }
        let profile = room.profile;
        if !self.items.insert_tab(page, Placement::Mini { profile }) {
            return None;
        }
        // The window names the Space, and so the storage, the page belongs to.
        let window = self.windows.create_unfocused(
            zephium_core::windows::WindowKind::Mini,
            profile,
            room.space,
            Size::new(room.layout.card.width, room.layout.card.height),
        );
        if let Some(own) = self.windows.get_mut(window) {
            own.active = Some(page);
        }
        let _ = self.engine.float_window(window);
        self.mini.windows.insert(
            window,
            super::mini::MiniWindow::preview(
                room.space,
                page,
                PeekOrigin {
                    opener: room.opener,
                    layout: std::cell::Cell::new(Some(room.layout)),
                    expanded: std::cell::Cell::new(false),
                    frame: std::cell::Cell::new(room.frame),
                },
            ),
        );
        Some(window)
    }

    /// Where a preview would lie now. None while the pages are covered, out
    /// of sight or too small.
    fn peek_layout(&self, expanded: bool, frame: Option<PeekFrame>) -> Option<PeekLayout> {
        if !self.window_visible
            || self.page_permission_modal()
            || self.chrome_modal
            || self.active_browser_page().is_some()
            || self.focus_covers()
            || self.window_filling_fullscreen().is_some()
        {
            return None;
        }
        let main = self.windows.focused()?;
        let area = layout::compute(main.size, main.mode, main.metrics, true).content?;
        layout::peek(area, expanded, frame)
    }

    /// The same, told to the chrome when it changed.
    pub(super) fn settle_peek_layout(&self, peek: &PeekOrigin) -> Option<PeekLayout> {
        let layout = self.peek_layout(peek.expanded.get(), peek.frame.get());
        if peek.layout.replace(layout) != layout {
            if let Some(window) = self.peek_window() {
                self.project_mini(window);
            }
        }
        layout
    }

    fn open_peek_origin(&self) -> Option<&PeekOrigin> {
        self.mini.windows.get(&self.peek_window()?)?.peek()
    }

    /// Fills the pages' area with the preview, or floats it again.
    pub(super) fn resize_peek(&mut self) -> OperationDisposition {
        let Some(peek) = self.open_peek_origin() else {
            return operation_result(OperationOutcome::Rejected, OperationReason::InvalidScope);
        };
        peek.expanded.set(!peek.expanded.get());
        self.relaid_peek()
    }

    /// Floats the preview where the person holds it, and keeps the place for
    /// the next one once they let go.
    pub(super) fn place_peek(&mut self, frame: PeekFrame, settled: bool) -> OperationDisposition {
        let Some(peek) = self.open_peek_origin() else {
            return operation_result(OperationOutcome::Rejected, OperationReason::InvalidScope);
        };
        peek.expanded.set(false);
        peek.frame.set(Some(frame));
        if settled && self.tab_preferences.peek.remember {
            let _ = self.operation_set_app_setting("peek.frame".into(), frame.to_string());
        }
        self.relaid_peek()
    }

    /// Follows the kept place, as when the person puts it back in the middle.
    pub(super) fn reframe_peek(&mut self) {
        if let Some(peek) = self.open_peek_origin() {
            peek.frame.set(self.tab_preferences.peek.frame);
            let _ = self.relaid_peek();
        }
    }

    /// Lays the page out anew and tells the chrome where.
    fn relaid_peek(&self) -> OperationDisposition {
        let mut native = NativeWork::default();
        native.record(self.relayout());
        mutation_result(native)
    }

    /// Ends a preview whose tab is no longer the one in front: another tab,
    /// Space or browser page took its place, or the tab closed.
    pub(super) fn settle_peek(&mut self) {
        let Some(window) = self.peek_window() else {
            return;
        };
        let Some(mini) = self.mini.windows.get(&window) else {
            return;
        };
        let opener = mini.peek().map(|peek| peek.opener);
        let stays = self.windows.focused().is_some_and(|main| {
            main.space == mini.space() && main.active.is_some() && main.active == opener
        }) && self.active_browser_page().is_none()
            && opener.is_some_and(|opener| self.items.tab(opener).is_some());
        if stays {
            return;
        }
        // A sign-in under way is not lost to a look at another tab, where its
        // code may have been sent: it waits as a tab.
        let page = mini.page;
        let waits = self.native_openers.contains_key(&page)
            && opener.is_some_and(|opener| self.items.tab(opener).is_some());
        if !(waits && self.shelve_peek(window)) {
            let _ = self.close_mini(window);
        }
    }

    /// Turns the preview into a tab of its Space, next to the one it lay
    /// over, without showing it. False when it cannot be one.
    fn shelve_peek(&mut self, window: WindowId) -> bool {
        let Some((id, space, opener)) = self
            .mini
            .windows
            .get(&window)
            .and_then(|mini| Some((mini.page, mini.space(), mini.peek()?.opener)))
        else {
            return false;
        };
        // A Space of another profile can never take it: a private page stays
        // private.
        if self.items.tab(id).is_none()
            || self.profile_of_item(id) != self.spaces.get(space).map(|known| known.profile)
        {
            return false;
        }
        let placement = Placement::Space {
            space,
            section: SpaceSection::Today,
        };
        let siblings = self.items.roots(placement);
        let next = siblings
            .iter()
            .position(|sibling| *sibling == opener)
            .and_then(|index| siblings.get(index + 1))
            .copied();
        if !self.items.move_tab_to_root(id, placement, next) {
            return false;
        }
        self.mini.windows.remove(&window);
        self.windows.remove(window);
        let _ = self.engine.release_window(window);
        (self.emit)(Projection::Peek(None));
        true
    }

    /// The tab beneath has the keyboard back.
    pub(super) fn return_from_peek(&self, peek: &PeekOrigin) {
        let front = self
            .windows
            .focused()
            .is_some_and(|main| main.active == Some(peek.opener));
        if front && self.items.tab(peek.opener).is_some_and(TabState::has_view) {
            let _ = self.engine.focus_page(peek.opener);
        }
    }

    /// Keeps the previewed page: as a tab of the Space it was opened from,
    /// next to the tab beneath it, or beside that tab in a split. The page
    /// goes on as it is, without loading again.
    pub(super) fn promote_peek(&mut self, split: bool) -> OperationDisposition {
        let Some((window, id, space)) = self.peek_window().and_then(|window| {
            let mini = self.mini.windows.get(&window)?;
            Some((window, mini.page, mini.space()))
        }) else {
            return operation_result(OperationOutcome::Rejected, OperationReason::InvalidScope);
        };
        // The Space shown must be the one it was opened from.
        let belongs = self
            .windows
            .focused()
            .is_some_and(|main| main.space == space);
        if !belongs {
            return self.close_mini(window);
        }
        if !self.shelve_peek(window) {
            return operation_result(OperationOutcome::Rejected, OperationReason::InvalidScope);
        }
        if split {
            let effects = self.items.ensure_view(id);
            self.commit(effects);
            let done = self.operation_split(id, Axis::Row);
            if matches!(
                done.outcome,
                OperationOutcome::Applied | OperationOutcome::Deferred
            ) {
                return done;
            }
            // No room for another pane: it is shown as a tab instead.
        }
        let effects = self.focus_tab(id);
        mutation_result(self.commit(effects))
    }
}
