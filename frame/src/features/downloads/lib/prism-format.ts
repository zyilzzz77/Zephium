import type {
  PrismErrorCode,
  PrismJobView,
  PrismSegmentView,
  PrismStatus,
  VideoPreset,
} from "$shared/ipc/bindings";
import * as m from "$shared/i18n/messages";
import { formatDownloadBytes } from "$domain/downloads";
import { formatTimeLeft } from "./transfer";

/** Bytes as a short size ("12.4 MB"). */
export const formatBytes = (bytes: number) => formatDownloadBytes(String(Math.round(bytes)));

export type PrismFilter = "all" | "active" | "media" | "files" | "paused";

export const PRISM_FILTERS: readonly PrismFilter[] = ["all", "active", "media", "files", "paused"];

const RUNNING = new Set<PrismStatus>([
  "queued",
  "probing",
  "downloading",
  "downloading_video",
  "downloading_audio",
  "merging",
  "converting",
  "finalizing",
]);

export const VIDEO_PRESETS: readonly VideoPreset[] = [
  "best_mp4_2160p",
  "best_mp4_1080p",
  "mp4_720p",
  "mp4_480p",
];
export const AUDIO_PRESETS: readonly VideoPreset[] = ["mp3_320k", "mp3_192k", "m4a"];

export const isRunning = (job: PrismJobView) => RUNNING.has(job.status);

export function matchesFilter(job: PrismJobView, filter: PrismFilter): boolean {
  switch (filter) {
    case "active":
      return RUNNING.has(job.status);
    case "media":
      return job.kind === "media";
    case "files":
      return job.kind === "file";
    case "paused":
      return job.status === "paused";
    default:
      return true;
  }
}

export function matchesSearch(job: PrismJobView, query: string): boolean {
  const needle = query.trim().toLocaleLowerCase();
  if (!needle) return true;
  return [job.file_name, job.page_title ?? "", job.url].some((field) =>
    field.toLocaleLowerCase().includes(needle),
  );
}

export function filterCounts(jobs: readonly PrismJobView[]): Record<PrismFilter, number> {
  const counts: Record<PrismFilter, number> = { all: 0, active: 0, media: 0, files: 0, paused: 0 };
  for (const job of jobs) {
    for (const filter of PRISM_FILTERS) if (matchesFilter(job, filter)) counts[filter] += 1;
  }
  return counts;
}

const GROUPS = ["active", "paused", "today", "earlier"] as const;
export type PrismGroup = { key: (typeof GROUPS)[number]; jobs: PrismJobView[] };

/** The list as it reads down the page: what is running, what waits for the
 *  person, then the rest by the day it began. Each keeps the jobs' order. */
export function groupJobs(jobs: readonly PrismJobView[], now: Date): PrismGroup[] {
  const midnight = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime() / 1000;
  const keyOf = (job: PrismJobView): PrismGroup["key"] => {
    if (isRunning(job)) return "active";
    if (job.status === "paused") return "paused";
    return (job.created_at ?? 0) >= midnight ? "today" : "earlier";
  };
  return GROUPS.map((key) => ({ key, jobs: jobs.filter((job) => keyOf(job) === key) })).filter(
    (group) => group.jobs.length > 0,
  );
}

/** Share done in `0..=1`, or `undefined` while the size is unknown. */
export function jobProgress(job: PrismJobView): number | undefined {
  if (job.status === "completed") return 1;
  const total = job.total_bytes ?? 0;
  if (total <= 0) return undefined;
  return Math.min(1, Math.max(0, (job.bytes_done ?? 0) / total));
}

/** Combined share done of every running job with a known size. */
export function combinedProgress(jobs: readonly PrismJobView[]): number | undefined {
  let done = 0;
  let total = 0;
  for (const job of jobs) {
    if (!RUNNING.has(job.status) || !job.total_bytes) continue;
    done += Math.min(job.bytes_done ?? 0, job.total_bytes);
    total += job.total_bytes;
  }
  return total > 0 ? done / total : undefined;
}

