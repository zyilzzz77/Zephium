//! The Win32 side: a real system drag of one finished file.
//!
//! The shell makes the data object, as it does for a drag out of Explorer, so
//! every program that takes a file takes this one, with the file's own
//! picture under the pointer. The drag runs its own message loop on the UI
//! thread until the person lets go.

use std::path::Path;

use windows::core::{implement, BOOL, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HWND, S_OK,
};
use windows::Win32::System::Com::{
    IBindCtx, IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL,
};
use windows::Win32::System::Ole::{
    IDropSource, IDropSource_Impl, OleInitialize, OleUninitialize, CF_HDROP, DROPEFFECT,
    DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::{
    BHID_DataObject, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop, DROPFILES,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, KillTimer, SetTimer, SM_SWAPBUTTON,
};

use super::HandoffOutcome;

/// `CF_HDROP` holding one path: the header, then the path in UTF-16 with two
/// ending zeros, one for the name and one for the list.
pub(crate) fn drop_files(path: &Path) -> Option<Vec<u8>> {
    use std::os::windows::ffi::OsStrExt as _;
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if units.is_empty() || units.len() > 32_766 || units.contains(&0) {
        return None;
    }
    let header = std::mem::size_of::<DROPFILES>();
    let mut bytes = Vec::with_capacity(header + (units.len() + 2) * 2);
    // Where the names start, the point (none), not a non-client point, wide.
    for field in [u32::try_from(header).ok()?, 0, 0, 0, 1] {
        bytes.extend_from_slice(&field.to_le_bytes());
    }
    for unit in units.into_iter().chain([0, 0]) {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    Some(bytes)
}

fn file_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// The shell's own data object for a file, once it is known to carry it.
pub(super) fn data_object(path: &Path) -> Option<IDataObject> {
    let wide = crate::media::windows_shell_wide(path)?;
    // SAFETY: a live, zero-ended path; the interfaces are owned results, and
    // the format is only read during the call.
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>).ok()?;
        let data: IDataObject = item
            .BindToHandler(None::<&IBindCtx>, &BHID_DataObject)
            .ok()?;
        (data.QueryGetData(&file_format()) == S_OK).then_some(data)
    }
}

/// What a drag does next, from the keys held as it goes on.
pub(super) fn next_step(escape: bool, keys: MODIFIERKEYS_FLAGS, seen_held: bool) -> HRESULT {
    let held = keys.0 & MK_LBUTTON.0 != 0;
    if escape || (!held && !seen_held) {
        // Let go before the drag began: nothing is dropped on whatever
        // happens to lie under the pointer.
        DRAGDROP_S_CANCEL
    } else if held {
        S_OK
    } else {
        DRAGDROP_S_DROP
    }
}

#[implement(IDropSource)]
struct Source {
    seen_held: std::cell::Cell<bool>,
}

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        let step = next_step(escape.as_bool(), keys, self.seen_held.get());
        if keys.0 & MK_LBUTTON.0 != 0 {
            self.seen_held.set(true);
        }
        step
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Whether the main mouse button is down right now, on either hand.
fn pressed() -> bool {
    // SAFETY: plain reads of the input state.
    unsafe {
        let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        GetAsyncKeyState(i32::from(key.0)) < 0
    }
}

/// Drags the file until the person lets go. Runs on the UI thread, which
/// keeps answering messages meanwhile.
fn drag(window: HWND, path: &Path) -> HandoffOutcome {
    if !pressed() {
        return HandoffOutcome::Cancelled;
    }
    // SAFETY: balanced below, on this thread, once every interface is gone.
    if unsafe { OleInitialize(None) }.is_err() {
        return HandoffOutcome::Failed;
    }
    let outcome = match data_object(path) {
        None => HandoffOutcome::Failed,
        Some(data) => {
            let source: IDropSource = Source {
                seen_held: std::cell::Cell::new(false),
            }
            .into();
            // SAFETY: live interfaces of this apartment and a live window.
            match unsafe { SHDoDragDrop(Some(window), &data, &source, DROPEFFECT_COPY) } {
                Ok(effect) if effect != DROPEFFECT_NONE => HandoffOutcome::Dropped,
                Ok(_) => HandoffOutcome::Cancelled,
                Err(_) => HandoffOutcome::Failed,
            }
        }
    };
    // SAFETY: balances the successful call above.
    unsafe { OleUninitialize() };
    outcome
}

