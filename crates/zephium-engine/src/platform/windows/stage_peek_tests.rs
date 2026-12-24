//! A link preview's page in the chrome's cut, on windows of the test's own.
//! Nothing here turns the message loop, so whatever holds after a call was
//! brought about in that very turn; only the page's slide, at the end, does.

use super::*;
use std::time::Duration;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::w;
use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::Graphics::Gdi::{CreateRectRgn, GetWindowRgn, PtInRegion, RGN_ERROR};
use windows::Win32::UI::WindowsAndMessaging::{GetWindow, GW_CHILD, GW_HWNDNEXT, WS_VISIBLE};
use windows_core::Ref;

/// What a page's controller is told, as it is told. What is heard is judged
/// after the call: a panic cannot leave a COM method.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Told {
    Shown(bool),
    Sized,
}

type Heard = Rc<RefCell<Option<Box<dyn Fn(Told)>>>>;

#[windows_core::implement(ICoreWebView2Controller)]
struct Controller(Heard);

impl Controller {
    fn tell(&self, told: Told) -> windows_core::Result<()> {
        if let Some(heard) = self.0.borrow().as_ref() {
            heard(told);
        }
        Ok(())
    }
}

macro_rules! unused {
    ($($name:ident($($arg:ty),*);)*) => {
        $(fn $name(&self, $(_: $arg),*) -> windows_core::Result<()> {
            Err(E_NOTIMPL.into())
        })*
    };
}

