//! The Space-scoped Prism job manager: queue, concurrency limit, pause,
//! resume, cancel, progress projection and durable checkpoints.
//!
//! Locking: `Inner::jobs` is a std mutex held only for map edits, never
//! across an `.await`. Cookies and proxy credentials live only in memory, in
//! the job's start parameters; the store never sees them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use prism_engine::public::is_public_https;
use prism_engine::{DownloadRequest, DownloadState, Engine, EngineConfig, ProgressSnapshot};
use prism_video::{CancellationToken, VideoService};
use url::Url;
use zephium_core::ids::ProfileId;
use zephium_store::PrismJobRecord;

use crate::lookup::{file_room, AudioBatch, AudioStart, AudioTrack, MAX_LOOKUP_TRACKS};
use crate::media::{self, MediaStart};
use crate::page::{parse_source, stored_source, PageSource};
use crate::policy::{media_site, safe_file_name, validate_url, MediaSite, UrlRefusal};
use crate::proxy::ProxyResolver;
use crate::settings::{PrismSettings, VideoPreset};
use crate::store::PrismStorePort;
use crate::view::{
    DownloadErrorHelp, PrismErrorCode, PrismJobKind, PrismJobView, PrismSegmentStatus,
    PrismSegmentView, PrismStatus, SignInUse, MAX_VIEW_SEGMENTS,
};

/// Receives every job change; the desktop throttles and emits it.
pub type ProgressSink = Arc<dyn Fn(PrismJobView) + Send + Sync>;

const TICK: Duration = Duration::from_millis(250);
const CHECKPOINT_EVERY: Duration = Duration::from_secs(5);
/// Most jobs kept in memory per manager (all Spaces).
const MAX_LIVE_JOBS: usize = 4_096;
/// The stored kind of a song looked up by name.
const AUDIO_KIND: &str = "audio_search";

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PrismRefusal {
    #[error(transparent)]
    Url(#[from] UrlRefusal),
    #[error("no such download")]
    Unknown,
    #[error("the download cannot do that now")]
    WrongState,
    #[error("too many downloads")]
    Capacity,
    #[error("the download could not be saved")]
    Store,
    #[error("a song lookup needs songs and an audio format")]
    Lookup,
}

/// A browser or pasted file download to hand to Prism.
#[derive(Clone)]
pub struct FileStart {
    pub url: Url,
    pub dir: PathBuf,
    pub file_name: Option<String>,
    pub cookies: Option<String>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    /// Set when a page's script named the file rather than the person or the
    /// browser's own download.
    pub page: Option<PageSource>,
}

impl std::fmt::Debug for FileStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileStart")
            .field("has_cookies", &self.cookies.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub(crate) enum Start {
    File(FileStart),
    Media(MediaStart),
    Audio(AudioStart),
}

enum Control {
    File(prism_engine::DownloadHandle),
    Media(CancellationToken),
}

/// Why a yt-dlp job ended without its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub code: PrismErrorCode,
    pub detail: Option<String>,
    pub help: Option<DownloadErrorHelp>,
}

impl From<PrismErrorCode> for Failure {
    fn from(code: PrismErrorCode) -> Self {
        Self {
            code,
            detail: None,
            help: None,
        }
    }
}

/// What of the network may have a site turn a download away.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkSeen {
    pub vpn: Option<String>,
    pub proxy: bool,
}

/// Looks at this machine's network for a Space, without asking anything of
/// it. Called only when a site turned a download away.
pub type NetworkWatch = Arc<dyn Fn(ProfileId) -> NetworkSeen + Send + Sync>;

/// The sign-in to start a job again with, as the Space lends it now.
#[derive(Clone, Default)]
pub struct FreshSignIn {
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub state: Option<SignInUse>,
}

struct Live {
    profile: ProfileId,
    record: PrismJobRecord,
    view: PrismJobView,
    start: Option<Start>,
    control: Option<Control>,
}

pub(crate) struct Inner {
    pub(crate) engine: Engine,
    pub(crate) video: VideoService,
    pub(crate) store: Arc<dyn PrismStorePort>,
    pub(crate) proxy: ProxyResolver,
    sink: ProgressSink,
    jobs: Mutex<HashMap<String, Live>>,
    loaded: Mutex<std::collections::HashSet<ProfileId>>,
    pub(crate) fallback: std::sync::OnceLock<crate::fallback::FallbackHook>,
    pub(crate) network: std::sync::OnceLock<NetworkWatch>,
}

/// Prism download manager for every Space of the running browser.
#[derive(Clone)]
pub struct PrismManager {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn segment_status(s: prism_engine::SegmentStatus) -> PrismSegmentStatus {
    use prism_engine::SegmentStatus as S;
    match s {
        S::Active => PrismSegmentStatus::Active,
        S::Idle => PrismSegmentStatus::Idle,
        S::Done => PrismSegmentStatus::Done,
        S::Retrying => PrismSegmentStatus::Retrying,
        S::Failed => PrismSegmentStatus::Failed,
    }
}

/// Spreads at most [`MAX_VIEW_SEGMENTS`] over a snapshot's segments.
pub(crate) fn view_segments(snapshot: &ProgressSnapshot) -> Vec<PrismSegmentView> {
    let all = &snapshot.segments;
    let step = all.len().div_ceil(MAX_VIEW_SEGMENTS).max(1);
    all.chunks(step)
        .map(|chunk| {
            let first = &chunk[0];
            let last = &chunk[chunk.len() - 1];
            let done: u64 = chunk.iter().map(|s| s.pos.saturating_sub(s.start)).sum();
            let status = chunk
                .iter()
                .map(|s| segment_status(s.status))
                .find(|s| *s == PrismSegmentStatus::Active)
                .unwrap_or_else(|| segment_status(last.status));
            PrismSegmentView {
                start: first.start as f64,
                end: last.end as f64,
                pos: (first.start + done) as f64,
                status,
            }
        })
        .collect()
}

pub(crate) fn view_of(profile: ProfileId, record: &PrismJobRecord) -> PrismJobView {
    PrismJobView {
        id: record.id.clone(),
        kind: if matches!(record.kind.as_str(), "media" | AUDIO_KIND) {
            PrismJobKind::Media
        } else {
            PrismJobKind::File
        },
        url: record.url.clone(),
        file_name: record.file_name.clone(),
        dir: record.dir.clone(),
        status: PrismStatus::parse(&record.state),
        bytes_done: record.bytes_done as f64,
        total_bytes: record.total_bytes.map(|t| t as f64),
        speed_bps: 0.0,
        eta_secs: None,
        active_connections: 0,
        segments: Vec::new(),
        storage_profile: profile.to_string(),
        media_site: record.media_site.as_deref().and_then(MediaSite::parse),
        thumbnail_url: record.thumbnail_url.clone(),
        page_title: record.page_title.clone(),
        // A page-named file keeps its source there, which is no format.
        format_preset: record
            .format_preset
            .clone()
            .filter(|f| parse_source(f).is_none()),
        error: record.error_code.as_deref().and_then(PrismErrorCode::parse),
        error_detail: None,
        error_help: None,
        sign_in: None,
        via_fallback: record.kind == "fallback",
        created_at: record.created_at as f64,
    }
}

impl Inner {
    fn jobs(&self) -> MutexGuard<'_, HashMap<String, Live>> {
        self.jobs.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn settings(&self, profile: ProfileId) -> PrismSettings {
        PrismSettings::from_stored(self.store.settings(profile).as_deref())
    }

