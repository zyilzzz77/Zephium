import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import type { MediaProbeView, PrismJobView, PrismSettings } from "$shared/ipc/bindings";
import "$styles/global.css";
import QualityPicker from "../components/QualityPicker.svelte";
import PrismDownloads from "../components/PrismDownloads.svelte";
import PrismChrome from "../components/PrismChrome.svelte";
import { prism } from "../lib/prism.svelte";

type Listener = (event: { payload: unknown }) => void;
const native = vi.hoisted(() => ({
  listeners: new Map<string, Listener>(),
  tools: vi.fn(),
  install: vi.fn(),
  probe: vi.fn(),
  download: vi.fn(),
  lookup: vi.fn(),
  list: vi.fn(),
  action: vi.fn(),
  bulk: vi.fn(),
  start: vi.fn(),
  quick: vi.fn(),
  save: vi.fn(),
  thumbnail: vi.fn(),
  cuts: vi.fn(async (_key: string, _cuts: unknown[]) => true),
}));

vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    prismPickerTab: () => Promise.resolve(true),
    airspaceCuts: native.cuts,
    prismToolsStatus: native.tools,
    prismToolsInstallOrUpdate: native.install,
    prismMediaProbe: native.probe,
    prismMediaDownload: native.download,
    prismAudioLookup: native.lookup,
    prismDownloadsList: native.list,
    prismDownloadAction: native.action,
    prismDownloadsBulk: native.bulk,
    prismDownloadStart: native.start,
    prismMediaQuickDownload: native.quick,
    prismSettingsSave: native.save,
    prismThumbnail: native.thumbnail,
  });
});
vi.mock("$shared/ipc/native-events", () => {
  const event = (name: string) => ({
    listen: (listener: Listener) => {
      native.listeners.set(name, listener);
      return Promise.resolve(() => native.listeners.delete(name));
    },
  });
  return {
    events: {
      prismJobChanged: event("job"),
      prismToolsChanged: event("tools"),
      prismMediaDetected: event("media"),
      prismPickerRequested: event("picker"),
      prismNotice: event("notice"),
    },
  };
});

const ready = {
  ready: true,
  yt_dlp: { available: true, managed: true, version: "2026.11.01" },
  ffmpeg: { available: true, managed: true, version: "7.1" },
  ffprobe: { available: true, managed: true, version: "7.1" },
};
const missing = {
  ...ready,
  ready: false,
  yt_dlp: { available: false, managed: true, version: null },
};
const settings: PrismSettings = {
  max_connections: 8,
  max_concurrent: 3,
  speed_limit_kib: 0,
  accelerate_browser_downloads: true,
  accelerate_min_mib: 8,
  default_video_quality: "best_mp4_1080p",
  auto_download_on_button_click: true,
  use_space_cookies_for_media: true,
  youtube_space_cookies: false,
  floating_button: true,
  image_button_search: true,
  image_button_web: false,
  subtitles: false,
};
const probe: MediaProbeView = {
  url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
  title: "A very good video",
  site: "youtube",
  uploader: "Channel",
  duration_secs: 212,
  thumbnail_url: null,
  has_subtitles: true,
  choices: [
    {
      id: "137",
      audio: false,
      label: "1080p",
      detail: "",
      height: 1080,
      est_bytes: 52_428_800,
      container: "mp4",
    },
  ],
};
const job = (patch: Partial<PrismJobView>): PrismJobView => ({
  id: "01J0000000000000000000000A",
  kind: "file",
  url: "https://example.com/setup.exe",
  file_name: "setup.exe",
  dir: "C:\\Downloads",
  status: "downloading",
  bytes_done: 50,
  total_bytes: 200,
  speed_bps: 1024,
  eta_secs: 12,
  active_connections: 4,
  segments: [
    { start: 0, end: 100, pos: 40, status: "active" },
    { start: 100, end: 200, pos: 110, status: "active" },
  ],
  storage_profile: "01J000000000000000000000SP",
  media_site: null,
  thumbnail_url: null,
  page_title: null,
  format_preset: null,
  error: null,
  error_detail: null,
  error_help: null,
  sign_in: null,
  created_at: 2,
  ...patch,
});