impl ICoreWebView2Controller_Impl for Controller_Impl {
    fn SetIsVisible(&self, visible: BOOL) -> windows_core::Result<()> {
        self.tell(Told::Shown(visible.as_bool()))
    }
    fn SetBounds(&self, _: &RECT) -> windows_core::Result<()> {
        self.tell(Told::Sized)
    }
    fn NotifyParentWindowPositionChanged(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn CoreWebView2(&self) -> windows_core::Result<ICoreWebView2> {
        Err(E_NOTIMPL.into())
    }
    unused! {
        IsVisible(*mut BOOL);
        Bounds(*mut RECT);
        ZoomFactor(*mut f64);
        SetZoomFactor(f64);
        add_ZoomFactorChanged(Ref<'_, ICoreWebView2ZoomFactorChangedEventHandler>, *mut i64);
        remove_ZoomFactorChanged(i64);
        SetBoundsAndZoomFactor(&RECT, f64);
        MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON);
        add_MoveFocusRequested(Ref<'_, ICoreWebView2MoveFocusRequestedEventHandler>, *mut i64);
        remove_MoveFocusRequested(i64);
        add_GotFocus(Ref<'_, ICoreWebView2FocusChangedEventHandler>, *mut i64);
        remove_GotFocus(i64);
        add_LostFocus(Ref<'_, ICoreWebView2FocusChangedEventHandler>, *mut i64);
        remove_LostFocus(i64);
        add_AcceleratorKeyPressed(
            Ref<'_, ICoreWebView2AcceleratorKeyPressedEventHandler>,
            *mut i64
        );
        remove_AcceleratorKeyPressed(i64);
        ParentWindow(*mut HWND);
        SetParentWindow(HWND);
        Close();
    }
}

impl Stage {
    /// The child of this stage's window that shows at a point, in logical
    /// pixels: the first in order whose own shape holds it.
    pub(crate) fn shown_at(&self, x: f64, y: f64) -> Option<HWND> {
        let parent = self.parent_window()?;
        let scale = scale_of(parent);
        let (x, y) = ((x * scale) as i32, (y * scale) as i32);
        // SAFETY: plain reads of a live window's children, and a region made
        // and deleted here.
        unsafe {
            let mut child = GetWindow(parent, GW_CHILD).ok();
            while let Some(window) = child {
                if let Some((left, top, width, height)) =
                    super::super::sidebar_card::shown_rect(parent, window)
                {
                    let (x, y) = (x - left, y - top);
                    let region = CreateRectRgn(0, 0, 0, 0);
                    let whole = GetWindowRgn(window, region) == RGN_ERROR;
                    let held = whole || PtInRegion(region, x, y).as_bool();
                    let _ = DeleteObject(region.into());
                    if held && (0..width).contains(&x) && (0..height).contains(&y) {
                        return Some(window);
                    }
                }
                child = GetWindow(window, GW_HWNDNEXT).ok();
            }
        }
        None
    }
}

const AREA: Rect = Rect {
    x: 100.0,
    y: 40.0,
    width: 440.0,
    height: 300.0,
};
const INNER: Rect = Rect {
    x: 160.0,
    y: 90.0,
    width: 320.0,
    height: 200.0,
};
/// In the ground beside the preview, and in the preview's middle.
const BESIDE: (f64, f64) = (120.0, 60.0);
const MIDDLE: (f64, f64) = (300.0, 180.0);

struct Window {
    owner: HWND,
    chrome: HWND,
    page: HWND,
    preview: HWND,
    heard: Heard,
    main: Stage,
    over: Stage,
    id: ItemId,
}

/// A window with its chrome and a shown page, and a preview that is ready.
fn window() -> Window {
    // SAFETY: off-screen windows of the test's own, never activated and
    // destroyed with the first of them.
    let create = |parent: Option<HWND>| unsafe {
        let window = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!(""),
            WS_VISIBLE | if parent.is_some() { WS_CHILD } else { WS_POPUP },
            if parent.is_some() { 0 } else { -10000 },
            if parent.is_some() { 0 } else { -10000 },
            1600,
            1000,
            parent,
            None,
            None,
            None,
        )
        .unwrap();
        // Page windows are made on top, as wry makes them.
        SetWindowPos(
            window,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )
        .unwrap();
        window
    };
    let owner = create(None);
    let chrome = create(Some(owner));
    let [page, preview] = [(); 2].map(|()| {
        let window = create(Some(owner));
        // SAFETY: as above.
        let _ = unsafe { ShowWindow(window, SW_HIDE) };
        window
    });
    let main = Stage::new(owner, 8.0, |_, _| panic!("no placement fails"));
    let over = Stage::new(owner, 8.0, |_, _| panic!("no placement fails"));
    over.float();
    let heard = Heard::default();
    attach(&main, page, Heard::default(), AREA);
    let id = attach(&over, preview, heard.clone(), INNER);
    Window {
        owner,
        chrome,
        page,
        preview,
        heard,
        main,
        over,
        id,
    }
}

fn attach(stage: &Stage, container: HWND, heard: Heard, region: Rect) -> ItemId {
    let id = ItemId::generate();
    {
        let mut state = stage.state.borrow_mut();
        state.views.insert(
            id,
            HostView {
                container,
                controller: Controller(heard).into(),
                serial: 1,
                applied: Cell::new(AppliedPlacement {
                    window_visible: Some(false),
                    controller_visible: Some(false),
                    ..AppliedPlacement::default()
                }),
                consecutive_failures: Cell::new(0),
                terminal_failure_reported: Cell::new(false),
                generation: Arc::new(AtomicBool::new(true)),
                presentation_permit: Arc::new(AtomicBool::new(true)),
            },
        );
        state.ready.insert(id);
    }
    place(stage, id, region);
    id
}

fn place(stage: &Stage, id: ItemId, region: Rect) {
    assert!(stage.apply(Some(region), Some(Pane::Leaf(id)), &[id], None));
    sync(&stage.state);
}

impl Window {
    fn cut(&self, key: &str, rects: &[(Rect, f64)]) {
        let cuts = rects
            .iter()
            .map(|(rect, radius)| {
                IndicatorCut::new(rect.x, rect.y, rect.width, rect.height, *radius).unwrap()
            })
            .collect::<Vec<_>>();
        // The host tells every stage of the window.
        for stage in [&self.main, &self.over] {
            stage.set_airspace_cuts(key, cuts.clone());
        }
    }

    fn at(&self, (x, y): (f64, f64)) -> HWND {
        self.main.shown_at(x, y).expect("the chrome at least")
    }

    fn preview_is_shown(&self) -> bool {
        super::super::sidebar_card::shown_rect(self.owner, self.preview).is_some()
    }

    /// Puts a shape of the test's own on the chrome. It stays for as long as
    /// the chrome is not cut again.
    fn mark(&self) {
        // SAFETY: the system owns the region from here on.
        unsafe { SetWindowRgn(self.chrome, Some(CreateRectRgn(0, 0, 3, 3)), false) };
    }

    fn marked(&self) -> bool {
        // SAFETY: a region made and deleted here.
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            GetWindowRgn(self.chrome, region);
            let marked = PtInRegion(region, 1, 1).as_bool() && !PtInRegion(region, 5, 5).as_bool();
            let _ = DeleteObject(region.into());
            marked
        }
    }

    /// Hears what the preview's controller is told.
    fn listen(&self, heard: impl Fn(Told) + 'static) {
        *self.heard.borrow_mut() = Some(Box::new(heard));
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: the test's own window, with its children.
        let _ = unsafe { DestroyWindow(self.owner) };
    }
}

#[test]
fn a_preview_lies_over_its_ground_and_under_every_other_cut() {
    let window = window();
    assert_eq!(window.at(BESIDE), window.page);
    window.cut(GROUND_KEY, &[(AREA, 0.0)]);
    for point in [BESIDE, (300.0, 320.0), (130.0, 180.0), (20.0, 20.0)] {
        assert_eq!(window.at(point), window.chrome, "{point:?}");
    }
    assert_eq!(window.at(MIDDLE), window.preview);
    // Its corners are its own window's: the card shows past their curve.
    assert_eq!(window.at((160.5, 90.5)), window.chrome);
    assert_eq!(window.at((180.0, 90.5)), window.preview);

    // A menu over both, and then without the ground.
    let menu = Rect::new(280.0, 60.0, 60.0, 130.0);
    window.cut("popovers", &[(menu, 8.0)]);
    assert_eq!(window.at(MIDDLE), window.chrome);
    assert_eq!(window.at((400.0, 180.0)), window.preview);
    window.cut("popovers", &[]);
    assert_eq!(window.at(MIDDLE), window.preview);

    window.cut(COVER_KEY, &[(AREA, 0.0)]);
    for point in [MIDDLE, BESIDE, (160.5, 90.5)] {
        assert_eq!(window.at(point), window.chrome, "{point:?}");
    }
    window.cut(COVER_KEY, &[]);
    assert_eq!(window.at(MIDDLE), window.preview);
}

#[test]
fn a_cut_over_a_preview_counts_though_no_page_lies_beneath() {
    let window = window();
    window.cut(GROUND_KEY, &[(AREA, 0.0)]);
    // The page beneath is between two documents.
    let beneath = *window.main.state.borrow().views.keys().next().unwrap();
    assert!(window.main.set_pending(beneath));
    window.cut("popovers", &[(Rect::new(280.0, 160.0, 60.0, 60.0), 0.0)]);
    assert_eq!(window.at(MIDDLE), window.chrome);
    assert_eq!(window.at((400.0, 180.0)), window.preview);
    assert_eq!(window.at(BESIDE), window.chrome);
}

#[test]
fn the_hole_goes_wherever_the_previews_window_goes() {
    let window = window();
    window.cut(GROUND_KEY, &[(AREA, 0.0)]);
    let moved = Rect::new(320.0, 200.0, 200.0, 120.0);
    // Already before the page is told its new size, which may take a while.
    let stage = window.main.clone();
    let seen = Rc::new(Cell::new(None));
    let told = seen.clone();
    window.listen(move |what| {
        if what == Told::Sized {
            told.set(Some((
                stage.shown_at(180.0, 180.0),
                stage.shown_at(400.0, 300.0),
            )));
        }
    });
    place(&window.over, window.id, moved);
    let holds = (Some(window.chrome), Some(window.preview));
    assert_eq!(seen.get(), Some(holds));
    assert_eq!(window.at((180.0, 180.0)), window.chrome);
    assert_eq!(window.at((400.0, 300.0)), window.preview);
    // The pages beneath laid out anew leave it where it is.
    let beneath = *window.main.state.borrow().views.keys().next().unwrap();
    place(&window.main, beneath, AREA);
    assert_eq!(window.at((400.0, 300.0)), window.preview);
}

#[test]
fn the_hole_has_the_shape_the_window_was_cut_to() {
    let window = window();
    window.cut(GROUND_KEY, &[(AREA, 0.0)]);
    // It fills the pages' area, which the caption then slides it down in: it
    // is cut off at the area's end, after it was laid there whole.
    place(&window.over, window.id, AREA);
    let parent = window.owner.0 as isize;
    set_window_caption_offset(parent, 40.0, false);
    forget_window_caption_offset(parent);
    assert_eq!(window.at((300.0, 330.0)), window.preview);
    assert_eq!(window.at((300.0, 360.0)), window.chrome);
    assert_eq!(window.at((300.0, 50.0)), window.chrome);
}

#[test]
fn a_page_that_ends_takes_the_hole_with_it() {
    let window = window();
    window.cut(GROUND_KEY, &[(AREA, 0.0)]);
    assert_eq!(window.at(MIDDLE), window.preview);
    window.over.remove_view(window.id);
    // Its window is not destroyed yet, only gone from sight.
    assert!(super::super::sidebar_card::is_live(window.preview));
    assert!(!window.preview_is_shown());
    assert_eq!(window.at(MIDDLE), window.chrome);
    window.cut(GROUND_KEY, &[]);
    assert_eq!(window.at(MIDDLE), window.page);
}

#[test]
fn a_preview_put_away_leaves_no_hole_while_its_page_is_told() {
    for pending in [true, false] {
        let window = window();
        window.cut(GROUND_KEY, &[(AREA, 0.0)]);
        let stage = window.main.clone();
        let seen = Rc::new(Cell::new(None));
        let told = seen.clone();
        window.listen(move |what| {
            if what == Told::Shown(false) {
                told.set(stage.shown_at(MIDDLE.0, MIDDLE.1));
            }
        });
        if pending {
            // The next document, which is not there to be shown yet.
            assert!(window.over.set_pending(window.id));
        } else {
            assert!(window.over.apply(None, None, &[], None));
        }
        assert_eq!(seen.get(), Some(window.chrome));
        assert_eq!(window.at(MIDDLE), window.chrome);
    }
}

#[test]
fn a_preview_waits_hidden_for_its_ground_and_comes_up_beneath_the_chrome() {
    let window = window();
    // Ready and placed, and still not shown over the bare page.
    assert!(!window.preview_is_shown());
    assert_eq!(window.at(MIDDLE), window.page);
    {
        let state = window.over.state.borrow();
        assert!(state.dirty.is_empty() && state.visibility_uncertain.is_empty());
        assert_eq!(state.views[&window.id].consecutive_failures.get(), 0);
        assert!(state.layout_timer.is_none(), "nothing asks again by itself");
    }
    // Neither a pass of its own nor a cut of another kind brings it.
    place(&window.over, window.id, INNER);
    window.cut("popovers", &[(Rect::new(500.0, 300.0, 20.0, 20.0), 0.0)]);
    assert!(!window.preview_is_shown());

    let (owner, chrome) = (window.owner, window.chrome);
    let on_top = Rc::new(Cell::new(None));
    let told = on_top.clone();
    window.listen(move |what| {
        if what == Told::Shown(true) {
            told.set(Some(super::super::sidebar_card::is_on_top(owner, chrome)));
        }
    });
    window.cut(GROUND_KEY, &[(AREA, 0.0)]);
    assert_eq!(on_top.get(), Some(true), "as the page is shown");
    assert_eq!(window.at(MIDDLE), window.preview);
    // SAFETY: a plain read of the order of live windows.
    let next = unsafe { GetWindow(window.chrome, GW_HWNDNEXT) }.ok();
    assert_eq!(next, Some(window.preview));

    // Without its ground it does not stay either.
    window.cut(GROUND_KEY, &[]);
    assert!(!window.preview_is_shown());
    assert_eq!(window.at(MIDDLE), window.page);
    assert_eq!(window.at(BESIDE), window.page);
}

#[test]
fn a_page_built_anew_beneath_does_not_come_over_the_preview() {
    let window = window();
    window.cut(GROUND_KEY, &[(AREA, 0.0)]);
    // SAFETY: restacks the test's own window, as making one does.
    unsafe {
        SetWindowPos(
            window.page,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )
    }
    .unwrap();
    settle_card(&window.main.state);
    assert_eq!(window.at(MIDDLE), window.page);
    raise_previews(window.owner);
    sync(&window.over.state);
    assert_eq!(window.at(MIDDLE), window.preview);
}

#[test]
fn a_preview_is_not_held_back_where_its_ground_cannot_be_asked_for() {
    let window = window();
    assert!(!grounded(window.owner));
    {
        let _busy = window.main.state.borrow_mut();
        assert!(grounded(window.owner));
    }
    assert!(grounded(HWND(3_isize as *mut _)), "no stage beneath");
}

#[test]
fn an_unchanged_cut_is_left_alone() {
    let window = window();
    window.cut(GROUND_KEY, &[(AREA, 0.0)]);
    window.mark();
    // Laid out again where it lies, nothing is cut.
    place(&window.over, window.id, INNER);
    window.over.settle_pages_beneath();
    assert!(window.marked());
    // Moved, it is.
    place(
        &window.over,
        window.id,
        Rect::new(180.0, 90.0, 320.0, 200.0),
    );
    assert!(!window.marked());

    // Held under its cover, the preview moves and the cut stays.
    window.cut(COVER_KEY, &[(AREA, 0.0)]);
    window.mark();
    for x in [200.0, 210.0, 220.0] {
        place(&window.over, window.id, Rect::new(x, 90.0, 300.0, 200.0));
    }
    assert!(window.marked());
}

#[test]
fn a_cover_is_lifted_off_a_page_that_already_lies_where_it_was_asked_to() {
    let window = window();
    window.cut(GROUND_KEY, &[(AREA, 0.0)]);
    window.cut(COVER_KEY, &[(AREA, 0.0)]);
    // A move alone waits for the stage's timer, which has not come yet.
    let moved = Rect::new(320.0, 200.0, 200.0, 120.0);
    let only = [window.id];
    assert!(window
        .over
        .apply(Some(moved), Some(Pane::Leaf(window.id)), &only, None));
    window.cut(COVER_KEY, &[]);
    assert_eq!(window.at((400.0, 300.0)), window.preview);
    assert_eq!(window.at((180.0, 180.0)), window.chrome);
}

#[test]
fn a_page_slides_with_the_displays_frames_and_arrives() {
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, MSG, PM_REMOVE};
    let window = window();
    let left = || {
        // SAFETY: plain reads of live windows of the test's own.
        super::super::sidebar_card::shown_rect(window.owner, window.page)
            .expect("the page is shown")
            .0
    };
    let id = *window.main.state.borrow().visible.iter().next().unwrap();
    let start = left();
    let opened = Rect {
        x: AREA.x + 240.0,
        width: AREA.width - 240.0,
        ..AREA
    };
    window.main.hint_motion(StageMotion::Slide);
    assert!(window
        .main
        .apply(Some(opened), Some(Pane::Leaf(id)), &[id], None));
    {
        let state = window.main.state.borrow();
        assert!(state.slide.is_some() && state.frame_due);
        assert!(state.layout_timer.is_none(), "a timer is not the display");
    }
    let mut seen = vec![start];
    let deadline = Instant::now() + Duration::from_secs(5);
    while window.main.state.borrow().slide.is_some() || window.main.state.borrow().frame_due {
        assert!(Instant::now() < deadline, "the slide never ended");
        let mut message = MSG::default();
        // SAFETY: dispatches this thread's own messages.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
                if *seen.last().unwrap() != left() {
                    seen.push(left());
                }
            }
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    let end = (opened.x * scale_of(window.owner)).round() as i32;
    println!(
        "slide steps={} from={start} to={end} {seen:?}",
        seen.len() - 1
    );
    assert_eq!(left(), end);
    assert!(seen.is_sorted(), "the page never turns back: {seen:?}");
    // Even the slowest display shows this many frames on the way.
    assert!(seen.len() > 8, "too few steps: {seen:?}");
    assert!(!window.main.state.borrow().frame_due, "it rests at the end");
}
