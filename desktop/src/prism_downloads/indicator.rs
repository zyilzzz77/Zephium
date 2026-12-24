//! The download manager's jobs as the floating download indicator lists them,
//! beside the browser's own downloads.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

use zephium_core::download_indicator::{
    format_speed, sanitize_filename, DownloadIndicatorEntry, IndicatorEntryState, IndicatorSource,
    RECENT_ENTRIES,
};
use zephium_core::ids::ProfileId;
use zephium_prism::{PrismJobView, PrismStatus};

/// Jobs that settled while the browser ran, the newest first. The manager
/// keeps no time of it, and jobs of an earlier run are not news.
static SETTLED: Mutex<VecDeque<(String, String, Instant)>> = Mutex::new(VecDeque::new());

fn state_of(status: PrismStatus) -> IndicatorEntryState {
    match status {
        PrismStatus::Queued | PrismStatus::Probing => IndicatorEntryState::Starting,
        PrismStatus::Downloading
        | PrismStatus::DownloadingVideo
        | PrismStatus::DownloadingAudio
        | PrismStatus::Merging
        | PrismStatus::Converting
        | PrismStatus::Finalizing => IndicatorEntryState::Downloading,
        PrismStatus::Paused => IndicatorEntryState::Paused,
        PrismStatus::Completed => IndicatorEntryState::Completed,
        PrismStatus::Failed => IndicatorEntryState::Failed,
        PrismStatus::Cancelled => IndicatorEntryState::Cancelled,
    }
}

fn settled(state: IndicatorEntryState) -> bool {
    matches!(
        state,
        IndicatorEntryState::Completed
            | IndicatorEntryState::Failed
            | IndicatorEntryState::Cancelled
    )
}

pub(super) fn job_changed(job: &PrismJobView) {
    let mut list = SETTLED.lock().unwrap_or_else(|p| p.into_inner());
    let known = list.iter().any(|(id, _, _)| *id == job.id);
    match (settled(state_of(job.status)), known) {
        (true, false) => {
            list.push_front((job.id.clone(), job.storage_profile.clone(), Instant::now()));
            let mut kept = 0;
            list.retain(|(_, profile, _)| {
                kept += usize::from(*profile == job.storage_profile);
                *profile != job.storage_profile || kept <= RECENT_ENTRIES
            });
            list.truncate(RECENT_ENTRIES * 8);
        }
        // Started again: it is running, not done.
        (false, true) => list.retain(|(id, _, _)| *id != job.id),
        _ => {}
    }
}

fn whole(bytes: f64) -> u64 {
    // A float cast saturates, and takes what is no number as zero.
    bytes.max(0.0) as u64
}

fn entry(job: &PrismJobView, settled_ago_ms: Option<u64>) -> DownloadIndicatorEntry {
    let state = state_of(job.status);
    let received = whole(job.bytes_done);
    let total = job.total_bytes.map(whole).filter(|total| *total > 0);
    let running = !settled(state);
    let done = state == IndicatorEntryState::Completed;
    let speed = if state == IndicatorEntryState::Downloading {
        whole(job.speed_bps)
    } else {
        0
    };
    DownloadIndicatorEntry {
        id: job.id.clone(),
        source: IndicatorSource::Prism,
        site: job
            .media_site
            .and_then(|site| serde_json::to_value(site).ok())
            .and_then(|site| site.as_str().map(ToOwned::to_owned)),
        thumbnail_url: job.thumbnail_url.clone(),
        filename: sanitize_filename(if done || job.page_title.is_none() {
            &job.file_name
        } else {
            job.page_title.as_deref().unwrap_or(&job.file_name)
        }),
        state,
        received,
        total,
        percent: total.map(|total| (received.min(total) as f64 / total as f64 * 100.0) as u8),
        speed_bps: speed,
        speed_text: format_speed(speed),
        can_pause: running && state != IndicatorEntryState::Paused,
        can_resume: state == IndicatorEntryState::Paused,
        can_cancel: running,
        can_open: done,
        can_reveal: done,
        can_hand_over: done,
        can_retry: state == IndicatorEntryState::Failed,
        error: job.error.map(|error| error.as_str().to_owned()),
        error_detail: job.error_detail.clone(),
        error_help: job.error_help.clone(),
        settled_ago_ms,
    }
}

/// The Space's running jobs, and those that settled in this run.
pub(super) fn entries(profile: ProfileId) -> Vec<DownloadIndicatorEntry> {
    let Some(manager) = super::manager() else {
        return Vec::new();
    };
    let recent: Vec<(String, u64)> = SETTLED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .map(|(id, _, at)| {
            let ago = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
            (id.clone(), ago)
        })
        .collect();
    manager
        .list(profile)
        .iter()
        .filter_map(|job| {
            if !settled(state_of(job.status)) {
                return Some(entry(job, None));
            }
            let (_, ago) = recent.iter().find(|(id, _)| *id == job.id)?;
            Some(entry(job, Some(*ago)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, status: PrismStatus) -> PrismJobView {
        PrismJobView {
            id: id.into(),
            kind: zephium_prism::PrismJobKind::Media,
            url: "https://example.test/v".into(),
            file_name: "klip.mp4".into(),
            dir: String::new(),
            status,
            bytes_done: 512.0,
            total_bytes: Some(1024.0),
            speed_bps: 2048.0,
            eta_secs: None,
            active_connections: 0,
            segments: Vec::new(),
            storage_profile: format!("profile-{id}"),
            media_site: None,
            thumbnail_url: None,
            page_title: Some("Klip lucu".into()),
            format_preset: None,
            error: None,
            error_detail: None,
            error_help: None,
            sign_in: None,
            via_fallback: false,
            created_at: 0.0,
        }
    }

    #[test]
    fn a_job_offers_what_its_state_allows() {
        let running = entry(&job("a", PrismStatus::Downloading), None);
        assert_eq!((running.percent, running.speed_bps), (Some(50), 2048));
        assert!(running.can_pause && running.can_cancel && !running.can_hand_over);
        assert_eq!(running.filename, "Klip lucu");
        let paused = entry(&job("a", PrismStatus::Paused), None);
        assert!(paused.can_resume && !paused.can_pause && paused.speed_bps == 0);
        let done = entry(&job("a", PrismStatus::Completed), Some(1));
        assert!(done.can_hand_over && done.can_open && !done.can_cancel);
        assert_eq!(done.filename, "klip.mp4");
        assert!(!entry(&job("a", PrismStatus::Failed), Some(1)).can_hand_over);
    }

    #[test]
    fn a_job_settles_once_and_running_again_takes_it_back() {
        let at = |id: &str| {
            SETTLED
                .lock()
                .unwrap()
                .iter()
                .find(|(known, _, _)| known == id)
                .map(|(_, _, at)| *at)
        };
        job_changed(&job("settle", PrismStatus::Completed));
        let first = at("settle");
        assert!(first.is_some());
        job_changed(&job("settle", PrismStatus::Completed));
        assert_eq!(at("settle"), first);
        job_changed(&job("settle", PrismStatus::Downloading));
        assert_eq!(at("settle"), None);
    }
}