export function formatDuration(seconds: number | null | undefined): string | null {
  if (seconds === null || seconds === undefined || !Number.isFinite(seconds) || seconds < 0)
    return null;
  const whole = Math.round(seconds);
  const h = Math.floor(whole / 3600);
  const min = Math.floor((whole % 3600) / 60);
  const s = String(whole % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(min).padStart(2, "0")}:${s}` : `${min}:${s}`;
}

function formatSpeed(bps: number | null | undefined): string | null {
  if (!bps || bps <= 0 || !Number.isFinite(bps)) return null;
  return `${formatBytes(bps)}/s`;
}

const STATUS: Record<PrismStatus, () => string> = {
  queued: m.prism_status_queued,
  probing: m.prism_status_probing,
  downloading: m.prism_status_downloading,
  downloading_video: m.prism_status_downloading_video,
  downloading_audio: m.prism_status_downloading_audio,
  merging: m.prism_status_merging,
  converting: m.prism_status_converting,
  finalizing: m.prism_status_finalizing,
  paused: m.prism_status_paused,
  completed: m.prism_status_completed,
  failed: m.prism_status_failed,
  cancelled: m.prism_status_cancelled,
};

const ERRORS: Record<PrismErrorCode, () => string> = {
  network: m.prism_error_network,
  server: m.prism_error_server,
  forbidden: m.prism_error_forbidden,
  authentication: m.prism_error_authentication,
  link_expired: m.prism_error_link_expired,
  not_a_file: m.prism_error_not_a_file,
  integrity: m.prism_error_integrity,
  disk_full: m.prism_error_disk_full,
  storage: m.prism_error_storage,
  tools_missing: m.prism_error_tools_missing,
  tool_failed: m.prism_error_tool_failed,
  unsupported: m.prism_error_unsupported,
  drm: m.prism_error_drm,
  internal: m.prism_error_internal,
};

const PRESETS: Record<VideoPreset, () => string> = {
  best_mp4_2160p: m.prism_preset_best_mp4_2160p,
  best_mp4_1080p: m.prism_preset_best_mp4_1080p,
  mp4_720p: m.prism_preset_mp4_720p,
  mp4_480p: m.prism_preset_mp4_480p,
  mp3_320k: m.prism_preset_mp3_320k,
  mp3_192k: m.prism_preset_mp3_192k,
  m4a: m.prism_preset_m4a,
};

const statusLabel = (status: PrismStatus) => STATUS[status]();
const errorLabel = (code: PrismErrorCode) => ERRORS[code]();
export const presetLabel = (preset: VideoPreset) => PRESETS[preset]();
export const isAudioPreset = (preset: VideoPreset) => AUDIO_PRESETS.includes(preset);

/** The metadata line under a job's name. */
export function jobLine(job: PrismJobView): string {
  if (job.status === "failed" && job.error) return errorLabel(job.error);
  const total = job.total_bytes ?? 0;
  const done = job.bytes_done ?? 0;
  const parts: string[] = [];
  if (job.status === "completed") {
    parts.push(statusLabel(job.status));
    if (total || done) parts.push(formatBytes(total || done));
  } else {
    if (total > 0) parts.push(`${formatBytes(done)} / ${formatBytes(total)}`);
    else if (done > 0) parts.push(formatBytes(done));
    // The bar already says a plain download is under way; any other step, or
    // one with no number yet, is named.
    if (job.status !== "downloading" || !parts.length) parts.unshift(statusLabel(job.status));
    if (isRunning(job)) {
      const speed = formatSpeed(job.speed_bps);
      if (speed) parts.push(speed);
      if (job.eta_secs && job.eta_secs > 0 && Number.isFinite(job.eta_secs))
        parts.push(m.prism_eta({ time: formatTimeLeft(job.eta_secs) }));
    }
  }
  // Spotify names a song; its audio is found on YouTube.
  if (job.media_site === "spotify") parts.push(m.prism_via_youtube());
  return parts.join(" · ");
}

export type SegmentSlice = { left: number; width: number; filled: number; status: string };

/** Segments as shares of the file, for the connection strip. */
export function segmentSlices(
  segments: readonly PrismSegmentView[],
  total: number | null,
): SegmentSlice[] {
  const size = total ?? 0;
  if (size <= 0) return [];
  return segments
    .filter((s) => s.start !== null && s.end !== null && (s.end ?? 0) > (s.start ?? 0))
    .map((s) => {
      const start = s.start ?? 0;
      const end = Math.min(s.end ?? 0, size);
      const pos = Math.min(Math.max(s.pos ?? start, start), end);
      return {
        left: start / size,
        width: Math.max(0, end - start) / size,
        filled: end > start ? (pos - start) / (end - start) : 0,
        status: s.status,
      };
    });
}

const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });

/** The last `keep` folders of a path, so its own name is what stays in view.
 *  A longer one loses its middle, by whole characters: an emoji never splits. */
export function shortFolder(path: string, keep: number, max = 40): string {
  const separator = path.includes("\\") ? "\\" : "/";
  const parts = path.split(separator).filter(Boolean);
  const shown = parts.length > keep ? parts.slice(-keep).join(separator) : path;
  const letters = [...graphemes.segment(shown)].map((part) => part.segment);
  if (letters.length <= max) return shown;
  const head = Math.ceil((max - 1) / 2);
  return `${letters.slice(0, head).join("")}…${letters.slice(head + 1 - max).join("")}`;
}