type Waiting = Box<dyn FnOnce()>;

thread_local! {
    static WAITING: std::cell::RefCell<Option<(usize, Waiting)>> =
        const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn begin(_: HWND, _: u32, timer: usize, _: u32) {
    // SAFETY: this thread's own timer, fired once.
    let _ = unsafe { KillTimer(None, timer) };
    let waiting = WAITING.with(|slot| {
        slot.try_borrow_mut()
            .ok()
            .and_then(|mut slot| slot.take_if(|(id, _)| *id == timer))
    });
    if let Some((_, run)) = waiting {
        run();
    }
}

/// Starts the drag from the UI thread's own message loop rather than from
/// inside the window library's event handler: the loop the drag runs then
/// still delivers every other window event. `done` hears the end once.
pub(super) fn start(
    window: HWND,
    path: std::path::PathBuf,
    done: impl FnOnce(HandoffOutcome) + 'static,
) {
    // SAFETY: a thread timer with a static callback, killed when it fires.
    let timer = unsafe { SetTimer(None, 0, 0, Some(begin)) };
    if timer == 0 {
        done(HandoffOutcome::Failed);
        return;
    }
    let run: Waiting = Box::new(move || done(drag(window, &path)));
    // One drag is admitted at a time, so the slot is free.
    WAITING.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some((timer, run));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_list_names_the_path_and_ends_twice() {
        let bytes = drop_files(Path::new("C:\\Unduhan\\lagu é.mp3")).unwrap();
        assert_eq!(bytes[..4], 20_u32.to_le_bytes());
        assert_eq!(bytes[4..16], [0; 12]);
        assert_eq!(bytes[16..20], 1_u32.to_le_bytes());
        let units: Vec<u16> = bytes[20..]
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect();
        assert_eq!(units[units.len() - 2..], [0, 0]);
        assert_eq!(
            String::from_utf16(&units[..units.len() - 2]).unwrap(),
            "C:\\Unduhan\\lagu é.mp3"
        );
        assert!(drop_files(Path::new("")).is_none());
        assert!(drop_files(Path::new("a\0b")).is_none());
    }

    #[test]
    fn a_drag_ends_by_letting_go_and_never_drops_unheld() {
        let held = MODIFIERKEYS_FLAGS(MK_LBUTTON.0);
        let none = MODIFIERKEYS_FLAGS(0);
        assert_eq!(next_step(false, held, false), S_OK);
        assert_eq!(next_step(false, none, true), DRAGDROP_S_DROP);
        assert_eq!(next_step(false, none, false), DRAGDROP_S_CANCEL);
        assert_eq!(next_step(true, held, true), DRAGDROP_S_CANCEL);
    }

    /// What another program is given is the file itself, by its real path.
    #[test]
    fn the_data_object_carries_the_file() {
        use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("foto liburan ü.png");
        std::fs::write(&file, b"png").unwrap();
        // SAFETY: balanced on this thread; the medium is only read here.
        unsafe {
            OleInitialize(None).unwrap();
            let data = data_object(&file).unwrap();
            let mut medium = data.GetData(&file_format()).unwrap();
            let drop = HDROP(medium.u.hGlobal.0);
            assert_eq!(DragQueryFileW(drop, u32::MAX, None), 1);
            let mut name = [0; 1024];
            let length = DragQueryFileW(drop, 0, Some(&mut name)) as usize;
            assert_eq!(
                std::path::PathBuf::from(String::from_utf16(&name[..length]).unwrap()),
                file
            );
            windows::Win32::System::Ole::ReleaseStgMedium(&mut medium);
            drop_all(data);
            OleUninitialize();
        }
        assert!(data_object(&folder.path().join("missing.png")).is_none());
    }

    fn drop_all(data: IDataObject) {
        drop(data);
    }
}