const media = {
  url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
  site: "youtube" as const,
  title: "A very good video",
  thumbnail_url: null,
};

beforeEach(() => {
  native.list.mockResolvedValue({
    space_id: "01J000000000000000000000S1",
    space_name: "Work",
    storage_profile: "01J000000000000000000000SP",
    settings,
    jobs: [],
    folder: "C:\\Users\\me\\Downloads",
  });
  native.tools.mockResolvedValue(ready);
  native.probe.mockResolvedValue({ kind: "found", probe });
  native.install.mockResolvedValue(true);
  native.action.mockResolvedValue(true);
  native.bulk.mockResolvedValue(true);
  native.thumbnail.mockResolvedValue(null);
  prism.init();
});

afterEach(() => {
  prism.closePicker();
  prism.dismissNotice();
  prism.dispose();
  native.listeners.clear();
  vi.clearAllMocks();
});

test("the picker reads qualities and downloads the chosen preset", async () => {
  await prism.load();
  native.download.mockResolvedValue({ kind: "started", job: job({ kind: "media" }) });
  render(QualityPicker);
  prism.openPicker(media, "tab-1");
  await expect.element(page.getByRole("dialog", { name: "Download video" })).toBeVisible();
  await expect.element(page.getByText(/^~\d/).first()).toBeVisible();
  expect(native.probe).toHaveBeenCalledWith({
    space_id: null,
    tab_id: "tab-1",
    url: media.url,
    // Public YouTube videos read best signed out.
    use_space_cookies: false,
  });
  await userEvent.click(page.getByRole("radio", { name: "MP4, 720p" }));
  await userEvent.click(page.getByRole("button", { name: "Download", exact: true }));
  expect(native.download).toHaveBeenCalledWith(
    expect.objectContaining({ url: media.url, preset: "mp4_720p", make_default: false }),
  );
  await expect
    .element(page.getByRole("dialog", { name: "Download video" }))
    .not.toBeInTheDocument();
});

test("the picker offers audio presets and the default option", async () => {
  await prism.load();
  native.download.mockResolvedValue({ kind: "started", job: job({ kind: "media" }) });
  render(QualityPicker);
  prism.openPicker(media, null);
  await userEvent.click(page.getByRole("radio", { name: "Audio" }));
  await expect.element(page.getByRole("radio", { name: "MP3, 320 kbps" })).toBeChecked();
  await userEvent.click(page.getByRole("checkbox", { name: "Use for one-click Download" }));
  await userEvent.click(page.getByRole("button", { name: "Download", exact: true }));
  expect(native.download).toHaveBeenCalledWith(
    expect.objectContaining({ preset: "mp3_320k", make_default: true }),
  );
});

test("missing tools show the install banner and reading continues once installed", async () => {
  native.tools.mockResolvedValue(missing);
  await prism.load();
  render(QualityPicker);
  prism.openPicker(media, null);
  await userEvent.click(page.getByRole("button", { name: "Install media tools" }));
  expect(native.install).toHaveBeenCalledOnce();
  expect(native.probe).not.toHaveBeenCalled();
  native.listeners.get("tools")?.({
    payload: { status: ready, progress: null, installing: false, failed: false },
  });
  await expect.poll(() => native.probe.mock.calls.length).toBe(1);
  await expect.element(page.getByText("Install media tools")).not.toBeInTheDocument();
});

test("a protected video is refused with a reason", async () => {
  native.probe.mockResolvedValue({ kind: "refused", reason: "drm" });
  await prism.load();
  render(QualityPicker);
  prism.openPicker(media, null);
  await expect.element(page.getByRole("alert")).toHaveTextContent("protected");
  await expect.element(page.getByRole("button", { name: "Download", exact: true })).toBeDisabled();
});

