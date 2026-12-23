//! Rations the presses of the in-page download buttons. A page shares the
//! world of the script that reports them, so however many it brings about,
//! only a person's pace of them counts: a burst in one tab and then one at a
//! time, with a ceiling over all tabs. What a press names is weighed too, so
//! a few presses on long posts cannot queue files without end.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::time::{Duration, Instant};

use zephium_core::ids::ItemId;

use super::media_grabber::{MediaIntent, MediaIntentKind};

/// This many at once, then one more each `every`.
#[derive(Clone, Copy)]
struct Limit {
    burst: u32,
    every: Duration,
}

const TAB_PRESSES: Limit = Limit {
    burst: 8,
    every: Duration::from_millis(1500),
};
const TAB_FILES: Limit = Limit {
    burst: 120,
    every: Duration::from_millis(500),
};
const ALL_PRESSES: Limit = Limit {
    burst: 24,
    every: Duration::from_millis(750),
};
/// The same press again this soon is a double click.
const REPEAT: Duration = Duration::from_millis(1500);
/// Tabs remembered before those with nothing left to hold back are let go.
const MAX_TABS: usize = 256;

/// What is used of a [`Limit`], kept as the moment all of it is back.
#[derive(Clone, Copy, Default)]
struct Used(Option<Instant>);

impl Used {
    fn owed(self, now: Instant) -> Duration {
        self.0
            .map_or(Duration::ZERO, |whole| whole.saturating_duration_since(now))
    }

    /// `None` when `cost` more would go over `limit`.
    fn and(self, cost: u32, limit: Limit, now: Instant) -> Option<Self> {
        let owed = self.owed(now).checked_add(limit.every.checked_mul(cost)?)?;
        (owed <= limit.every.saturating_mul(limit.burst))
            .then(|| now.checked_add(owed).map(|whole| Self(Some(whole))))
            .flatten()
    }
}

#[derive(Default)]
struct TabPresses {
    presses: Used,
    files: Used,
    last: Option<(Instant, u64)>,
}

#[derive(Default)]
pub(super) struct PressGate {
    tabs: HashMap<ItemId, TabPresses>,
    all: Used,
}

impl PressGate {
    /// Whether this press of `tab` counts. One that does not costs nothing.
    pub(super) fn admits(&mut self, tab: ItemId, intent: &MediaIntent, now: Instant) -> bool {
        if self.tabs.len() >= MAX_TABS && !self.tabs.contains_key(&tab) {
            self.tabs.retain(|_, held| {
                held.presses.owed(now).max(held.files.owed(now)) > Duration::ZERO
            });
        }
        let named = fingerprint(intent);
        let held = self.tabs.entry(tab).or_default();
        if held
            .last
            .is_some_and(|(at, last)| last == named && now.saturating_duration_since(at) < REPEAT)
        {
            return false;
        }
        let (Some(presses), Some(files), Some(all)) = (
            held.presses.and(1, TAB_PRESSES, now),
            held.files.and(weight(intent), TAB_FILES, now),
            self.all.and(1, ALL_PRESSES, now),
        ) else {
            return false;
        };
        *held = TabPresses {
            presses,
            files,
            last: Some((now, named)),
        };
        self.all = all;
        true
    }
}

/// The files a press can start. One that only opens the picker starts none
/// by itself, and songs are looked up after the person has picked them.
fn weight(intent: &MediaIntent) -> u32 {
    if intent.kind == MediaIntentKind::Picker || intent.tracks.is_some() {
        return 1;
    }
    let named = intent.media.images.len() + intent.media.videos.len();
    u32::try_from(named).unwrap_or(u32::MAX).max(1)
}

