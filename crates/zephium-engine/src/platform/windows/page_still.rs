#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

//! The page being left, held in sight until the next one has painted.
//!
//! A page's window is hidden the moment its next document commits, so that
//! document is never seen under the old address, and bare ground would show in
//! its place until the new one paints. A picture of the old page stands there
//! instead. It is taken as the navigation sets off, before anything of the new
//! document exists, so it can hold none of it. It is only that picture: it
//! takes the pointer, answers nothing, reveals nothing, and is gone after a
//! moment whatever becomes of the page.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateRectRgn, DeleteDC,
    DeleteObject, EndPaint, GetDC, GetWindowRgn, ReleaseDC, ScreenToClient, SelectObject,
    SetWindowRgn, UpdateWindow, HBITMAP, PAINTSTRUCT, RGN_ERROR, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetParent, GetWindow,
    GetWindowLongPtrW, GetWindowRect, IsWindowVisible, LoadCursorW, RegisterClassW,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_USERDATA, GW_HWNDPREV, HWND_TOP, IDC_ARROW,
    PW_RENDERFULLCONTENT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNA, WM_ERASEBKGND,
    WM_PAINT, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE,
};

use wry::WebViewExtWindows;

use super::{schedule_browser_timeout, ContentPolicyTimeout};

/// The longest an old page stands under the new address.
const LONGEST: Duration = Duration::from_millis(600);
/// Past this many pixels a picture costs more than the moment is worth.
const MOST_PIXELS: i64 = 4096 * 2304;

struct Still {
    bitmap: HBITMAP,
    size: (i32, i32),
    shown: Option<(HWND, ContentPolicyTimeout)>,
}

impl Drop for Still {
    fn drop(&mut self) {
        if let Some((window, _)) = self.shown.take() {
            // SAFETY: made on this thread by `show`, and destroyed once.
            let _ = unsafe { DestroyWindow(window) };
        }
        // SAFETY: owned here alone; the window that painted it has gone.
        let _ = unsafe { DeleteObject(self.bitmap.into()) };
    }
}

thread_local! {
    /// By the page's own window.
    static STILLS: RefCell<HashMap<isize, Still>> = RefCell::new(HashMap::new());
}

/// One view's hold on its own picture, for the callbacks made before the view
/// is. Until it is bound to a view there is nothing to picture.
#[derive(Clone, Default)]
pub(crate) struct PageStill(Rc<Cell<isize>>);

impl PageStill {
    pub(crate) fn bind(&self, view: &wry::WebView) {
        let mut container = HWND::default();
        // SAFETY: a live controller on its own thread, and an out pointer.
        if unsafe { view.controller().ParentWindow(&mut container) }.is_ok() {
            self.0.set(container.0 as isize);
        }
    }

    fn container(&self) -> HWND {
        HWND(self.0.get() as *mut _)
    }

    /// A navigation sets off from the page in sight.
    pub(crate) fn take(&self) {
        take(self.container());
    }

    /// Its document has committed, and the page's window is about to go.
    pub(crate) fn show(&self) {
        show(self.container());
    }

    /// It came to nothing.
    pub(crate) fn lift(&self) {
        lift(self.container());
    }
}

/// Pictures the page in `container`, if the person can see it.
fn take(container: HWND) {
    lift(container);
    if let Some(still) = picture(container) {
        STILLS.with(|stills| stills.borrow_mut().insert(container.0 as isize, still));
    }
}

/// Puts the picture where the page is, directly over it. The page's window is
/// about to be hidden, in this same turn.
fn show(container: HWND) {
    let key = container.0 as isize;
    let Some(mut still) = STILLS.with(|stills| stills.borrow_mut().remove(&key)) else {
        return;
    };
    let limit = schedule_browser_timeout(LONGEST, move || lift(HWND(key as *mut _)));
    let (Some(limit), Some(window)) = (limit, stand(container, &still)) else {
        return;
    };
    still.shown = Some((window, limit));
    STILLS.with(|stills| stills.borrow_mut().insert(key, still));
}

/// Takes the picture away, shown or not.
pub(crate) fn lift(container: HWND) {
    let still = STILLS
        .try_with(|stills| stills.borrow_mut().remove(&(container.0 as isize)))
        .ok()
        .flatten();
    // Destroying a window can come back here: nothing is borrowed by now.
    drop(still);
}

