import * as m from "$shared/i18n/messages";
import {
  commands,
  type AudioLookupView,
  type AudioTrackView,
  type DetectedMediaView,
  type MediaProbeView,
  type MediaRefusal,
  type PrismJobAction,
  type PrismFallbackRefusal,
  type PrismJobView,
  type DownloadErrorHelp,
  type PrismErrorCode,
  type PrismNotice,
  type PrismSettings,
  type PrismStartResult,
  type ToolInstallProgress,
  type ToolsView,
  type VideoPreset,
} from "$shared/ipc/bindings";
import { events } from "$shared/ipc/native-events";
import { cachedThumbnail } from "./thumbnails";

/** Jobs of the shown Space, keyed by id, plus its preferences. */
let jobs = $state<Record<string, PrismJobView>>({});
let settings = $state<PrismSettings | null>(null);
let spaceName = $state("");
let spaceId = $state<string | null>(null);
/** Job events of other Spaces are not this list's. */
let spaceProfile: string | null = null;
/** Each Space's preferences as native last gave them: what the next save
 *  changes, whichever Space is shown by then. */
const savedSettings: Record<string, PrismSettings | undefined> = {};
/** Saves run one at a time, each over the one before it. */
let saving: Promise<unknown> = Promise.resolve();
let savesWaiting = 0;
let savesDone = 0;
let folder = $state<string | null>(null);
let loading = $state(false);
let failed = $state(false);

let tools = $state<ToolsView | null>(null);
let toolsInstalling = $state(false);
let toolsFailed = $state(false);
let toolsProgress = $state<ToolInstallProgress | null>(null);

/** Videos the page of each tab shows. */
const detected = $state<Record<string, DetectedMediaView[]>>({});
/** The video, or the songs to look up, the Quality Picker is open for. */
let picker = $state<{
  tabId: string | null;
  media: DetectedMediaView;
  lookup: AudioLookupView | null;
} | null>(null);
let notice = $state<{
  message: string;
  tone: "neutral" | "success" | "danger";
  jobId: string | null;
} | null>(null);

/** The tabs each Space last showed, to tell a closed tab from one in a Space
 *  that is not shown. */
const spaceTabs: Record<string, readonly string[] | undefined> = {};

let stops: Array<() => void> = [];
let initialized = false;

const FAILURES = new Set<PrismNotice["kind"]>([
  "refused",
  "fallback_failed",
  "fallback_off",
  "video_unsupported",
  "image_forbidden",
  "image_not_an_image",
  "image_failed",
]);
const FINISHED = new Set(["completed", "failed", "cancelled"]);
const MEDIA_SITES: Record<string, () => string> = {
  youtube: () => "YouTube",
  tiktok: () => "TikTok",
  instagram: () => "Instagram",
  facebook: () => "Facebook",
  spotify: () => "Spotify",
  threads: () => "Threads",
  x: () => "X",
  reddit: () => "Reddit",
  video: m.prism_site_video,
};

export const siteName = (site: string | null | undefined) =>
  site ? (MEDIA_SITES[site]?.() ?? m.prism_site_video()) : m.prism_site_video();

const isFinished = (job: PrismJobView) => FINISHED.has(job.status);

function noticeFor(payload: PrismNotice): string {
  const site = siteName(payload.site);
  const name = payload.title ?? "";
  switch (payload.kind) {
    case "media_started":
      return m.prism_notice_media_started({ site });
    case "audio_started":
      // Spotify only names a song; its audio is looked for on YouTube.
      return payload.site === "spotify" && payload.title
        ? m.prism_notice_audio_finding({ name: payload.title })
        : m.prism_notice_audio_started({ site });
    case "file_taken_over":
      return m.prism_notice_file_taken_over({ name: payload.title ?? "" });
    case "sign_in_unread":
      return m.prism_notice_sign_in_unread();
    case "needs_tools":
      return m.prism_notice_needs_tools();
    case "fallback_started":
      return m.prism_notice_fallback_started({ site });
    case "fallback_failed":
      return m.prism_notice_fallback_failed({ site });
    case "fallback_off":
      return m.prism_notice_fallback_off({ site });
    case "post_started":
      return m.prism_notice_post_started({ name, site });
    case "post_partial":
      return m.prism_notice_post_partial({
        saved: payload.counts?.saved ?? 0,
        total: payload.counts?.total ?? 0,
        site,
      });
    case "video_unsupported":
      return m.prism_notice_video_unsupported({ site });
    case "image_started":
      return m.prism_notice_image_started({ name });
    case "image_forbidden":
      return m.prism_notice_image_forbidden({ name });
    case "image_not_an_image":
      return m.prism_notice_image_not_an_image({ name });
    case "image_inline":
      return m.prism_notice_image_inline();
    case "image_failed":
      return m.prism_notice_image_failed();
    default:
      return m.prism_notice_refused();
  }
}