    /// Loads a Space's stored jobs once; running ones come back paused.
    fn ensure_loaded(&self, profile: ProfileId) {
        {
            let mut loaded = self.loaded.lock().unwrap_or_else(|p| p.into_inner());
            if !loaded.insert(profile) {
                return;
            }
        }
        let records = self.store.list(profile);
        let mut jobs = self.jobs();
        for mut record in records {
            if jobs.contains_key(&record.id) || jobs.len() >= MAX_LIVE_JOBS {
                continue;
            }
            let status = PrismStatus::parse(&record.state);
            if status.is_running() || status == PrismStatus::Queued {
                record.state = PrismStatus::Paused.as_str().into();
            }
            let view = view_of(profile, &record);
            jobs.insert(
                record.id.clone(),
                Live {
                    profile,
                    record,
                    view,
                    start: None,
                    control: None,
                },
            );
        }
    }

    fn emit(&self, view: PrismJobView) {
        (self.sink)(view);
    }

    fn persist(&self, profile: ProfileId, record: &PrismJobRecord) -> bool {
        self.store.save(profile, record)
    }

    /// Applies `edit` to a job of `profile` and emits the result.
    fn update(
        &self,
        profile: ProfileId,
        id: &str,
        persist: bool,
        edit: impl FnOnce(&mut Live),
    ) -> Option<PrismJobView> {
        let (view, record) = {
            let mut jobs = self.jobs();
            let live = jobs.get_mut(id).filter(|l| l.profile == profile)?;
            edit(live);
            live.view.status = PrismStatus::parse(&live.record.state);
            live.view.error = live
                .record
                .error_code
                .as_deref()
                .and_then(PrismErrorCode::parse);
            if live.view.error.is_none() {
                live.view.error_detail = None;
                live.view.error_help = None;
            }
            live.view.file_name = live.record.file_name.clone();
            (live.view.clone(), persist.then(|| live.record.clone()))
        };
        if let Some(record) = record {
            self.persist(profile, &record);
        }
        self.emit(view.clone());
        Some(view)
    }

    fn running_in(&self, profile: ProfileId) -> usize {
        self.jobs()
            .values()
            .filter(|l| l.profile == profile && l.control.is_some())
            .count()
    }

    /// Starts queued jobs of `profile` while it has free slots.
    pub(crate) fn pump(self: &Arc<Self>, profile: ProfileId) {
        let limit = self.settings(profile).max_concurrent as usize;
        loop {
            if self.running_in(profile) >= limit {
                return;
            }
            let next = {
                let jobs = self.jobs();
                jobs.values()
                    .filter(|l| {
                        l.profile == profile
                            && l.control.is_none()
                            && l.start.is_some()
                            && l.record.state == PrismStatus::Queued.as_str()
                    })
                    .min_by_key(|l| (l.record.created_at, l.record.id.clone()))
                    .map(|l| l.record.id.clone())
            };
            let Some(id) = next else {
                return;
            };
            if !self.launch(profile, &id) {
                return;
            }
        }
    }

    fn launch(self: &Arc<Self>, profile: ProfileId, id: &str) -> bool {
        let (start, checkpoint) = {
            let jobs = self.jobs();
            let Some(live) = jobs.get(id).filter(|l| l.profile == profile) else {
                return false;
            };
            (live.start.clone(), live.record.checkpoint.clone())
        };
        match start {
            Some(Start::File(file)) => {
                self.launch_file(profile, id, file, checkpoint);
                true
            }
            Some(Start::Media(start)) => {
                let token = self.launching(profile, id);
                let inner = self.clone();
                let id = id.to_string();
                tokio::spawn(async move {
                    media::run(inner, profile, id, start, token).await;
                });
                true
            }
            Some(Start::Audio(start)) => {
                let token = self.launching(profile, id);
                let inner = self.clone();
                let id = id.to_string();
                tokio::spawn(async move {
                    media::run_audio(inner, profile, id, start, token).await;
                });
                true
            }
            None => false,
        }
    }

    /// Marks a yt-dlp job as started; the token stops it.
    fn launching(&self, profile: ProfileId, id: &str) -> CancellationToken {
        let token = CancellationToken::new();
        self.update(profile, id, true, |l| {
            l.control = Some(Control::Media(token.clone()));
            l.record.state = PrismStatus::Probing.as_str().into();
            l.record.error_code = None;
        });
        token
    }

    /// `name`, numbered when `dir` has it or an unfinished job will write it.
    fn free_name(&self, dir: &Path, name: String) -> String {
        let folder = dir.to_string_lossy();
        let taken = |name: &str| {
            dir.join(name).exists()
                || self.jobs().values().any(|l| {
                    l.record.dir == folder
                        && l.record.file_name.eq_ignore_ascii_case(name)
                        && !PrismStatus::parse(&l.record.state).is_finished()
                })
        };
        if !taken(&name) {
            return name;
        }
        (1..1_000)
            .map(|n| prism_engine::filename::numbered_name(&name, n))
            .find(|n| !taken(n))
            .unwrap_or(name)
    }