fn fingerprint(intent: &MediaIntent) -> u64 {
    let mut hasher = DefaultHasher::new();
    intent.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::super::media_grabber::GrabbedMedia;
    use super::*;

    fn press(url: &str, images: usize) -> MediaIntent {
        MediaIntent {
            kind: MediaIntentKind::Quick,
            media: GrabbedMedia {
                url: url.into(),
                site: "x".into(),
                title: None,
                thumbnail: None,
                images: (0..images).map(|n| format!("{url}/{n}.jpg")).collect(),
                videos: Vec::new(),
                total: 0,
                blocked: None,
            },
            tracks: None,
            page: None,
        }
    }

    fn numbered(n: u32, images: usize) -> MediaIntent {
        press(&format!("https://x.com/a/status/{n}"), images)
    }

    /// How many of `count` different presses, one each `apart`, count.
    fn admitted(
        gate: &mut PressGate,
        tab: ItemId,
        count: u32,
        apart: Duration,
        from: Instant,
    ) -> u32 {
        (0..count)
            .filter(|n| gate.admits(tab, &numbered(*n, 1), from + apart * *n))
            .count() as u32
    }

    #[test]
    fn a_tab_gets_a_burst_and_then_a_persons_pace() {
        let mut gate = PressGate::default();
        let (tab, now) = (ItemId::generate(), Instant::now());
        assert_eq!(admitted(&mut gate, tab, 1_000, Duration::ZERO, now), 8);
        // A minute of a press every 10 ms: no more than one in 1.5 seconds.
        let minute = admitted(&mut gate, tab, 6_000, Duration::from_millis(10), now);
        assert!((38..=41).contains(&minute), "{minute}");
        // Left alone, the whole burst is back.
        let later = now + Duration::from_secs(120);
        assert_eq!(admitted(&mut gate, tab, 1_000, Duration::ZERO, later), 8);
    }

    #[test]
    fn someone_saving_one_image_after_another_is_never_held_up() {
        let mut gate = PressGate::default();
        let (tab, now) = (ItemId::generate(), Instant::now());
        assert_eq!(
            admitted(&mut gate, tab, 200, Duration::from_millis(1500), now),
            200
        );
    }

    #[test]
    fn opening_more_tabs_buys_no_more_than_the_shared_ceiling() {
        let mut gate = PressGate::default();
        let now = Instant::now();
        let all: u32 = (0..100)
            .map(|_| admitted(&mut gate, ItemId::generate(), 10, Duration::ZERO, now))
            .sum();
        assert_eq!(all, 24);
    }

    #[test]
    fn a_double_click_is_one_press() {
        let mut gate = PressGate::default();
        let (tab, now) = (ItemId::generate(), Instant::now());
        let post = numbered(1, 2);
        assert!(gate.admits(tab, &post, now));
        assert!(!gate.admits(tab, &post, now + Duration::from_millis(300)));
        assert!(gate.admits(tab, &numbered(2, 2), now + Duration::from_millis(400)));
        // Asked for again later, it is meant.
        let mut gate = PressGate::default();
        assert!(gate.admits(tab, &post, now));
        assert!(gate.admits(tab, &post, now + REPEAT));
        // The other button on the same video is another request.
        let picker = MediaIntent {
            kind: MediaIntentKind::Picker,
            ..post
        };
        assert!(gate.admits(tab, &picker, now + REPEAT));
    }

    #[test]
    fn long_posts_run_out_before_presses_do() {
        let mut gate = PressGate::default();
        let (tab, now) = (ItemId::generate(), Instant::now());
        let posts = (0..8)
            .filter(|n| gate.admits(tab, &numbered(*n, 30), now))
            .count();
        assert_eq!(posts, 4, "120 files at once");
        // What was refused cost nothing: small ones still go.
        assert!(!gate.admits(tab, &numbered(9, 2), now));
        assert!(gate.admits(tab, &numbered(9, 2), now + Duration::from_secs(1)));
        // A picker opens on a long post whatever is left of the files.
        let mut gate = PressGate::default();
        let picks = (0..8)
            .filter(|n| {
                let picker = MediaIntent {
                    kind: MediaIntentKind::Picker,
                    ..numbered(*n, 30)
                };
                gate.admits(tab, &picker, now)
            })
            .count();
        assert_eq!(picks, 8);
    }

    #[test]
    fn closed_tabs_are_forgotten_and_none_that_still_owe() {
        let mut gate = PressGate::default();
        let now = Instant::now();
        let busy = ItemId::generate();
        for n in 0..MAX_TABS as u32 {
            let at = now + Duration::from_secs(u64::from(n) * 2);
            assert!(gate.admits(ItemId::generate(), &numbered(n, 1), at));
        }
        let late = now + Duration::from_secs(MAX_TABS as u64 * 2);
        assert_eq!(admitted(&mut gate, busy, 100, Duration::ZERO, late), 8);
        assert!(gate.tabs.len() <= 3, "{}", gate.tabs.len());
        assert!(!gate.admits(busy, &numbered(500, 1), late));
    }
}