test("the manager lists the Space's jobs with counts, filters and actions", async () => {
  native.list.mockResolvedValue({
    space_id: "01J000000000000000000000S1",
    space_name: "Work",
    storage_profile: "01J000000000000000000000SP",
    settings,
    folder: null,
    jobs: [
      job({}),
      job({
        id: "b",
        kind: "media",
        status: "completed",
        file_name: "clip.mp4",
        page_title: "Clip",
        media_site: "youtube",
        segments: [],
      }),
      job({ id: "c", status: "failed", error: "network", file_name: "big.iso", segments: [] }),
    ],
  });
  render(PrismDownloads, { profile: "01J000000000000000000000SP" });
  await expect.element(page.getByText("Downloads in Work")).toBeVisible();
  await expect.element(page.getByRole("radio", { name: "All 3" })).toBeVisible();
  await expect
    .element(page.getByRole("progressbar", { name: "Connections of setup.exe" }))
    .toBeVisible();

  await userEvent.click(page.getByRole("button", { name: "Pause setup.exe" }));
  expect(native.action).toHaveBeenCalledWith({
    space_id: "01J000000000000000000000S1",
    id: "01J0000000000000000000000A",
    action: "pause",
  });
  await userEvent.click(page.getByRole("button", { name: "Retry big.iso" }));
  expect(native.action).toHaveBeenLastCalledWith(
    expect.objectContaining({ id: "c", action: "resume" }),
  );

  await userEvent.click(page.getByRole("radio", { name: "Media 1" }));
  await expect.element(page.getByText("Clip")).toBeVisible();
  await expect.element(page.getByText("setup.exe")).not.toBeInTheDocument();

  await userEvent.click(page.getByRole("button", { name: "Pause all" }));
  expect(native.bulk).toHaveBeenCalledWith("01J000000000000000000000S1", "pause_all");
});

test("the manager starts a pasted file link, and a video link one-click", async () => {
  native.start.mockResolvedValue({ kind: "started", job: job({ id: "n" }) });
  native.quick.mockResolvedValue({ kind: "needs_tools" });
  render(PrismDownloads, { profile: "01J000000000000000000000SP" });
  const field = page.getByRole("textbox", { name: "Link to download" });
  await userEvent.fill(field, "https://example.com/big.zip");
  await userEvent.click(page.getByRole("button", { name: "Download", exact: true }));
  expect(native.start).toHaveBeenCalledWith({
    space_id: "01J000000000000000000000S1",
    url: "https://example.com/big.zip",
  });
  await userEvent.fill(field, "https://youtu.be/dQw4w9WgXcQ");
  await userEvent.click(page.getByRole("button", { name: "Download", exact: true }));
  expect(native.quick).toHaveBeenCalledWith(
    expect.objectContaining({ url: "https://youtu.be/dQw4w9WgXcQ" }),
  );
});

test("job events of another Space never enter this Space's list", async () => {
  render(PrismDownloads, { profile: "01J000000000000000000000SP" });
  await expect.element(page.getByText("Downloads in Work")).toBeVisible();
  native.listeners.get("job")?.({
    payload: {
      job: job({ id: "x", file_name: "other.zip", storage_profile: "01J00000000000000000OTHER0" }),
    },
  });
  native.listeners.get("job")?.({
    payload: { job: job({ id: "y", file_name: "mine.zip" }) },
  });
  await expect.element(page.getByText("mine.zip")).toBeVisible();
  await expect.element(page.getByText("other.zip")).not.toBeInTheDocument();
});

const PIXEL =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