    fn launch_file(
        self: &Arc<Self>,
        profile: ProfileId,
        id: &str,
        file: FileStart,
        checkpoint: Option<String>,
    ) {
        let settings = self.settings(profile);
        let mut request = DownloadRequest::new(file.url.clone(), file.dir.clone());
        request.destination.file_name = file.file_name.as_deref().map(safe_file_name);
        request.cookies = file.cookies.clone();
        request.referer = file.referer.clone();
        request.user_agent = file.user_agent.clone();
        request.proxy = Some((self.proxy)(profile).engine_config_for(&file.url));
        request.connections = settings.max_connections.clamp(1, 32) as u8;
        request.speed_limit = settings.speed_limit_bytes();
        request.use_server_timestamp = true;
        if let Some(page) = &file.page {
            request.public_only = true;
            request.page_file = Some(page.kind);
        }
        let resume = checkpoint
            .as_deref()
            .and_then(|c| serde_json::from_str::<prism_engine::ResumeState>(c).ok());
        let handle = self.engine.start(request, resume, Vec::new());
        let monitor = handle.clone();
        self.update(profile, id, true, |l| {
            l.control = Some(Control::File(handle));
            l.record.state = PrismStatus::Downloading.as_str().into();
            l.record.error_code = None;
        });
        let inner = self.clone();
        let id = id.to_string();
        tokio::spawn(async move {
            inner.monitor_file(profile, id, monitor).await;
        });
    }

    /// The page's own copy of a file whose first address was refused or gone,
    /// once.
    fn take_alternate(&self, id: &str) -> Option<FileStart> {
        let mut jobs = self.jobs();
        let live = jobs.get_mut(id)?;
        let Some(Start::File(file)) = live.start.as_mut() else {
            return None;
        };
        let url = file.page.as_mut()?.alternate.take()?;
        live.record.url = url.to_string();
        live.view.url = url.to_string();
        live.record.checkpoint = None;
        file.url = url;
        Some(file.clone())
    }

    async fn monitor_file(
        self: Arc<Self>,
        profile: ProfileId,
        id: String,
        handle: prism_engine::DownloadHandle,
    ) {
        let mut tick = tokio::time::interval(TICK);
        let mut checkpointed = Instant::now();
        while !handle.is_finished() {
            tick.tick().await;
            let snapshot = handle.snapshot();
            let checkpoint = if checkpointed.elapsed() >= CHECKPOINT_EVERY {
                checkpointed = Instant::now();
                handle
                    .checkpoint()
                    .await
                    .and_then(|s| serde_json::to_string(&s).ok())
            } else {
                None
            };
            let persist = checkpoint.is_some();
            self.update(profile, &id, persist, |l| {
                apply_snapshot(l, &snapshot);
                if let Some(c) = checkpoint {
                    l.record.checkpoint = Some(c);
                }
            });
        }
        let result = handle.wait().await;
        let snapshot = handle.snapshot();
        if let Err(prism_engine::EngineError::Http { status: 403 | 404 }) = &result {
            if let Some(next) = self.take_alternate(&id) {
                self.launch_file(profile, &id, next, None);
                return;
            }
        }
        let resume = handle
            .resume_state()
            .and_then(|s| serde_json::to_string(&s).ok());
        self.update(profile, &id, true, |l| {
            apply_snapshot(l, &snapshot);
            l.control = None;
            l.view.speed_bps = 0.0;
            l.view.eta_secs = None;
            l.view.active_connections = 0;
            match &result {
                Ok(done) => {
                    l.record.state = PrismStatus::Completed.as_str().into();
                    l.record.bytes_done = done.size as i64;
                    l.record.total_bytes = Some(done.size as i64);
                    l.view.bytes_done = done.size as f64;
                    l.view.total_bytes = Some(done.size as f64);
                    if let Some(name) = done.path.file_name() {
                        l.record.file_name = name.to_string_lossy().into_owned();
                    }
                    l.record.checkpoint = None;
                    l.start = None;
                }
                Err(prism_engine::EngineError::Paused) => {
                    l.record.state = PrismStatus::Paused.as_str().into();
                    l.record.checkpoint = resume.clone();
                }
                Err(prism_engine::EngineError::Cancelled) => {
                    l.record.state = PrismStatus::Cancelled.as_str().into();
                    l.record.checkpoint = None;
                    l.start = None;
                }
                Err(error) => {
                    l.record.state = PrismStatus::Failed.as_str().into();
                    l.record.error_code = Some(PrismErrorCode::from_engine(error).as_str().into());
                    l.record.checkpoint = resume.clone();
                }
            }
        });
        self.pump(profile);
    }

    /// What is stored of a job, as it is now.
    pub(crate) fn record_of(&self, profile: ProfileId, id: &str) -> Option<PrismJobRecord> {
        self.jobs()
            .get(id)
            .filter(|l| l.profile == profile)
            .map(|l| l.record.clone())
    }

    /// Records a media job's progress (called by the media runner).
    pub(crate) fn media_progress(
        &self,
        profile: ProfileId,
        id: &str,
        persist: bool,
        edit: impl FnOnce(&mut PrismJobRecord, &mut PrismJobView),
    ) {
        self.update(profile, id, persist, |l| edit(&mut l.record, &mut l.view));
    }