fn picture(container: HWND) -> Option<Still> {
    // SAFETY: plain reads of a window, and drawing objects made and let go
    // here; the bitmap alone outlives this and is owned by the result.
    unsafe {
        if !IsWindowVisible(container).as_bool() {
            return None;
        }
        let mut client = RECT::default();
        GetClientRect(container, &mut client).ok()?;
        let (width, height) = (client.right, client.bottom);
        if width <= 0 || height <= 0 || i64::from(width) * i64::from(height) > MOST_PIXELS {
            return None;
        }
        let screen = GetDC(None);
        let canvas = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        ReleaseDC(None, screen);
        let still = Still {
            bitmap,
            size: (width, height),
            shown: None,
        };
        let before = SelectObject(canvas, bitmap.into());
        let drawn = !bitmap.is_invalid()
            && PrintWindow(container, canvas, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool();
        SelectObject(canvas, before);
        let _ = DeleteDC(canvas);
        drawn.then_some(still)
    }
}

fn stand(container: HWND, still: &Still) -> Option<HWND> {
    // SAFETY: a child of the page's own parent, made on this thread, which
    // paints the bitmap it is told of for as long as `Still` holds both.
    unsafe {
        let parent = GetParent(container).ok()?;
        let mut frame = RECT::default();
        GetWindowRect(container, &mut frame).ok()?;
        // Moved or resized since: the picture would lie beside its page.
        if (frame.right - frame.left, frame.bottom - frame.top) != still.size
            || !IsWindowVisible(container).as_bool()
        {
            return None;
        }
        let mut corner = POINT {
            x: frame.left,
            y: frame.top,
        };
        ScreenToClient(parent, &mut corner).ok().ok()?;
        let window = CreateWindowExW(
            WS_EX_NOACTIVATE,
            class()?,
            None,
            WS_CHILD | WS_CLIPSIBLINGS,
            corner.x,
            corner.y,
            still.size.0,
            still.size.1,
            Some(parent),
            None,
            Some(GetModuleHandleW(None).ok()?.into()),
            None,
        )
        .ok()?;
        SetWindowLongPtrW(window, GWLP_USERDATA, still.bitmap.0 as isize);
        // The page's own rounded shape.
        let shape = CreateRectRgn(0, 0, 0, 0);
        if GetWindowRgn(container, shape) == RGN_ERROR
            || SetWindowRgn(window, Some(shape), false) == 0
        {
            let _ = DeleteObject(shape.into());
        }
        // Over its page, and under whatever lies over that.
        let above = GetWindow(container, GW_HWNDPREV).unwrap_or(HWND_TOP);
        if above != window {
            let _ = SetWindowPos(
                window,
                Some(above),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
        let _ = ShowWindow(window, SW_SHOWNA);
        // Painted now, before the page beneath it goes.
        let _ = UpdateWindow(window);
        Some(window)
    }
}

fn class() -> Option<PCWSTR> {
    const NAME: PCWSTR = w!("ZephiumPageStill");
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    REGISTERED
        .get_or_init(|| {
            // SAFETY: the name is static and the procedure has the exact ABI.
            unsafe {
                GetModuleHandleW(None).is_ok_and(|instance| {
                    RegisterClassW(&WNDCLASSW {
                        lpfnWndProc: Some(still_proc),
                        hInstance: instance.into(),
                        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                        lpszClassName: NAME,
                        ..Default::default()
                    }) != 0
                })
            }
        })
        .then_some(NAME)
}

unsafe extern "system" fn still_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: a paint begun and ended here, from the bitmap `stand` named.
        WM_PAINT => unsafe {
            let mut paint = PAINTSTRUCT::default();
            let target = BeginPaint(window, &mut paint);
            let bitmap = HBITMAP(GetWindowLongPtrW(window, GWLP_USERDATA) as *mut _);
            let source = CreateCompatibleDC(Some(target));
            let before = SelectObject(source, bitmap.into());
            let area = paint.rcPaint;
            let _ = BitBlt(
                target,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                Some(source),
                area.left,
                area.top,
                SRCCOPY,
            );
            SelectObject(source, before);
            let _ = DeleteDC(source);
            let _ = EndPaint(window, &paint);
            LRESULT(0)
        },
        // SAFETY: forwards this window's own message unchanged.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// The window a picture of `container` stands in, for tests.
#[cfg(test)]
pub(crate) fn standing(container: HWND) -> Option<HWND> {
    STILLS.with(|stills| {
        let stills = stills.borrow();
        let still = stills.get(&(container.0 as isize))?;
        still.shown.as_ref().map(|(window, _)| *window)
    })
}