test("the picker shows the thumbnail fetched natively, never the remote address", async () => {
  native.thumbnail.mockResolvedValue(PIXEL);
  native.probe.mockResolvedValue({
    kind: "found",
    probe: { ...probe, thumbnail_url: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg" },
  });
  await prism.load();
  render(QualityPicker);
  prism.openPicker(media, "tab-1");
  await expect
    .poll(() => document.querySelector(".quality-picker img")?.getAttribute("src"))
    .toBe(PIXEL);
  expect(native.thumbnail).toHaveBeenCalledWith({
    space_id: "01J000000000000000000000S1",
    url: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg",
  });
  expect(document.querySelector('img[src^="https:"]')).toBeNull();
});

test("Instagram, TikTok and Facebook read with the Space's sign-in by default", async () => {
  await prism.load();
  render(QualityPicker);
  for (const site of ["instagram", "tiktok", "facebook"] as const) {
    native.probe.mockClear();
    const url = `https://www.${site}.com/p/abc${site}`;
    prism.openPicker({ url, site, title: null, thumbnail_url: null }, "tab-2");
    await expect.poll(() => native.probe.mock.calls.length).toBe(1);
    expect(native.probe).toHaveBeenCalledWith(
      expect.objectContaining({ url, use_space_cookies: true }),
    );
    prism.closePicker();
  }
});

test("a failed read says what the video tool said and can be tried again", async () => {
  native.probe.mockResolvedValue({
    kind: "refused",
    reason: "failed",
    detail: "[youtube] dQw4w9WgXcQ: Requested format is not available",
  });
  await prism.load();
  render(QualityPicker);
  prism.openPicker(media, null);
  const alert = page.getByRole("alert");
  await expect.element(alert).toHaveTextContent("Requested format is not available");
  await expect.element(page.getByText("Reading available qualities")).not.toBeInTheDocument();
  native.probe.mockResolvedValue({ kind: "found", probe });
  await userEvent.click(page.getByRole("button", { name: "Try again" }));
  await expect.poll(() => native.probe.mock.calls.length).toBe(2);
  await expect.element(page.getByRole("alert")).not.toBeInTheDocument();
});

test("a failed job keeps the tool's own words behind Detail", async () => {
  native.list.mockResolvedValue({
    space_id: "01J000000000000000000000S1",
    space_name: "Work",
    storage_profile: "01J000000000000000000000SP",
    settings,
    folder: null,
    jobs: [
      job({
        id: "f",
        kind: "media",
        status: "failed",
        error: "tool_failed",
        error_detail: "HTTP Error 403: Forbidden",
        file_name: "clip.mp4",
        segments: [],
      }),
    ],
  });
  render(PrismDownloads, { profile: "01J000000000000000000000SP" });
  const words = page.getByText("HTTP Error 403: Forbidden");
  await expect.element(words).not.toBeVisible();
  await page.getByText("Detail", { exact: true }).click();
  await expect.element(words).toBeVisible();
});

test("the start notice's Open Downloads hands over to the Downloads page", async () => {
  const onopen = vi.fn();
  render(PrismChrome, { onopen });
  native.listeners.get("notice")?.({
    payload: { kind: "media_started", site: "youtube", title: "Clip", job_id: "j" },
  });
  await userEvent.click(page.getByRole("button", { name: "Open Downloads" }));
  expect(onopen).toHaveBeenCalledOnce();
});

test("a TikTok photo post with no fallback API says how to save it", async () => {
  render(PrismChrome, { onopen: vi.fn() });
  native.listeners.get("notice")?.({
    payload: { kind: "fallback_off", site: "tiktok", title: null, job_id: "j" },
  });
  await expect
    .element(page.getByText(/turn on the fallback API in Settings → Downloads/i))
    .toBeVisible();
  await expect.element(page.getByText(/download button on the TikTok page/)).toBeVisible();
  expect(prism.notice()?.tone).toBe("danger");
});

test.each([
  ["post_partial", "facebook", /^Saving 5 of 12 items from this Facebook post\./, "neutral"],
  ["post_started", "reddit", "Saving My cat from Reddit…", "neutral"],
  ["video_unsupported", "threads", /Threads post aren't supported yet/, "danger"],
  ["image_forbidden", null, /^My cat couldn't be saved: .*\(403\)/, "danger"],
  ["image_not_an_image", null, /isn't an image/, "danger"],
  ["image_inline", null, /choose Save image as/, "neutral"],
] as const)("a %s notice says what happened", (kind, site, message, tone) => {
  render(PrismChrome, { onopen: vi.fn() });
  const counts = kind === "post_partial" ? { saved: 5, total: 12 } : null;
  native.listeners.get("notice")?.({
    payload: { kind, site, title: "My cat", job_id: null, counts },
  });
  expect(prism.notice()?.message).toMatch(message);
  expect(prism.notice()?.tone).toBe(tone);
});

const spotify = {
  url: "https://open.spotify.com/playlist/1",
  site: "spotify" as const,
  title: "Road trip",
  thumbnail_url: null,
};
const single = { collection: null, collection_artist: null, collection_type: null, folder: null };
const roadTrip = {
  collection: "Road trip",
  collection_artist: null,
  collection_type: "playlist" as const,
  folder: "Road trip",
};
const songs = [1, 2, 3].map((i) => ({ artist: `Artist ${i}`, title: `Song ${i}` }));
const started = (count: number) => ({
  kind: "started",
  jobs: songs
    .slice(0, count)
    .map((s, i) => job({ id: `L${i}`, kind: "media", page_title: s.title })),
});

test("a single song opens on Audio and is looked up by name, never read", async () => {
  await prism.load();
  native.lookup.mockResolvedValue(started(1));
  render(QualityPicker);
  native.listeners.get("picker")!({
    payload: {
      tab_id: "tab-1",
      media: { ...spotify, title: "Artist 1 - Song 1" },
      lookup: { ...single, tracks: songs.slice(0, 1), total: 1 },
    },
  });
  await expect.element(page.getByRole("dialog", { name: "Download audio" })).toBeVisible();
  await expect.element(page.getByText("Artist 1 - Song 1")).toBeVisible();
  // Sound is all there is to choose: no Video | Audio switch.
  await expect.element(page.getByRole("radio", { name: "Video" })).not.toBeInTheDocument();
  await expect
    .element(page.getByRole("radio", { name: "Audio", exact: true }))
    .not.toBeInTheDocument();
  await expect.element(page.getByRole("radio", { name: "MP3, 320 kbps" })).toBeChecked();
  await expect.element(page.getByRole("checkbox")).not.toBeInTheDocument();
  await userEvent.click(page.getByRole("button", { name: "Download", exact: true }));
  expect(native.lookup).toHaveBeenCalledWith({
    space_id: null,
    tracks: songs.slice(0, 1),
    preset: "mp3_320k",
    collection: null,
    collection_artist: null,
    collection_type: null,
  });
  expect(native.probe).not.toHaveBeenCalled();
  expect(native.download).not.toHaveBeenCalled();
  await expect
    .element(page.getByRole("dialog", { name: "Download audio" }))
    .not.toBeInTheDocument();
});

test("a playlist queues only the chosen songs in the chosen format", async () => {
  await prism.load();
  native.lookup.mockResolvedValue(started(2));
  render(QualityPicker);
  prism.openPicker(spotify, "tab-1", { ...roadTrip, tracks: songs, total: 214 });
  await expect.element(page.getByText("Songs: 3")).toBeVisible();
  await expect.element(page.getByText(/Showing 3 of 214 songs/)).toBeVisible();
  await userEvent.click(page.getByRole("button", { name: "Deselect all", exact: true }));
  await expect.element(page.getByRole("button", { name: "Download songs (0)" })).toBeDisabled();
  await userEvent.click(page.getByRole("button", { name: "Select all", exact: true }));
  await userEvent.click(page.getByRole("checkbox", { name: "Artist 2 - Song 2" }));
  await userEvent.click(page.getByRole("radio", { name: /M4A/ }));
  await userEvent.click(page.getByRole("button", { name: "Download songs (2)" }));
  expect(native.lookup).toHaveBeenCalledWith({
    space_id: null,
    tracks: [songs[0], songs[2]],
    preset: "m4a",
    collection: "Road trip",
    collection_artist: null,
    collection_type: "playlist",
  });
  expect(prism.jobs()).toHaveLength(2);
  expect(prism.notice()?.message).toBe("Finding songs on YouTube: 2");
});

test("a refused lookup keeps the songs open and says so", async () => {
  await prism.load();
  native.lookup.mockResolvedValue({ kind: "refused" });
  render(QualityPicker);
  prism.openPicker(spotify, null, { ...roadTrip, tracks: songs, total: 3 });
  await userEvent.click(page.getByRole("button", { name: "Download songs (3)" }));
  await expect.element(page.getByRole("dialog", { name: "Download audio" })).toBeVisible();
  expect(prism.notice()?.tone).toBe("danger");
});

test("an album says which folder its songs go to, and hands its names on", async () => {
  await prism.load();
  native.lookup.mockResolvedValue({ kind: "needs_tools" });
  render(QualityPicker);
  const album = {
    collection: "Back/Black",
    collection_artist: "AC/DC",
    collection_type: "album" as const,
    folder: "AC-DC - Back-Black",
  };
  prism.openPicker(spotify, null, { ...album, tracks: songs.slice(0, 2), total: 2 });
  const label = page.getByText("Saves to Downloads\\AC-DC - Back-Black", { exact: true });
  await expect.element(label).toBeVisible();
  await expect.element(label).toHaveAttribute("title", `${prism.folder()}\\AC-DC - Back-Black`);
  // One song of it alone goes to the folder itself.
  await userEvent.click(page.getByRole("checkbox", { name: "Artist 2 - Song 2" }));
  await expect.element(page.getByText("Saves to Downloads", { exact: true })).toBeVisible();
  await userEvent.click(page.getByRole("checkbox", { name: "Artist 2 - Song 2" }));
  await userEvent.click(page.getByRole("button", { name: "Download songs (2)" }));
  expect(native.lookup).toHaveBeenCalledWith({
    space_id: null,
    tracks: songs.slice(0, 2),
    preset: "mp3_320k",
    collection: "Back/Black",
    collection_artist: "AC/DC",
    collection_type: "album",
  });
  // Waiting for the tools, and still about songs.
  expect(prism.notice()?.message).toMatch(/^Install media tools to download this audio/);
});

test("songs that begin once the tools are ready are called audio", () => {
  render(PrismChrome, { onopen: vi.fn() });
  const say = (site: string | null, title: string | null) =>
    native.listeners.get("notice")?.({
      payload: { kind: "audio_started", site, title, job_id: "j" },
    });
  say("spotify", "Road trip");
  expect(prism.notice()?.message).toBe("Finding audio for Road trip on YouTube…");
  say("tiktok", "Clip");
  expect(prism.notice()?.message).toBe("Downloading audio from TikTok…");
  say("spotify", null);
  expect(prism.notice()?.message).toBe("Downloading audio from Spotify…");
});

test("a song found by name says Spotify, and that YouTube has its audio", async () => {
  const song = { kind: "media" as const, page_title: "The 1975 - About You", format_preset: "m4a" };
  native.list.mockResolvedValue({
    space_id: "01J000000000000000000000S1",
    space_name: "Work",
    storage_profile: "01J000000000000000000000SP",
    settings,
    folder: null,
    jobs: [
      job({ ...song, id: "s", media_site: "spotify", status: "downloading_audio" }),
      job({ ...song, id: "y", page_title: "Clip", media_site: "youtube", status: "completed" }),
    ],
  });
  await prism.load();
  render(PrismDownloads);
  const container = document;
  await expect.element(page.getByText("The 1975 - About You")).toBeVisible();
  const badges = [...container.querySelectorAll(".site")].map((el) => el.textContent?.trim());
  expect(badges).toEqual(["Spotify", "YouTube"]);
  const row = container.querySelector("li[data-status='downloading_audio']")!;
  expect(row.textContent).toMatch(/via YouTube/);
  expect(row.textContent).toMatch(/Downloading audio/);
  expect(container.querySelector("li[data-status='completed']")!.textContent).not.toMatch(/via/);
});

test.each([480, 640, 800])(
  "50 songs and a long emoji folder never push Download off the card at %ipx",
  async (height) => {
    const size = [window.innerWidth, window.innerHeight] as const;
    await page.viewport(960, height);
    try {
      native.list.mockResolvedValue({
        space_id: "01J000000000000000000000S1",
        space_name: "Work",
        storage_profile: "01J000000000000000000000SP",
        settings,
        jobs: [],
        folder: "C:\\Users\\somebody-with-a-long-name\\Documents\\Media\\Downloads",
      });
      await prism.load();
      render(QualityPicker);
      const name = "butterfly era 🦋💍🩷💐💃 songs for a very long road trip home";
      const tracks = Array.from({ length: 50 }, (_, i) => ({
        artist: `An artist with quite a long name ${i}`,
        title: `Song${"o".repeat(60)} 🎶 ${i}`,
      }));
      prism.openPicker({ ...spotify, title: name }, null, {
        ...roadTrip,
        collection: name,
        folder: name,
        tracks,
        total: 56,
      });
      const button = page.getByRole("button", { name: "Download songs (50)" });
      await expect.element(button).toBeVisible();
      const card = document.querySelector<HTMLElement>(".quality-picker")!;
      const inside = (node: Element) => {
        const outer = card.getBoundingClientRect();
        const box = node.getBoundingClientRect();
        expect(box.left).toBeGreaterThanOrEqual(outer.left);
        expect(box.right).toBeLessThanOrEqual(outer.right);
        expect(box.top).toBeGreaterThanOrEqual(outer.top);
        expect(box.bottom).toBeLessThanOrEqual(outer.bottom);
      };
      expect(card.getBoundingClientRect().bottom).toBeLessThanOrEqual(height);
      expect(card.scrollWidth).toBeLessThanOrEqual(card.clientWidth);
      inside(button.element());
      inside(card.querySelector(".head")!);
      const body = card.querySelector<HTMLElement>(".body")!;
      expect(body.scrollWidth).toBeLessThanOrEqual(body.clientWidth);
      body.scrollTop = body.scrollHeight;
      inside(button.element());
      // The album's own name stays readable; its ends survive the cut.
      const label = card.querySelector(".folder")!;
      expect(label.textContent).toMatch(/Saves to Downloads\\butterfly.*…/);
      expect(label.textContent).not.toContain("\uFFFD");
      expect(label.getAttribute("title")).toContain(name);
    } finally {
      await page.viewport(...size);
    }
  },
);

const REFUSED = "[youtube] x: Sign in to confirm you’re not a bot. Use --cookies-from-browser";
const turnedAway = (patch: Partial<PrismJobView>) =>
  native.list.mockResolvedValue({
    space_id: "01J000000000000000000000S1",
    space_name: "Work",
    storage_profile: "01J000000000000000000000SP",
    settings,
    folder: null,
    jobs: [
      job({
        id: "f",
        kind: "media",
        status: "failed",
        error: "sign_in_check",
        error_detail: REFUSED,
        media_site: "youtube",
        file_name: "clip.mp4",
        segments: [],
        ...patch,
      }),
    ],
  });

test("a check for bots says what to turn off, and leads to the sign-in", async () => {
  turnedAway({ error_help: { vpn: "Cloudflare WARP", proxy: false, sign_in: "off" } });
  const openSettings = vi.fn();
  render(PrismDownloads, { profile: "01J000000000000000000000SP", openSettings });
  await expect.element(page.getByText(/^Cloudflare WARP is on\. Turn it off/)).toBeVisible();
  await expect.element(page.getByText(/Sign in to YouTube in this Space/)).toBeVisible();
  // yt-dlp's advice for a command line is not the person's.
  await expect.element(page.getByText(REFUSED)).not.toBeVisible();
  await page.getByRole("button", { name: "Open download settings" }).click();
  expect(openSettings).toHaveBeenCalledOnce();
  await page.getByRole("button", { name: /^Retry/ }).click();
  expect(native.action).toHaveBeenCalledWith({
    space_id: expect.anything(),
    id: "f",
    action: "resume",
  });
});

test("a song's failure speaks of the network only", async () => {
  turnedAway({ media_site: "spotify", error_help: { vpn: null, proxy: false, sign_in: null } });
  render(PrismDownloads, { profile: "01J000000000000000000000SP", openSettings: vi.fn() });
  await expect.element(page.getByText(/^If Cloudflare WARP, a VPN/)).toBeVisible();
  await expect.element(page.getByText(/without any sign-in/)).toBeVisible();
  await expect
    .element(page.getByRole("button", { name: "Open download settings" }))
    .not.toBeInTheDocument();
});

test("a download without the sign-in it was to have says so", async () => {
  turnedAway({ status: "downloading", error: null, error_detail: null, sign_in: "unread" });
  render(PrismDownloads, { profile: "01J000000000000000000000SP" });
  await expect.element(page.getByText(/without your YouTube sign-in/)).toBeVisible();
});

test("the picker explains a refused video the same way", async () => {
  native.probe.mockResolvedValue({
    kind: "refused",
    reason: "failed",
    detail: REFUSED,
    error: "sign_in_check",
    help: { vpn: null, proxy: true, sign_in: "unread" },
    fallback_available: false,
  });
  const onsettings = vi.fn();
  render(QualityPicker, { onsettings });
  prism.openPicker(media, "tab");
  await expect.element(page.getByText(/^A proxy is on\./)).toBeVisible();
  await expect.element(page.getByText(/sign-in couldn't be read/)).toBeVisible();
  await expect.element(page.getByText(REFUSED)).not.toBeVisible();
  await page.getByRole("button", { name: "Open download settings" }).click();
  expect(onsettings).toHaveBeenCalledOnce();
});

/** What starts to animate from now on, in the order it does. */
function entrances() {
  const seen: Element[] = [];
  const note = (event: Event) => seen.push(event.target as Element);
  document.addEventListener("animationstart", note);
  onTestFinished(() => document.removeEventListener("animationstart", note));
  return seen;
}

/** The window is cut to the plate and cannot blend: it is whole from its first
 *  frame, and every cut asked for is the box and the corners it has at rest. */
function expectStill(plate: Element, key: string) {
  const style = getComputedStyle(plate);
  expect(plate.getAnimations()).toEqual([]);
  expect([style.animationName, style.opacity, style.scale, style.translate]).toEqual([
    "none",
    "1",
    "none",
    "none",
  ]);
  const { x, y, width, height } = plate.getBoundingClientRect();
  const cuts = native.cuts.mock.calls
    .filter(([name, cut]) => name === key && cut.length > 0)
    .map(([, cut]) => cut);
  expect(cuts.length).toBeGreaterThan(0);
  const radius = Number.parseFloat(style.borderTopLeftRadius);
  for (const cut of cuts) expect(cut).toEqual([{ x, y, width, height, radius }]);
}

test("the picker stands still while its parts arrive, and they arrive once", async () => {
  let answer = (_: unknown) => {};
  native.probe.mockReturnValue(new Promise((resolve) => (answer = resolve)));
  await prism.load();
  render(QualityPicker);
  const seen = entrances();
  prism.openPicker(media, null);
  const dialog = page.getByRole("dialog", { name: "Download video" });
  await expect.element(dialog).toBeVisible();
  const plate = dialog.element();
  const parts = [...plate.children];
  const entered = () => seen.filter((node) => node === plate || node.parentElement === plate);
  await vi.waitFor(() => expect(entered()).toEqual(parts));

  // The height of the card follows what was read; its parts do not come again.
  answer({ kind: "found", probe });
  await expect.element(page.getByText(/^~\d/).first()).toBeVisible();
  await userEvent.click(page.getByRole("radio", { name: "Audio" }));
  await expect.element(page.getByRole("radio", { name: "MP3, 320 kbps" })).toBeChecked();
  expect([...plate.children]).toEqual(parts);
  expect(entered()).toEqual(parts);
  prism.closePicker();
  // Gone at once: nothing of it may stay over the page.
  await expect.element(dialog).not.toBeInTheDocument();
  expect(native.cuts).toHaveBeenLastCalledWith("prism-picker", []);
});

test("the picker is cut to its own corners", async () => {
  await prism.load();
  render(QualityPicker);
  prism.openPicker(media, null);
  await expect.element(page.getByText(/^~\d/).first()).toBeVisible();
  const plate = page.getByRole("dialog", { name: "Download video" }).element();
  native.cuts.mockClear();
  // A cut is only sent when it changes.
  (plate as HTMLElement).style.width = "300px";
  await vi.waitFor(() => expectStill(plate, "prism-picker"));
});

test("a notice is cut to its own corners, and so is the one that takes its place", async () => {
  render(PrismChrome, { onopen: () => {} });
  const say = (name: string) =>
    native.listeners.get("notice")?.({
      payload: { kind: "file_taken_over", site: null, title: name, job_id: name },
    });
  for (const name of ["first.zip", "a-second-and-longer-name.zip"]) {
    native.cuts.mockClear();
    say(name);
    await expect.element(page.getByText(name)).toBeVisible();
    await vi.waitFor(() => expectStill(document.querySelector(".ui-toast")!, "prism-toast"));
    expect(native.cuts.mock.lastCall?.[1]).toHaveLength(1);
  }
  native.cuts.mockClear();
  prism.dismissNotice();
  await vi.waitFor(() => expect(native.cuts).toHaveBeenLastCalledWith("prism-toast", []));
  expect(document.querySelector(".ui-toast")).toBeNull();
});