    pub(crate) fn media_finished(
        self: &Arc<Self>,
        profile: ProfileId,
        id: &str,
        outcome: Result<PathBuf, Option<Failure>>,
    ) {
        self.update(profile, id, true, |l| {
            l.control = None;
            l.view.speed_bps = 0.0;
            l.view.eta_secs = None;
            match &outcome {
                Ok(path) => {
                    l.record.state = PrismStatus::Completed.as_str().into();
                    if let Some(name) = path.file_name() {
                        l.record.file_name = name.to_string_lossy().into_owned();
                    }
                    if let Ok(meta) = std::fs::metadata(path) {
                        l.record.bytes_done = meta.len() as i64;
                        l.record.total_bytes = Some(meta.len() as i64);
                        l.view.bytes_done = meta.len() as f64;
                        l.view.total_bytes = Some(meta.len() as f64);
                    }
                    l.start = None;
                }
                // Stopped: a pause keeps its state (yt-dlp resumes its parts).
                Err(None) => {
                    if l.record.state != PrismStatus::Paused.as_str() {
                        l.record.state = PrismStatus::Cancelled.as_str().into();
                    }
                }
                Err(Some(failure)) => {
                    l.record.state = PrismStatus::Failed.as_str().into();
                    l.record.error_code = Some(failure.code.as_str().into());
                    l.view.error_detail = failure.detail.clone();
                    l.view.error_help = failure.help.clone();
                }
            }
        });
        self.pump(profile);
    }
}

fn apply_snapshot(live: &mut Live, snapshot: &ProgressSnapshot) {
    let state = match snapshot.state {
        DownloadState::Probing => PrismStatus::Probing,
        DownloadState::Downloading => PrismStatus::Downloading,
        DownloadState::Finalizing => PrismStatus::Finalizing,
        DownloadState::Merging => PrismStatus::Merging,
        // Terminal states are set from the job's result.
        _ => PrismStatus::parse(&live.record.state),
    };
    live.record.state = state.as_str().into();
    live.record.bytes_done = snapshot.downloaded as i64;
    live.record.total_bytes = snapshot.total.map(|t| t as i64);
    if let Some(name) = snapshot.file_name.as_deref().filter(|n| !n.is_empty()) {
        live.record.file_name = name.to_string();
    }
    live.view.bytes_done = snapshot.downloaded as f64;
    live.view.total_bytes = snapshot.total.map(|t| t as f64);
    live.view.speed_bps = snapshot.speed as f64;
    live.view.eta_secs = snapshot.eta.map(|e| e.as_secs_f64());
    live.view.active_connections = snapshot.active_connections;
    live.view.segments = view_segments(snapshot);
}

impl PrismManager {
    /// A manager whose yt-dlp/ffmpeg live in `tools_dir`.
    pub fn new(
        tools_dir: PathBuf,
        store: Arc<dyn PrismStorePort>,
        proxy: ProxyResolver,
        sink: ProgressSink,
    ) -> Self {
        let config = EngineConfig {
            user_agent: format!("Zephium/{}", env!("CARGO_PKG_VERSION")),
            temp_suffix: ".zephiumpart".into(),
            ..EngineConfig::default()
        };
        Self {
            inner: Arc::new(Inner {
                engine: Engine::new(config),
                video: VideoService::new(
                    tools_dir,
                    media::video_options(None, &PrismSettings::default()),
                ),
                store,
                proxy,
                sink,
                jobs: Mutex::new(HashMap::new()),
                loaded: Mutex::new(std::collections::HashSet::new()),
                fallback: std::sync::OnceLock::new(),
                network: std::sync::OnceLock::new(),
            }),
        }
    }

    pub fn settings(&self, profile: ProfileId) -> PrismSettings {
        self.inner.settings(profile)
    }

    pub fn save_settings(&self, profile: ProfileId, settings: PrismSettings) -> bool {
        let settings = settings.clamped();
        let Some(doc) = settings.to_stored() else {
            return false;
        };
        if !self.inner.store.save_settings(profile, &doc) {
            return false;
        }
        let rate = settings.speed_limit_bytes();
        let connections = settings.max_connections as u8;
        for live in self.inner.jobs().values() {
            if live.profile == profile {
                if let Some(Control::File(handle)) = &live.control {
                    handle.set_speed_limit(rate);
                    handle.set_connections(connections);
                }
            }
        }
        self.inner.pump(profile);
        true
    }