function listen<T>(
  event: { listen: (f: (e: { payload: T }) => void) => Promise<() => void> },
  handler: (payload: T) => void,
) {
  let live = true;
  void event
    .listen(({ payload }) => handler(payload))
    .then((stop) => {
      if (live) stops.push(stop);
      else stop();
    });
  stops.push(() => {
    live = false;
  });
}

/** Native keeps the picker's tab loaded: a download reads its Space's cookies
 *  through it. */
function reportPicker() {
  void commands.prismPickerTab(picker?.tabId ?? null).catch(() => false);
}

function showPicker(next: typeof picker) {
  picker = next;
  reportPicker();
}

function applyStart(result: PrismStartResult): boolean {
  if (result.kind === "started") {
    jobs[result.job.id] = result.job;
    return true;
  }
  if (result.kind === "needs_tools") {
    notice = { message: m.prism_notice_needs_tools(), tone: "neutral", jobId: null };
    return true;
  }
  notice = { message: m.prism_notice_refused(), tone: "danger", jobId: null };
  return false;
}

export const prism = {
  jobs: () =>
    Object.values(jobs).toSorted(
      (a, b) => (b.created_at ?? 0) - (a.created_at ?? 0) || a.id.localeCompare(b.id),
    ),
  settings: () => settings,
  spaceName: () => spaceName,
  spaceId: () => spaceId,
  folder: () => folder,
  loading: () => loading,
  failed: () => failed,
  tools: () => tools,
  toolsInstalling: () => toolsInstalling,
  toolsFailed: () => toolsFailed,
  toolsProgress: () => toolsProgress,
  detected: (tabId: string | null | undefined) => (tabId ? (detected[tabId] ?? []) : []),
  picker: () => picker,
  notice: () => notice,

  /** Subscribes to native events once for the chrome's lifetime. */
  init() {
    if (initialized) return;
    initialized = true;
    reportPicker();
    listen(events.prismJobChanged, ({ job }) => {
      if (spaceProfile !== null && job.storage_profile === spaceProfile) jobs[job.id] = job;
    });
    listen(events.prismToolsChanged, (payload) => {
      if (payload.status) tools = payload.status;
      toolsInstalling = payload.installing;
      toolsFailed = payload.failed;
      toolsProgress = payload.progress;
    });
    listen(events.prismMediaDetected, ({ tab_id, media }) => {
      if (media.length) detected[tab_id] = media;
      else delete detected[tab_id];
    });
    listen(events.prismPickerRequested, ({ tab_id, media, lookup }) => {
      showPicker({ tabId: tab_id, media, lookup: lookup ?? null });
    });
    listen(events.prismNotice, (payload) => {
      notice = {
        message: noticeFor(payload),
        tone: FAILURES.has(payload.kind) ? "danger" : "neutral",
        jobId: payload.job_id,
      };
    });
  },

  /** Forgets what closed tabs showed. Only the shown Space's tabs are known,
   *  so a tab of another Space is judged once that Space is back. */
  followTabs(space: string | null | undefined, open: readonly string[]) {
    if (!space) return;
    for (const id of spaceTabs[space] ?? []) {
      if (!open.includes(id)) delete detected[id];
    }
    spaceTabs[space] = open;
  },

  dispose() {
    for (const stop of stops) stop();
    stops = [];
    initialized = false;
  },

  async load(space: string | null = null) {
    loading = true;
    const savesBefore = savesDone;
    try {
      const view = await commands.prismDownloadsList(space);
      failed = view === null;
      if (view) {
        spaceId = view.space_id;
        spaceProfile = view.storage_profile;
        spaceName = view.space_name;
        // A list read around a save may still hold what the save replaced.
        const settled = savesWaiting === 0 && savesDone === savesBefore;
        const saved = settled ? undefined : savedSettings[view.space_id];
        savedSettings[view.space_id] = saved ?? view.settings;
        settings = saved ?? view.settings;
        folder = view.folder;
        jobs = Object.fromEntries(view.jobs.map((job) => [job.id, job]));
      }
    } catch {
      failed = true;
    } finally {
      loading = false;
    }
    void this.refreshTools();
  },

  async refreshTools() {
    try {
      tools = await commands.prismToolsStatus();
    } catch {
      tools = null;
    }
  },

  async installTools() {
    toolsFailed = false;
    toolsInstalling = await commands.prismToolsInstallOrUpdate().catch(() => false);
  },

  /** Updates yt-dlp, or ffmpeg with ffprobe; progress arrives as events. */
  async updateTool(tool: "yt_dlp" | "ffmpeg") {
    toolsFailed = false;
    toolsInstalling = await commands.prismToolUpdate(tool).catch(() => false);
  },

  async startFile(url: string) {
    return applyStart(await commands.prismDownloadStart({ space_id: spaceId, url }));
  },

  async quickMedia(url: string, title: string | null, tabId: string | null = null) {
    return applyStart(
      await commands.prismMediaQuickDownload({
        space_id: null,
        tab_id: tabId,
        url,
        page_title: title,
      }),
    );
  },

  async probe(
    url: string,
    tabId: string | null,
    useSpaceCookies: boolean,
  ): Promise<
    | { probe: MediaProbeView }
    | {
        reason: MediaRefusal;
        detail: string | null;
        error: PrismErrorCode | null;
        help: DownloadErrorHelp | null;
        fallbackAvailable: boolean;
      }
  > {
    const result = await commands.prismMediaProbe({
      space_id: null,
      tab_id: tabId,
      url,
      use_space_cookies: useSpaceCookies,
    });
    return result.kind === "found"
      ? { probe: result.probe }
      : {
          reason: result.reason,
          detail: result.detail,
          error: result.error,
          help: result.help,
          fallbackAvailable: result.fallback_available,
        };
  },

  /** Asks the Space's fallback REST API for a TikTok or Instagram post
   *  yt-dlp could not read; `null` once its files are queued. */
  async tryFallback(url: string, title: string | null): Promise<PrismFallbackRefusal | null> {
    const result = await commands
      .prismFallbackDownload({ space_id: spaceId, url, title })
      .catch(() => ({ kind: "refused" as const, reason: "unreachable" as const }));
    if (result.kind === "started") {
      jobs[result.job.id] = result.job;
      notice = {
        message: m.prism_notice_fallback_started({ site: siteName(result.job.media_site) }),
        tone: "neutral",
        jobId: result.job.id,
      };
      return null;
    }
    return result.reason;
  },

  /** A thumbnail as a `data:` URL, fetched natively (the frame's CSP has no
   *  remote images); `null` when there is none to show. Cached per address. */
  thumbnail(url: string | null | undefined): Promise<string | null> {
    if (!url) return Promise.resolve(null);
    if (url.startsWith("data:")) return Promise.resolve(url);
    return cachedThumbnail(spaceId, url, () =>
      commands.prismThumbnail({ space_id: spaceId, url }).then((data) => data ?? null),
    );
  },

  async downloadMedia(input: {
    url: string;
    tabId: string | null;
    preset: VideoPreset;
    title: string | null;
    thumbnail: string | null;
    subtitles: boolean;
    useSpaceCookies: boolean;
    makeDefault: boolean;
  }) {
    const result = await commands.prismMediaDownload({
      space_id: null,
      tab_id: input.tabId,
      url: input.url,
      preset: input.preset,
      title: input.title,
      thumbnail_url: input.thumbnail,
      subtitles: input.subtitles,
      use_space_cookies: input.useSpaceCookies,
      make_default: input.makeDefault,
    });
    if (result.kind === "started") {
      notice = {
        message:
          result.job.sign_in === "unread"
            ? m.prism_notice_sign_in_unread()
            : m.prism_notice_media_started({ site: siteName(result.job.media_site) }),
        tone: "neutral",
        jobId: result.job.id,
      };
    }
    return applyStart(result);
  },

  /** Queues the songs chosen `from` a page's list: each is looked up by name
   *  and saved as audio, several of them in the list's own folder. */
  async lookUpSongs(tracks: readonly AudioTrackView[], preset: VideoPreset, from: AudioLookupView) {
    const result = await commands.prismAudioLookup({
      space_id: null,
      tracks: [...tracks],
      preset,
      collection: from.collection,
      collection_artist: from.collection_artist,
      collection_type: from.collection_type,
    });
    if (result.kind === "refused") {
      notice = { message: m.prism_notice_refused(), tone: "danger", jobId: null };
      return false;
    }
    if (result.kind === "needs_tools") {
      notice = { message: m.prism_notice_needs_tools_audio(), tone: "neutral", jobId: null };
      return true;
    }
    for (const job of result.jobs) jobs[job.id] = job;
    notice = {
      message: m.prism_notice_lookup_started({ count: String(result.jobs.length) }),
      tone: "neutral",
      jobId: result.jobs[0]?.id ?? null,
    };
    return true;
  },

  async act(id: string, action: PrismJobAction) {
    const ok = await commands
      .prismDownloadAction({ space_id: spaceId, id, action })
      .catch(() => false);
    if (ok && action === "remove") delete jobs[id];
    return ok;
  },

  /** Opens the folder the shown Space's downloads are saved in. */
  async openFolder() {
    const ok = await commands.prismOpenFolder(spaceId).catch(() => false);
    if (!ok) notice = { message: m.prism_open_folder_failed(), tone: "danger", jobId: null };
    return ok;
  },

  async bulk(action: "pause_all" | "resume_all" | "clear_finished") {
    const ok = await commands.prismDownloadsBulk(spaceId, action).catch(() => false);
    if (ok && action === "clear_finished") {
      for (const job of Object.values(jobs)) if (isFinished(job)) delete jobs[job.id];
    }
    return ok;
  },

  /** Saves a change to the shown Space's preferences, over whatever the
   *  saves before it left. The fallback key is only ever sent here, typed:
   *  `key` replaces the stored one, `keepKey: false` with no key forgets it,
   *  and the native side never sends it back. */
  saveSettings(
    change: Partial<PrismSettings>,
    fallbackKey: { key: string | null; keepKey: boolean } = {
      key: null,
      keepKey: true,
    },
  ): Promise<boolean> {
    const space = spaceId;
    if (space === null) return Promise.resolve(false);
    savesWaiting += 1;
    const save = saving.then(async () => {
      const current = savedSettings[space];
      const saved = current
        ? await commands
            .prismSettingsSave(
              space,
              { ...current, ...change },
              fallbackKey.key,
              fallbackKey.keepKey,
            )
            .catch(() => null)
        : null;
      if (saved) savedSettings[space] = saved;
      savesWaiting -= 1;
      savesDone += 1;
      // While a later change waits, its control already shows it. After the
      // last, a fresh copy also puts back a control whose change was refused.
      const latest = savedSettings[space];
      if (savesWaiting === 0 && spaceId === space && latest) settings = { ...latest };
      return saved !== null;
    });
    saving = save;
    return save;
  },

  /** `saveSettings` for a control with no place of its own to say it failed. */
  async changeSettings(change: Partial<PrismSettings>) {
    const saved = await this.saveSettings(change);
    if (!saved) notice = { message: m.prism_settings_failed(), tone: "danger", jobId: null };
    return saved;
  },

  openPicker(
    media: DetectedMediaView,
    tabId: string | null,
    lookup: AudioLookupView | null = null,
  ) {
    showPicker({ tabId, media, lookup });
  },
  closePicker() {
    if (picker !== null) showPicker(null);
  },
  dismissNotice() {
    notice = null;
  },
};
