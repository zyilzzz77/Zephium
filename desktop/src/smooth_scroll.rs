//! Carries the smooth-scroll and Reduce motion preferences to page views, and
//! Reduce motion to the Windows stage that moves them.
use zephium_core::preferences;
use zephium_engine::SmoothScroll;

const ENABLED: &str = "ui.smooth-scroll";
const INTENSITY: &str = "ui.smooth-scroll-intensity";
const REDUCE_MOTION: &str = "ui.reduce-motion";

/// `settings` with one stored preference applied; None when `key` is not one
/// of theirs.
fn with(mut settings: SmoothScroll, key: &str, value: Option<&str>) -> Option<SmoothScroll> {
    match key {
        ENABLED => settings.enabled = value != Some("false"),
        INTENSITY => settings.intensity = preferences::smooth_scroll_intensity(value),
        REDUCE_MOTION => settings.reduce_motion = value == Some("true"),
        _ => return None,
    }
    Some(settings)
}

/// Reads the saved preferences before the first page view is built.
pub(crate) fn load(read: impl Fn(&str) -> Option<String>) {
    let settings = [ENABLED, INTENSITY, REDUCE_MOTION]
        .into_iter()
        .fold(SmoothScroll::DEFAULT, |settings, key| {
            with(settings, key, read(key).as_deref()).unwrap_or(settings)
        });
    zephium_engine::set_smooth_scroll(settings);
}

/// Applies a changed preference to every open page.
pub(crate) fn preference_changed(app: &tauri::AppHandle, key: &str, value: &str) {
    let Some(settings) = with(zephium_engine::smooth_scroll(), key, Some(value)) else {
        return;
    };
    if zephium_engine::set_smooth_scroll(settings) {
        let _ = app.run_on_main_thread(zephium_engine::refresh_smooth_scroll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_preference_changes_only_its_own_part() {
        let base = SmoothScroll::DEFAULT;
        let off = with(base, ENABLED, Some("false")).unwrap();
        assert!(!off.enabled && off.intensity == base.intensity && !off.reduce_motion);
        let strong = with(base, INTENSITY, Some("100")).unwrap();
        assert!(strong.enabled && strong.intensity == 100);
        let calm = with(base, REDUCE_MOTION, Some("true")).unwrap();
        assert!(calm.reduce_motion && calm.enabled);
        assert_eq!(with(base, "ui.material", Some("true")), None);
    }

    #[test]
    fn what_was_saved_is_in_force_from_launch() {
        load(|key| (key == REDUCE_MOTION).then(|| "true".to_owned()));
        let launched = zephium_engine::smooth_scroll();
        load(|_| None);
        assert!(launched.reduce_motion);
        assert_eq!(zephium_engine::smooth_scroll(), SmoothScroll::DEFAULT);
    }

    #[test]
    fn missing_or_malformed_preferences_keep_the_defaults() {
        for value in [None, Some(""), Some("101"), Some("-1"), Some("fast")] {
            assert_eq!(
                with(SmoothScroll::DEFAULT, INTENSITY, value),
                Some(SmoothScroll::DEFAULT)
            );
        }
        for key in [ENABLED, REDUCE_MOTION] {
            assert_eq!(
                with(SmoothScroll::DEFAULT, key, None),
                Some(SmoothScroll::DEFAULT)
            );
        }
    }
}