    /// Every job of the Space, newest first.
    pub fn list(&self, profile: ProfileId) -> Vec<PrismJobView> {
        self.inner.ensure_loaded(profile);
        let mut views: Vec<PrismJobView> = self
            .inner
            .jobs()
            .values()
            .filter(|l| l.profile == profile)
            .map(|l| l.view.clone())
            .collect();
        views.sort_by(|a, b| {
            b.created_at
                .total_cmp(&a.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        views
    }

    fn admit(
        &self,
        profile: ProfileId,
        record: PrismJobRecord,
        start: Start,
    ) -> Result<PrismJobView, PrismRefusal> {
        self.inner.ensure_loaded(profile);
        if self.inner.jobs().len() >= MAX_LIVE_JOBS {
            return Err(PrismRefusal::Capacity);
        }
        if !self.inner.persist(profile, &record) {
            return Err(PrismRefusal::Store);
        }
        let mut view = view_of(profile, &record);
        if let Start::Media(start) = &start {
            view.sign_in = start.sign_in;
        }
        self.inner.jobs().insert(
            record.id.clone(),
            Live {
                profile,
                record,
                view: view.clone(),
                start: Some(start),
                control: None,
            },
        );
        self.inner.emit(view.clone());
        self.inner.pump(profile);
        Ok(self
            .inner
            .jobs()
            .get(&view.id)
            .map_or(view, |l| l.view.clone()))
    }

    /// Queues a file download for the Space.
    pub fn start_file(
        &self,
        profile: ProfileId,
        start: FileStart,
    ) -> Result<PrismJobView, PrismRefusal> {
        let url = validate_url(start.url.as_str())?;
        let page = start.page.as_ref();
        if page.is_some() && !is_public_https(&url) {
            return Err(UrlRefusal::NotPublic.into());
        }
        let name = start
            .file_name
            .as_deref()
            .map(safe_file_name)
            .unwrap_or_else(|| {
                safe_file_name(
                    url.path_segments()
                        .and_then(|mut s| s.next_back())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("download"),
                )
            });
        let record = PrismJobRecord {
            id: ulid::Ulid::new().to_string(),
            kind: "file".into(),
            url: url.to_string(),
            file_name: name,
            dir: start.dir.to_string_lossy().into_owned(),
            state: PrismStatus::Queued.as_str().into(),
            bytes_done: 0,
            total_bytes: None,
            media_site: page.and_then(|p| p.site).map(|s| s.as_str().into()),
            thumbnail_url: None,
            page_title: page
                .and_then(|p| p.title.as_ref())
                .map(|t| t.chars().take(300).collect()),
            format_preset: page.map(|p| stored_source(p.kind, start.referer.as_deref())),
            error_code: None,
            checkpoint: None,
            created_at: now_secs(),
            updated_at: 0,
        };
        self.admit(profile, record, Start::File(FileStart { url, ..start }))
    }

    /// Queues one file the fallback API named for a post of `site`: a file
    /// download, shown with the post's site, title and thumbnail and marked
    /// as the fallback's.
    pub fn start_fallback_file(
        &self,
        profile: ProfileId,
        start: FileStart,
        site: MediaSite,
        title: Option<String>,
        thumbnail: Option<String>,
    ) -> Result<PrismJobView, PrismRefusal> {
        let url = validate_url(start.url.as_str())?;
        let name = start
            .file_name
            .as_deref()
            .map(safe_file_name)
            .unwrap_or_else(|| safe_file_name("download"));
        let record = PrismJobRecord {
            id: ulid::Ulid::new().to_string(),
            kind: "fallback".into(),
            url: url.to_string(),
            file_name: name,
            dir: start.dir.to_string_lossy().into_owned(),
            state: PrismStatus::Queued.as_str().into(),
            bytes_done: 0,
            total_bytes: None,
            media_site: Some(site.as_str().into()),
            thumbnail_url: thumbnail.filter(|t| crate::thumbnail::thumbnail_url(t).is_some()),
            page_title: title.map(|t| t.chars().take(300).collect()),
            format_preset: None,
            error_code: None,
            checkpoint: None,
            created_at: now_secs(),
            updated_at: 0,
        };
        self.admit(profile, record, Start::File(FileStart { url, ..start }))
    }

    /// Queues a media download (yt-dlp) for the Space.
    pub fn start_media(
        &self,
        profile: ProfileId,
        start: MediaStart,
    ) -> Result<PrismJobView, PrismRefusal> {
        let url = validate_url(start.url.as_str())?;
        let title = start
            .page_title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| t.chars().take(300).collect::<String>());
        let record = PrismJobRecord {
            id: ulid::Ulid::new().to_string(),
            kind: "media".into(),
            url: url.to_string(),
            file_name: safe_file_name(title.as_deref().unwrap_or("video")),
            dir: start.dir.to_string_lossy().into_owned(),
            state: PrismStatus::Queued.as_str().into(),
            bytes_done: 0,
            total_bytes: None,
            media_site: Some(media_site(&url).as_str().into()),
            thumbnail_url: start.thumbnail_url.clone(),
            page_title: title,
            format_preset: Some(start.preset.as_str().into()),
            error_code: None,
            checkpoint: None,
            created_at: now_secs(),
            updated_at: 0,
        };
        self.admit(profile, record, Start::Media(MediaStart { url, ..start }))
    }

    /// Queues songs to look up by name, in order, at most
    /// [`MAX_LOOKUP_TRACKS`]; each is a job of its own. Several songs of an
    /// album or a playlist go to a folder of its name in `base`. Answers with
    /// the ones queued, and refuses only when none was.
    pub fn start_audio(
        &self,
        profile: ProfileId,
        base: &Path,
        batch: &AudioBatch,
    ) -> Result<Vec<PrismJobView>, PrismRefusal> {
        let preset = batch.preset;
        if !preset.is_audio() || batch.tracks.is_empty() {
            return Err(PrismRefusal::Lookup);
        }
        let dir = batch.dir(base);
        let room = file_room(&dir);
        // Ids of one batch rise, so the queue keeps the playlist's order.
        let mut ids = ulid::Generator::new();
        let created_at = now_secs();
        let mut queued = Vec::new();
        for track in batch.tracks.iter().take(MAX_LOOKUP_TRACKS) {
            let Some(url) = track.search_url() else {
                continue;
            };
            let file_name = self.inner.free_name(&dir, track.file_name(preset, room));
            let record = PrismJobRecord {
                id: ids
                    .generate()
                    .unwrap_or_else(|_| ulid::Ulid::new())
                    .to_string(),
                kind: AUDIO_KIND.into(),
                url: url.to_string(),
                file_name: file_name.clone(),
                dir: dir.to_string_lossy().into_owned(),
                state: PrismStatus::Queued.as_str().into(),
                bytes_done: 0,
                total_bytes: None,
                // Where the song was named; `url` says where its audio is
                // looked for.
                media_site: Some(MediaSite::Spotify.as_str().into()),
                thumbnail_url: None,
                page_title: Some(track.label()),
                format_preset: Some(preset.as_str().into()),
                error_code: None,
                checkpoint: None,
                created_at,
                updated_at: 0,
            };
            let start = AudioStart {
                track: track.clone(),
                dir: dir.clone(),
                preset,
                file_name,
            };
            match self.admit(profile, record, Start::Audio(start)) {
                Ok(job) => queued.push(job),
                Err(refusal) if queued.is_empty() => return Err(refusal),
                Err(_) => break,
            }
        }
        if queued.is_empty() {
            return Err(PrismRefusal::Lookup);
        }
        Ok(queued)
    }

    pub fn pause(&self, profile: ProfileId, id: &str) -> Result<(), PrismRefusal> {
        self.inner.ensure_loaded(profile);
        let mut jobs = self.inner.jobs();
        let live = jobs
            .get_mut(id)
            .filter(|l| l.profile == profile)
            .ok_or(PrismRefusal::Unknown)?;
        match &live.control {
            Some(Control::File(handle)) => {
                handle.request_pause();
                Ok(())
            }
            // yt-dlp keeps its own `.part` files: cancelling it is a pause.
            Some(Control::Media(token)) => {
                token.cancel();
                live.record.state = PrismStatus::Paused.as_str().into();
                Ok(())
            }
            None if live.record.state == PrismStatus::Queued.as_str() => {
                live.record.state = PrismStatus::Paused.as_str().into();
                drop(jobs);
                self.inner.update(profile, id, true, |_| {});
                Ok(())
            }
            None => Err(PrismRefusal::WrongState),
        }
    }

    /// Puts a paused or failed job back in the queue.
    /// Lets the host say what of the network a site may have minded.
    pub fn set_network_watch(&self, watch: NetworkWatch) {
        let _ = self.inner.network.set(watch);
    }

    /// The video a stopped job is about, and whether the person had asked
    /// for the sign-in with it. None for one that needs none, or runs.
    pub fn signs_in_again(&self, profile: ProfileId, id: &str) -> Option<(Url, bool)> {
        self.inner.ensure_loaded(profile);
        let jobs = self.inner.jobs();
        let live = jobs.get(id).filter(|l| l.profile == profile)?;
        let stopped = live.control.is_none()
            && matches!(
                PrismStatus::parse(&live.record.state),
                PrismStatus::Paused | PrismStatus::Failed
            );
        if !stopped || live.record.kind != "media" {
            return None;
        }
        let asked = matches!(&live.start, Some(Start::Media(start)) if start.sign_in_asked);
        Some((validate_url(&live.record.url).ok()?, asked))
    }

    /// The jobs [`Self::resume_all`] would start.
    pub fn resumable(&self, profile: ProfileId) -> Vec<String> {
        self.inner.ensure_loaded(profile);
        self.inner
            .jobs()
            .values()
            .filter(|l| {
                l.profile == profile
                    && l.control.is_none()
                    && matches!(
                        PrismStatus::parse(&l.record.state),
                        PrismStatus::Paused | PrismStatus::Failed
                    )
            })
            .map(|l| l.record.id.clone())
            .collect()
    }

    pub fn resume(&self, profile: ProfileId, id: &str) -> Result<(), PrismRefusal> {
        self.resume_with(profile, id, None)
    }

    /// Starts a stopped job again; a video's with the sign-in `fresh` holds
    /// in place of the one it was first asked for with.
    pub fn resume_with(
        &self,
        profile: ProfileId,
        id: &str,
        fresh: Option<FreshSignIn>,
    ) -> Result<(), PrismRefusal> {
        self.inner.ensure_loaded(profile);
        let refusal = {
            let mut jobs = self.inner.jobs();
            let live = jobs
                .get_mut(id)
                .filter(|l| l.profile == profile)
                .ok_or(PrismRefusal::Unknown)?;
            let status = PrismStatus::parse(&live.record.state);
            if live.control.is_some()
                || !matches!(status, PrismStatus::Paused | PrismStatus::Failed)
            {
                Some(PrismRefusal::WrongState)
            } else {
                if live.start.is_none() {
                    live.start = restart_of(&live.record);
                }
                if let (Some(Start::Media(start)), Some(fresh)) = (&mut live.start, fresh) {
                    start.cookies = fresh.cookies;
                    // A closed tab names no browser; the last one named holds.
                    start.user_agent = fresh.user_agent.or(start.user_agent.take());
                    start.sign_in = fresh.state;
                    live.view.sign_in = fresh.state;
                }
                if live.start.is_none() {
                    Some(PrismRefusal::WrongState)
                } else {
                    None
                }
            }
        };
        if let Some(refusal) = refusal {
            return Err(refusal);
        }
        self.inner.update(profile, id, true, |l| {
            l.record.state = PrismStatus::Queued.as_str().into();
            l.record.error_code = None;
        });
        self.inner.pump(profile);
        Ok(())
    }

    pub fn cancel(&self, profile: ProfileId, id: &str) -> Result<(), PrismRefusal> {
        self.inner.ensure_loaded(profile);
        let running = {
            let jobs = self.inner.jobs();
            let live = jobs
                .get(id)
                .filter(|l| l.profile == profile)
                .ok_or(PrismRefusal::Unknown)?;
            match &live.control {
                Some(Control::File(handle)) => {
                    handle.cancel(true);
                    true
                }
                Some(Control::Media(token)) => {
                    token.cancel();
                    true
                }
                None => false,
            }
        };
        if !running {
            self.inner.update(profile, id, true, |l| {
                if !PrismStatus::parse(&l.record.state).is_finished() {
                    l.record.state = PrismStatus::Cancelled.as_str().into();
                }
                l.record.checkpoint = None;
                l.start = None;
            });
        }
        Ok(())
    }

    /// Forgets a finished job (the file stays where it is).
    pub fn remove(&self, profile: ProfileId, id: &str) -> Result<(), PrismRefusal> {
        self.inner.ensure_loaded(profile);
        {
            let jobs = self.inner.jobs();
            let live = jobs
                .get(id)
                .filter(|l| l.profile == profile)
                .ok_or(PrismRefusal::Unknown)?;
            if live.control.is_some() {
                return Err(PrismRefusal::WrongState);
            }
        }
        self.inner.store.delete(profile, id);
        self.inner.jobs().remove(id);
        Ok(())
    }

    pub fn clear_finished(&self, profile: ProfileId) -> usize {
        self.inner.ensure_loaded(profile);
        self.inner.jobs().retain(|_, l| {
            l.profile != profile || !PrismStatus::parse(&l.record.state).is_finished()
        });
        self.inner.store.clear_finished(profile)
    }

    pub fn pause_all(&self, profile: ProfileId) {
        for id in self.ids(profile) {
            let _ = self.pause(profile, &id);
        }
    }

    pub fn resume_all(&self, profile: ProfileId) {
        for id in self.ids(profile) {
            let _ = self.resume(profile, &id);
        }
    }

    fn ids(&self, profile: ProfileId) -> Vec<String> {
        self.inner.ensure_loaded(profile);
        self.inner
            .jobs()
            .values()
            .filter(|l| l.profile == profile)
            .map(|l| l.record.id.clone())
            .collect()
    }

    /// The job's file, when it completed.
    pub fn completed_path(&self, profile: ProfileId, id: &str) -> Option<PathBuf> {
        let jobs = self.inner.jobs();
        let live = jobs.get(id).filter(|l| l.profile == profile)?;
        (live.record.state == PrismStatus::Completed.as_str())
            .then(|| PathBuf::from(&live.record.dir).join(&live.record.file_name))
    }

    /// Drops every in-memory job of a Space that is being deleted, stopping
    /// running ones; the store purges the rows with the Space.
    pub fn forget_space(&self, profile: ProfileId) {
        let mut jobs = self.inner.jobs();
        for live in jobs.values().filter(|l| l.profile == profile) {
            match &live.control {
                Some(Control::File(handle)) => handle.cancel(false),
                Some(Control::Media(token)) => token.cancel(),
                None => {}
            }
        }
        jobs.retain(|_, l| l.profile != profile);
        self.inner
            .loaded
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&profile);
    }

    /// Stops every running job, keeping checkpoints, before the app exits.
    pub fn shutdown(&self) {
        for live in self.inner.jobs().values() {
            match &live.control {
                Some(Control::File(handle)) => handle.request_pause(),
                Some(Control::Media(token)) => token.cancel(),
                None => {}
            }
        }
    }
}

/// Start parameters rebuilt from a stored record (after a restart there are
/// no cookies; the Space's proxy is resolved again at launch).
fn restart_of(record: &PrismJobRecord) -> Option<Start> {
    let url = validate_url(&record.url).ok()?;
    let dir = PathBuf::from(&record.dir);
    let preset: VideoPreset = record
        .format_preset
        .as_deref()
        .and_then(VideoPreset::parse)
        .unwrap_or_default();
    if record.kind == AUDIO_KIND {
        Some(Start::Audio(AudioStart {
            track: AudioTrack::from_label(record.page_title.as_deref()?)?,
            dir,
            preset,
            file_name: safe_file_name(&record.file_name),
        }))
    } else if record.kind == "media" {
        Some(Start::Media(MediaStart {
            url,
            dir,
            preset,
            page_title: record.page_title.clone(),
            thumbnail_url: record.thumbnail_url.clone(),
            cookies: None,
            sign_in: None,
            sign_in_asked: false,
            user_agent: None,
            subtitles: false,
            // Who named it is not kept, so it is held to the stricter rule.
            from_page: true,
        }))
    } else {
        let site = record.media_site.as_deref().and_then(MediaSite::parse);
        let source = record.format_preset.as_deref().and_then(parse_source);
        Some(Start::File(FileStart {
            url,
            dir,
            file_name: Some(record.file_name.clone()),
            cookies: None,
            referer: source.as_ref().and_then(|(_, referer)| referer.clone()),
            user_agent: None,
            page: source.map(|(kind, _)| PageSource {
                kind,
                site,
                title: record.page_title.clone(),
                alternate: None,
            }),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lookup::{lookup_tracks, AudioCollection, CollectionType};
    use crate::proxy::PrismProxy;
    use crate::store::MemoryStore;

    fn manager(tools: &Path, max_concurrent: u32) -> (PrismManager, Arc<MemoryStore>, ProfileId) {
        let store = Arc::new(MemoryStore::default());
        let manager = PrismManager::new(
            tools.to_path_buf(),
            store.clone(),
            Arc::new(|_| PrismProxy::system()),
            Arc::new(|_| {}),
        );
        let profile = ProfileId::generate();
        assert!(manager.save_settings(
            profile,
            PrismSettings {
                max_concurrent,
                ..PrismSettings::default()
            }
        ));
        (manager, store, profile)
    }

    fn songs(count: usize) -> Vec<AudioTrack> {
        let titles: Vec<String> = (0..count).map(|i| format!("Song {i:03}")).collect();
        titles
            .iter()
            .filter_map(|t| AudioTrack::new("Artist", t))
            .collect()
    }

    fn batch(preset: VideoPreset, tracks: &[AudioTrack]) -> AudioBatch {
        AudioBatch {
            preset,
            tracks: tracks.to_vec(),
            collection: None,
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn songs_named_on_spotify_say_so_and_are_never_a_video() {
        let root = tempfile::tempdir().unwrap();
        let (manager, store, profile) = manager(root.path(), 1);
        let jobs = manager
            .start_audio(profile, root.path(), &batch(VideoPreset::M4a, &songs(1)))
            .unwrap();
        assert_eq!(jobs[0].media_site, Some(MediaSite::Spotify));
        assert!(jobs[0].is_audio());
        // The audio itself is looked for on YouTube.
        assert!(jobs[0].url.starts_with("https://www.youtube.com/results?"));
        assert_eq!(
            store.list(profile)[0].media_site.as_deref(),
            Some("spotify")
        );
        assert_eq!(
            manager.list(profile)[0].media_site,
            Some(MediaSite::Spotify)
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_page_named_file_keeps_its_source_and_tries_its_alternate_once() {
        let root = tempfile::tempdir().unwrap();
        let (manager, store, profile) = manager(root.path(), 1);
        let preview = "https://preview.invalid/a.jpg?width=640";
        let job = manager
            .start_file(
                profile,
                FileStart {
                    url: "https://original.invalid/a.jpg".parse().unwrap(),
                    dir: root.path().to_path_buf(),
                    file_name: Some("a.jpg".into()),
                    cookies: None,
                    referer: Some("https://www.reddit.com/r/x/".into()),
                    user_agent: None,
                    page: Some(PageSource {
                        kind: prism_engine::PageFile::Image,
                        site: Some(MediaSite::Reddit),
                        title: None,
                        alternate: Some(preview.parse().unwrap()),
                    }),
                },
            )
            .unwrap();
        let Some(Start::File(again)) = restart_of(&store.list(profile)[0]) else {
            panic!("a file");
        };
        assert_eq!(again.referer.as_deref(), Some("https://www.reddit.com/"));
        let page = again.page.expect("still page-named");
        assert_eq!(page.kind, prism_engine::PageFile::Image);
        assert_eq!(page.site, Some(MediaSite::Reddit));

        let next = manager.inner.take_alternate(&job.id).expect("the preview");
        assert_eq!(next.url.as_str(), preview);
        assert!(next.page.is_some(), "held to the same rules");
        assert!(manager.inner.take_alternate(&job.id).is_none());
        assert_eq!(manager.list(profile)[0].url, preview);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_albums_songs_are_kept_together_through_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("AC-DC - Back in Black");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("Artist - Song 000.mp3"), b"mine").unwrap();
        let (manager, store, profile) = manager(root.path(), 1);
        let album = AudioBatch {
            collection: Some(AudioCollection {
                name: "Back in Black".into(),
                artist: Some("AC/DC".into()),
                kind: CollectionType::Album,
            }),
            ..batch(VideoPreset::Mp3_320k, &songs(3))
        };
        let jobs = manager.start_audio(profile, root.path(), &album).unwrap();
        // Numbered against what the folder already has, not against the base.
        assert_eq!(jobs[0].file_name, "Artist - Song 000 (1).mp3");
        assert_eq!(jobs[1].file_name, "Artist - Song 001.mp3");
        for record in store.list(profile) {
            assert_eq!(Path::new(&record.dir), folder);
            let Some(Start::Audio(start)) = restart_of(&record) else {
                panic!("a song restarts as a song");
            };
            assert_eq!(start.dir, folder);
        }
        let one = AudioBatch {
            tracks: songs(1),
            ..album
        };
        let jobs = manager.start_audio(profile, root.path(), &one).unwrap();
        assert_eq!(Path::new(&jobs[0].dir), root.path());
    }

    // The runtime never gets to poll the spawned jobs, so what was launched
    // stays running and the rest stays queued.
    #[tokio::test(flavor = "current_thread")]
    async fn a_playlist_queues_in_order_within_the_concurrency_limit() {
        let root = tempfile::tempdir().unwrap();
        let (manager, store, profile) = manager(root.path(), 2);
        let jobs = manager
            .start_audio(
                profile,
                root.path(),
                &batch(VideoPreset::Mp3_320k, &songs(5)),
            )
            .unwrap();
        assert_eq!(jobs.len(), 5);
        let records = store.list(profile);
        let titles: Vec<_> = records
            .iter()
            .filter_map(|r| r.page_title.clone())
            .collect();
        assert_eq!(titles[0], "Artist - Song 000");
        assert_eq!(titles[4], "Artist - Song 004");
        assert!(records.windows(2).all(|w| w[0].id < w[1].id));
        let states: Vec<_> = records.iter().map(|r| r.state.as_str()).collect();
        assert_eq!(states, ["probing", "probing", "queued", "queued", "queued"]);
        for record in &records {
            assert_eq!(record.dir, root.path().to_string_lossy());
            assert!(!record.url.contains("spotify"));
        }
        // Another Space sees none of it.
        assert!(manager.list(ProfileId::generate()).is_empty());
        // A queued song pauses and resumes like any other job.
        manager.pause(profile, &records[4].id).unwrap();
        assert_eq!(store.list(profile)[4].state, "paused");
        manager.resume(profile, &records[4].id).unwrap();
        assert_eq!(store.list(profile)[4].state, "queued");
        manager.cancel(profile, &records[4].id).unwrap();
        assert_eq!(store.list(profile)[4].state, "cancelled");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_batch_is_capped_and_needs_songs_and_an_audio_format() {
        let root = tempfile::tempdir().unwrap();
        let (manager, _, profile) = manager(root.path(), 1);
        let start = |preset, tracks: &[AudioTrack]| {
            manager
                .start_audio(profile, root.path(), &batch(preset, tracks))
                .map(|jobs| jobs.len())
        };
        assert_eq!(start(VideoPreset::M4a, &songs(80)), Ok(MAX_LOOKUP_TRACKS));
        assert_eq!(start(VideoPreset::M4a, &[]), Err(PrismRefusal::Lookup));
        assert_eq!(
            start(VideoPreset::BestMp4_1080p, &songs(1)),
            Err(PrismRefusal::Lookup)
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn songs_never_overwrite_a_file_or_each_other() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("A - B.mp3"), b"mine").unwrap();
        let (manager, _, profile) = manager(root.path(), 1);
        let track = lookup_tracks([("A", "B")]);
        let name = || {
            manager
                .start_audio(profile, root.path(), &batch(VideoPreset::Mp3_320k, &track))
                .unwrap()[0]
                .file_name
                .clone()
        };
        assert_eq!(name(), "A - B (1).mp3");
        assert_eq!(name(), "A - B (2).mp3");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_stored_song_restarts_as_the_same_search() {
        let root = tempfile::tempdir().unwrap();
        let (manager, store, profile) = manager(root.path(), 1);
        let track = lookup_tracks([("The 1975", "About You")]);
        manager
            .start_audio(profile, root.path(), &batch(VideoPreset::M4a, &track))
            .unwrap();
        let Some(Start::Audio(start)) = restart_of(&store.list(profile)[0]) else {
            panic!("a song restarts as a song");
        };
        assert_eq!(start.track, track[0]);
        assert_eq!(start.preset, VideoPreset::M4a);
        assert_eq!(start.file_name, "The 1975 - About You.m4a");
    }

    fn manager_in(root: &Path) -> PrismManager {
        PrismManager::new(
            root.join("tools"),
            Arc::new(crate::store::MemoryStore::default()),
            Arc::new(|_| crate::proxy::PrismProxy::system()),
            Arc::new(|_| {}),
        )
    }

    fn video(root: &Path, url: &str) -> MediaStart {
        MediaStart {
            url: Url::parse(url).unwrap(),
            dir: root.to_path_buf(),
            preset: VideoPreset::default(),
            page_title: None,
            thumbnail_url: None,
            cookies: None,
            sign_in: Some(SignInUse::Off),
            sign_in_asked: false,
            user_agent: Some("Mozilla/5.0 tab".into()),
            subtitles: false,
            from_page: true,
        }
    }

    #[tokio::test]
    async fn starting_again_takes_the_sign_in_as_it_is_now() {
        let root = tempfile::tempdir().unwrap();
        let manager = manager_in(root.path());
        let (space, other) = (ProfileId::generate(), ProfileId::generate());
        let start = video(root.path(), "https://www.youtube.com/watch?v=abc");
        let job = manager.start_media(space, start).unwrap();
        assert_eq!(job.sign_in, Some(SignInUse::Off));
        // Without its tools it soon fails.
        let failed = || {
            manager
                .list(space)
                .into_iter()
                .find(|j| j.id == job.id && j.status == PrismStatus::Failed)
        };
        for _ in 0..200 {
            if failed().is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(failed().is_some());
        assert_eq!(manager.resumable(space), vec![job.id.clone()]);
        let (url, asked) = manager.signs_in_again(space, &job.id).unwrap();
        assert_eq!(url.host_str(), Some("www.youtube.com"));
        assert!(!asked);
        // Another Space neither sees it nor starts it.
        assert!(manager.signs_in_again(other, &job.id).is_none());
        assert!(manager.resume_with(other, &job.id, None).is_err());

        let fresh = FreshSignIn {
            cookies: Some("LOGIN_INFO=new".into()),
            user_agent: None,
            state: Some(SignInUse::Sent),
        };
        manager.resume_with(space, &job.id, Some(fresh)).unwrap();
        let jobs = manager.inner.jobs();
        let live = jobs.get(&job.id).unwrap();
        let Some(Start::Media(start)) = &live.start else {
            panic!("a video")
        };
        assert_eq!(start.cookies.as_deref(), Some("LOGIN_INFO=new"));
        assert_eq!(start.user_agent.as_deref(), Some("Mozilla/5.0 tab"));
        assert_eq!(live.view.sign_in, Some(SignInUse::Sent));
    }

    #[tokio::test]
    async fn the_network_is_looked_at_only_once_a_site_turned_one_away() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let root = tempfile::tempdir().unwrap();
        let manager = manager_in(root.path());
        let looked = Arc::new(AtomicU32::new(0));
        let count = looked.clone();
        manager.set_network_watch(Arc::new(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            NetworkSeen {
                vpn: Some("Cloudflare WARP".into()),
                proxy: false,
            }
        }));
        let space = ProfileId::generate();
        let probe = |code, detail: &str| crate::media::ProbeFailure {
            reason: crate::media::MediaRefusal::Failed,
            code,
            detail: Some(detail.into()),
        };
        for code in [
            None,
            Some(PrismErrorCode::ToolFailed),
            Some(PrismErrorCode::Drm),
        ] {
            let help = manager
                .help_with_probe(space, &probe(code, "x"), Some(SignInUse::Sent))
                .await;
            assert_eq!(help, None);
        }
        assert_eq!(looked.load(Ordering::SeqCst), 0);
        let code = Some(PrismErrorCode::SignInCheck);
        let twice = format!("reload ({}: not a bot)", prism_video::SIGNED_OUT_RETRY);
        for (said, sent, told) in [
            ("not a bot", Some(SignInUse::Sent), Some(SignInUse::Sent)),
            (
                twice.as_str(),
                Some(SignInUse::Sent),
                Some(SignInUse::Rejected),
            ),
            ("not a bot", None, None),
        ] {
            let help = manager
                .help_with_probe(space, &probe(code, said), sent)
                .await
                .unwrap();
            assert_eq!(help.vpn.as_deref(), Some("Cloudflare WARP"));
            assert_eq!(help.sign_in, told);
        }
        assert_eq!(looked.load(Ordering::SeqCst), 3);
    }
}
