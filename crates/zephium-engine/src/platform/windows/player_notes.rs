//! Writes what the player-marker scriptlet tried for a video to the log, a few
//! lines a view: see `zephium_core::player_notes`.

use std::cell::Cell;
use std::sync::{PoisonError, RwLock};
use std::time::{Duration, Instant};

use zephium_core::player_notes::{line, markers_in};

/// Lines one view may write in [`WINDOW`]: a video tried in every way writes
/// about ten.
const MAX_LINES: u32 = 40;
const WINDOW: Duration = Duration::from_secs(10 * 60);

static MARKERS: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Takes the markers a scriptlet program is about to run with.
pub(crate) fn follow(program: &str) {
    let Some(markers) = markers_in(program) else {
        return;
    };
    let mut known = MARKERS.write().unwrap_or_else(PoisonError::into_inner);
    if *known != markers {
        *known = markers;
    }
}

/// One view's lines, and how many it wrote lately.
#[derive(Default)]
pub(crate) struct Notes(Cell<Option<(Instant, u32)>>);

impl Notes {
    fn admits(&self, now: Instant) -> bool {
        let (since, written) = match self.0.get() {
            Some((since, written)) if now.duration_since(since) < WINDOW => (since, written),
            _ => (now, 0),
        };
        self.0.set(Some((since, written.saturating_add(1))));
        written < MAX_LINES
    }

    pub(crate) fn write(&self, note: &str) {
        let known = MARKERS.read().unwrap_or_else(PoisonError::into_inner);
        let Some(line) = line(note, &known) else {
            return;
        };
        if self.admits(Instant::now()) {
            eprintln!("{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_writes_only_so_many_lines_at_a_time() {
        let notes = Notes::default();
        let start = Instant::now();
        let written = (0..100).filter(|_| notes.admits(start)).count();
        assert_eq!(written, MAX_LINES as usize);
        assert!(!notes.admits(start + WINDOW / 2));
        assert!(notes.admits(start + WINDOW));
    }
}
