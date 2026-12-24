//! Link previews: a link opened over the tab it is on, to be read and closed,
//! or kept as a tab. A preview is a mini window's page laid out in the main
//! window, in the storage of the Space it was opened from, private ones
//! included. There is one at most, and it ends with whatever it lies over.

use super::*;
use zephium_core::layout::PeekLayout;

#[derive(Debug)]
pub(super) struct PeekOrigin {
    /// The tab it lies over.
    opener: ItemId,
    /// Where it lies now, as the chrome was told. None while something of the
    /// browser's own covers the pages.
    layout: std::cell::Cell<Option<PeekLayout>>,
    /// It fills the pages' area, its bar still above it.
    expanded: std::cell::Cell<bool>,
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

    fn begin_peek(&mut self, source: ItemId, url: &str) -> bool {
        let Some((profile, space, active)) = self
            .windows
            .focused()
            .map(|main| (main.profile, main.space, main.active))
        else {
            return false;
        };
        let web = url::Url::parse(url).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https") && navigation::is_allowed(&url)
        });
        // The page asked from must be one in front, in the Space it is in.
        let shown = self
            .visible_tree()
            .is_some_and(|tree| tree.contains(source));
        let Some(opener) = active.filter(|_| {
            web && shown
                && self.bootstrapped
                && self.engine.hosts_peek()
                && self.item_in_scope(source, profile, space)
                && !self.profile_deletion_quarantines(profile)
                && self.items.view_ids().len() < LIVE_VIEW_ABSOLUTE_LIMIT
        }) else {
            return false;
        };
        let Some(layout) = self.peek_layout(false) else {
            return false;
        };
        if let Some(open) = self.peek_window() {
            let _ = self.close_mini(open);
        }
        let page = ItemId::generate();
        if !self.items.insert_tab(page, Placement::Mini { profile }) {
            return false;
        }
        // The window names the Space, and so the storage, the page belongs to.
        let window = self.windows.create_unfocused(
            zephium_core::windows::WindowKind::Mini,
            profile,
            space,
            Size::new(layout.card.width, layout.card.height),
        );
        if let Some(own) = self.windows.get_mut(window) {
            own.active = Some(page);
        }
        let _ = self.engine.float_window(window);
        self.mini.windows.insert(
            window,
            super::mini::MiniWindow::preview(
                space,
                page,
                PeekOrigin {
                    opener,
                    layout: std::cell::Cell::new(Some(layout)),
                    expanded: std::cell::Cell::new(false),
                },
            ),
        );
        self.project_mini(window);
        let effects = self.items.navigate(page, url);
        self.commit(effects);
        true
    }

    /// Where a preview would lie now. None while the pages are covered, out
    /// of sight or too small.
    fn peek_layout(&self, expanded: bool) -> Option<PeekLayout> {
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
        layout::peek(area, expanded)
    }

    /// The same, told to the chrome when it changed.
    pub(super) fn settle_peek_layout(&self, peek: &PeekOrigin) -> Option<PeekLayout> {
        let layout = self.peek_layout(peek.expanded.get());
        if peek.layout.replace(layout) != layout {
            if let Some(window) = self.peek_window() {
                self.project_mini(window);
            }
        }
        layout
    }

    /// Fills the pages' area with the preview, or floats it again.
    pub(super) fn resize_peek(&mut self) -> OperationDisposition {
        let expanded = self
            .peek_window()
            .and_then(|window| self.mini.windows.get(&window)?.peek())
            .map(|peek| &peek.expanded);
        let Some(expanded) = expanded else {
            return operation_result(OperationOutcome::Rejected, OperationReason::InvalidScope);
        };
        expanded.set(!expanded.get());
        // Lays the page out anew and tells the chrome where.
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
        if !stays {
            let _ = self.close_mini(window);
        }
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
        let Some((window, id, space, opener)) = self.peek_window().and_then(|window| {
            let mini = self.mini.windows.get(&window)?;
            Some((window, mini.page, mini.space(), mini.peek()?.opener))
        }) else {
            return operation_result(OperationOutcome::Rejected, OperationReason::InvalidScope);
        };
        let placement = Placement::Space {
            space,
            section: SpaceSection::Today,
        };
        // A Space of another profile can never take it, nor can the one shown
        // be another: a private page stays private.
        let belongs = self.items.tab(id).is_some()
            && self.profile_of_item(id) == self.spaces.get(space).map(|known| known.profile)
            && self
                .windows
                .focused()
                .is_some_and(|main| main.space == space);
        if !belongs {
            return self.close_mini(window);
        }
        let siblings = self.items.roots(placement);
        let next = siblings
            .iter()
            .position(|sibling| *sibling == opener)
            .and_then(|index| siblings.get(index + 1))
            .copied();
        if !self.items.move_tab_to_root(id, placement, next) {
            return operation_result(OperationOutcome::Rejected, OperationReason::InvalidScope);
        }
        self.mini.windows.remove(&window);
        self.windows.remove(window);
        let _ = self.engine.release_window(window);
        (self.emit)(Projection::Peek(None));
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
