#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

//! The display's own beat, for native motion that is stepped by hand.
//!
//! A `SetTimer` tick comes 64 times a second at best, whatever the display
//! runs at, so a page moved by one visibly steps on a fast screen and drifts
//! against the chrome, which the compositor moves every frame. Here a worker
//! waits for the compositor instead and posts back to the UI thread, where all
//! the work is done. It sleeps on its channel while nothing moves.

use std::cell::RefCell;
use std::sync::mpsc::{channel, Sender, TryRecvError};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, PostMessageW, RegisterClassW, HWND_MESSAGE,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WNDCLASSW,
};

const FRAME: u32 = WM_APP + 1;
/// Frames closer together than any display shows them mean the compositor did
/// not wait, and asking it again at once would spin.
const SHORTEST_FRAME: Duration = Duration::from_millis(2);
const WITHOUT_COMPOSITOR: Duration = Duration::from_millis(10);

type Step = Box<dyn FnOnce()>;

struct Clock {
    window: HWND,
    ask: Sender<()>,
}

impl Drop for Clock {
    fn drop(&mut self) {
        // SAFETY: the clock lives in a thread-local, so this is the thread
        // that created the window. The worker ends with its channel; a frame
        // it still posts finds no window.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

thread_local! {
    static CLOCK: RefCell<Option<Clock>> = const { RefCell::new(None) };
    static DUE: RefCell<Vec<Step>> = const { RefCell::new(Vec::new()) };
}

/// Runs `step` on this thread once the display has shown its current frame.
/// False when there is no clock to be had; `step` is dropped unrun then.
pub(super) fn on_next_frame(step: impl FnOnce() + 'static) -> bool {
    let first = DUE.with(|due| {
        let mut due = due.borrow_mut();
        due.push(Box::new(step));
        due.len() == 1
    });
    // Whoever asked first has the frame on its way for all of them.
    if !first || ask() {
        return true;
    }
    DUE.with(|due| due.borrow_mut().clear());
    false
}

fn ask() -> bool {
    CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        if clock
            .as_ref()
            .is_some_and(|clock| clock.ask.send(()).is_ok())
        {
            return true;
        }
        *clock = start();
        clock
            .as_ref()
            .is_some_and(|clock| clock.ask.send(()).is_ok())
    })
}

fn start() -> Option<Clock> {
    // SAFETY: a message-only window owned by this thread, of a class that
    // lives as long as the process.
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class()?,
            None,
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(GetModuleHandleW(None).ok()?.into()),
            None,
        )
    }
    .ok()?;
    let (ask, asked) = channel::<()>();
    // From here on dropping the clock takes the window with it.
    let clock = Clock { window, ask };
    let target = window.0 as isize;
    std::thread::Builder::new()
        .name("stage-frames".into())
        .spawn(move || {
            let mut shown = Instant::now();
            while asked.recv().is_ok() {
                // SAFETY: waits for the compositor's next presented frame and
                // takes nothing.
                let waited = unsafe { DwmFlush() }.is_ok();
                if !waited || shown.elapsed() < SHORTEST_FRAME {
                    std::thread::sleep(WITHOUT_COMPOSITOR);
                }
                shown = Instant::now();
                // A frame lost to a full queue would leave the motion where it
                // is, so it is posted until it is taken or nobody waits.
                // SAFETY: posting takes the handle by value, and a window that
                // has gone refuses it.
                while unsafe {
                    PostMessageW(Some(HWND(target as *mut _)), FRAME, WPARAM(0), LPARAM(0))
                }
                .is_err()
                {
                    if asked.try_recv() == Err(TryRecvError::Disconnected) {
                        return;
                    }
                    std::thread::sleep(WITHOUT_COMPOSITOR);
                }
            }
        })
        .ok()?;
    Some(clock)
}

fn class() -> Option<PCWSTR> {
    const NAME: PCWSTR = w!("ZephiumStageFrames");
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    REGISTERED
        .get_or_init(|| {
            // SAFETY: the name is static and the procedure has the exact ABI.
            unsafe {
                GetModuleHandleW(None).is_ok_and(|instance| {
                    RegisterClassW(&WNDCLASSW {
                        lpfnWndProc: Some(frame_proc),
                        hInstance: instance.into(),
                        lpszClassName: NAME,
                        ..Default::default()
                    }) != 0
                })
            }
        })
        .then_some(NAME)
}

unsafe extern "system" fn frame_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == FRAME {
        // Taken out first: a step asks for the frame after this one, and may
        // pump messages while it works.
        let due = DUE.with(|due| std::mem::take(&mut *due.borrow_mut()));
        for step in due {
            step();
        }
        return LRESULT(0);
    }
    // SAFETY: forwards this window's own message unchanged.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::on_next_frame;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, MSG, PM_REMOVE};

    fn pump_until(done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "no frame came");
            let mut message = MSG::default();
            // SAFETY: dispatches this thread's own messages.
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    #[test]
    fn everything_due_runs_together_and_never_in_the_asking_turn() {
        let ran = Rc::new(Cell::new(0));
        for _ in 0..3 {
            let ran = ran.clone();
            assert!(on_next_frame(move || ran.set(ran.get() + 1)));
        }
        assert_eq!(ran.get(), 0);
        pump_until(|| ran.get() > 0);
        assert_eq!(ran.get(), 3);
    }

    #[test]
    fn a_step_can_ask_for_the_frame_after_its_own() {
        fn step(left: u32, ran: Rc<Cell<u32>>) {
            ran.set(ran.get() + 1);
            if left > 0 {
                assert!(on_next_frame(move || step(left - 1, ran)));
            }
        }
        let ran = Rc::new(Cell::new(0));
        let first = ran.clone();
        let started = Instant::now();
        assert!(on_next_frame(move || step(9, first)));
        pump_until(|| ran.get() == 10);
        // Ten frames take time: the clock waits, it does not spin.
        assert!(started.elapsed() >= Duration::from_millis(10));
    }
}
