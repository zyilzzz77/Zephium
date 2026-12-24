import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import type { PrismJobView, PrismSettings } from "$shared/ipc/bindings";
import "$styles/global.css";
import DownloadsList from "../components/DownloadsList.svelte";
import DownloadsToolbar from "../components/DownloadsToolbar.svelte";
import PrismDownloads from "../components/PrismDownloads.svelte";
import { prism } from "../lib/prism.svelte";

type Listener = (event: { payload: unknown }) => void;
const native = vi.hoisted(() => ({
  listeners: new Map<string, Listener>(),
  tools: vi.fn(),
  install: vi.fn(),
  list: vi.fn(),
  action: vi.fn(),
  bulk: vi.fn(),
  thumbnail: vi.fn(),
  openFolder: vi.fn(),
  browser: vi.fn(),
}));

vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    prismPickerTab: () => Promise.resolve(true),
    airspaceCuts: () => Promise.resolve(null as never),
    prismToolsStatus: native.tools,
    prismToolsInstallOrUpdate: native.install,
    prismDownloadsList: native.list,
    prismDownloadAction: native.action,
    prismDownloadsBulk: native.bulk,
    prismThumbnail: native.thumbnail,
    prismOpenFolder: native.openFolder,
    downloadCall: native.browser,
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
      downloadsChanged: event("downloads"),
    },
  };
});

const PROFILE = "01J000000000000000000000SP";
const SPACE = "01J000000000000000000000S1";
const tool = { available: true, managed: true, version: "1" };
const ready = { ready: true, yt_dlp: tool, ffmpeg: tool, ffprobe: tool };
const missing = { ...ready, ready: false, yt_dlp: { ...tool, available: false, version: null } };
const settings = { max_connections: 8, max_concurrent: 3, speed_limit_kib: 0 } as PrismSettings;
const NOW = Date.now() / 1000;
const job = (patch: Partial<PrismJobView>): PrismJobView => ({
  id: "a",
  kind: "file",
  url: "https://example.com/a.bin",
  file_name: "a.bin",
  dir: "C:\\Downloads",
  status: "completed",
  bytes_done: 10,
  total_bytes: 10,
  speed_bps: 0,
  eta_secs: null,
  active_connections: 0,
  segments: [],
  storage_profile: PROFILE,
  media_site: null,
  thumbnail_url: null,
  page_title: null,
  format_preset: null,
  error: null,
  error_detail: null,
  error_help: null,
  sign_in: null,
  via_fallback: false,
  created_at: NOW,
  ...patch,
});
const mixed = [
  job({
    id: "run",
    file_name: "windows-11-insider-preview-image-with-a-very-long-name.iso",
    status: "downloading",
    bytes_done: 1.6 * 1024 ** 3,
    total_bytes: 3.8 * 1024 ** 3,
    speed_bps: 14.8 * 1024 ** 2,
    eta_secs: 120,
  }),
  job({ id: "held", file_name: "held.zip", status: "paused" }),
  job({
    id: "song",
    kind: "media",
    media_site: "spotify",
    page_title: "The 1975 - About You",
    file_name: "The 1975 - About You.mp3",
    format_preset: "mp3_320k",
  }),
  job({ id: "old", file_name: "old.pdf", created_at: NOW - 3 * 86_400 }),
];
const listed = (jobs: PrismJobView[] = mixed) => ({
  space_id: SPACE,
  space_name: "Work",
  storage_profile: PROFILE,
  settings,
  jobs,
  folder: "C:\\Downloads",
});

beforeEach(() => {
  native.list.mockResolvedValue(listed());
  native.tools.mockResolvedValue(ready);
  native.install.mockResolvedValue(true);
  native.action.mockResolvedValue(true);
  native.bulk.mockResolvedValue(true);
  native.thumbnail.mockResolvedValue(null);
  native.openFolder.mockResolvedValue(true);
  native.browser.mockResolvedValue({
    kind: "page",
    entries: [],
    next: null,
    supported: true,
    cleanup: { running: false, error: null },
  });
  prism.init();
});

afterEach(async () => {
  prism.dismissNotice();
  prism.dispose();
  native.listeners.clear();
  vi.clearAllMocks();
  await page.viewport(414, 896);
});

const box = (element: Element) => element.getBoundingClientRect();
const region = (name: string) => page.getByRole("region", { name, exact: true });
/** Every control on one line: their middles sit at the same height. */
function inOneRow(elements: Element[]) {
  const middles = elements.map((element) => box(element).top + box(element).height / 2);
  return Math.max(...middles) - Math.min(...middles) < 2;
}

test("a wide page sets Quick grab beside the speed, about two to one, each on one row", async () => {
  await page.viewport(1200, 800);
  render(PrismDownloads, { profile: PROFILE });
  await expect.element(region("Quick grab")).toBeVisible();
  await expect.element(page.getByText("old.pdf")).toBeVisible();
  const grab = box(region("Quick grab").element());
  const speed = box(region("Total speed").element());
  expect(speed.left).toBeGreaterThan(grab.right);
  expect(speed.top).toBe(grab.top);
  expect(speed.height).toBe(grab.height);
  expect(grab.width / (grab.width + speed.width)).toBeCloseTo(0.65, 1);
  const link = page.getByRole("textbox", { name: "Link to download" });
  expect(
    inOneRow([
      link.element(),
      page.getByRole("button", { name: "Choose quality" }).element(),
      page.getByRole("button", { name: "Download", exact: true }).element(),
    ]),
  ).toBe(true);
  expect(
    inOneRow([
      page.getByRole("radiogroup", { name: "Show downloads" }).element(),
      page.getByRole("searchbox", { name: "Search downloads" }).element(),
      page.getByRole("button", { name: "Pause all" }).element(),
      page.getByRole("button", { name: "Resume all" }).element(),
      page.getByRole("button", { name: "Clear finished" }).element(),
    ]),
  ).toBe(true);
});

// 700px is what a 760px window leaves the list between the page's margins.
test.each([700, 480, 360])(
  "at %ipx the cards stack and nothing runs past the edge",
  async (width) => {
    await page.viewport(width, 800);
    const screen = await render(PrismDownloads, { profile: PROFILE });
    await expect.element(page.getByText("old.pdf")).toBeVisible();
    const grab = box(region("Quick grab").element());
    const speed = box(region("Total speed").element());
    expect(speed.top).toBeGreaterThanOrEqual(grab.bottom);
    expect(speed.width).toBe(grab.width);
    const right = box(screen.container).right;
    for (const element of screen.container.querySelectorAll("section, button, input, li, .name"))
      expect(box(element).right, element.outerHTML.slice(0, 120)).toBeLessThanOrEqual(right + 0.5);
  },
);

test("downloads are grouped: active, paused, today, then earlier", async () => {
  await page.viewport(1200, 800);
  const screen = await render(PrismDownloads, { profile: PROFILE });
  await expect.element(page.getByText("old.pdf")).toBeVisible();
  const groups = [...screen.container.querySelectorAll("[data-group]")].map((group) => [
    group.querySelector("h3")?.textContent?.trim(),
    group.querySelectorAll("li").length,
  ]);
  expect(groups).toEqual([
    ["Active (1)", 1],
    ["Paused (1)", 1],
    ["Today", 1],
    ["Earlier", 1],
  ]);
  const active = screen.container.querySelector("[data-group='active']")!;
  expect(active.querySelector("[role='progressbar']")).not.toBeNull();
  expect(active.textContent).toContain("1.6 GB / 3.8 GB · 14.8 MB/s · 2 min left");
  // A finished row carries no bar, only what can be done with the file.
  const today = screen.container.querySelector("[data-group='today']")!;
  expect(today.querySelector("[role='progressbar']")).toBeNull();
  await userEvent.click(page.getByRole("button", { name: "Open The 1975 - About You" }));
  await userEvent.click(page.getByRole("button", { name: "Show The 1975 - About You in folder" }));
  expect(native.action.mock.calls.map(([input]) => input.action)).toEqual([
    "open_file",
    "show_in_folder",
  ]);
});

test("a download moves to Today as it finishes", async () => {
  const screen = await render(PrismDownloads, { profile: PROFILE });
  await expect.element(page.getByText("Active (1)")).toBeVisible();
  native.listeners.get("job")?.({ payload: { job: { ...mixed[0]!, status: "completed" } } });
  await expect.element(page.getByText("Active (1)")).not.toBeInTheDocument();
  expect(screen.container.querySelectorAll("[data-group='today'] li")).toHaveLength(2);
});

test("the tabs and the search narrow the list together", async () => {
  await page.viewport(1200, 800);
  render(PrismDownloads, { profile: PROFILE });
  for (const name of ["All 4", "Active 1", "Media 1", "Files 3", "Paused 1"])
    await expect.element(page.getByRole("radio", { name, exact: true })).toBeVisible();
  await userEvent.click(page.getByRole("radio", { name: "Files 3" }));
  await expect.element(page.getByText("The 1975 - About You")).not.toBeInTheDocument();
  const search = page.getByRole("searchbox", { name: "Search downloads" });
  await expect.element(search).toHaveAttribute("placeholder", "Search downloads…");
  await userEvent.fill(search, "OLD");
  await expect.element(page.getByText("old.pdf")).toBeVisible();
  await expect.element(page.getByText("held.zip")).not.toBeInTheDocument();
  await userEvent.fill(search, "no such file");
  await expect.element(page.getByText("No downloads match.")).toBeVisible();
});

test("the header says the tools are ready, opens the folder and the settings", async () => {
  await prism.load();
  const openSettings = vi.fn();
  render(DownloadsToolbar, { openSettings });
  await expect.element(page.getByText("Media tools ready")).toBeVisible();
  await userEvent.click(page.getByRole("button", { name: "Open folder" }));
  expect(native.openFolder).toHaveBeenCalledWith(SPACE);
  expect(prism.notice()).toBeNull();
  await userEvent.click(page.getByRole("button", { name: "Download settings" }));
  expect(openSettings).toHaveBeenCalledOnce();
});

test("a folder that cannot be opened says so", async () => {
  await prism.load();
  native.openFolder.mockResolvedValue(false);
  render(DownloadsToolbar, { openSettings: vi.fn() });
  await userEvent.click(page.getByRole("button", { name: "Open folder" }));
  await expect.poll(() => prism.notice()?.tone).toBe("danger");
  expect(prism.notice()?.message).toBe("The downloads folder couldn't be opened.");
});

test("missing tools can be installed from the header", async () => {
  native.tools.mockResolvedValue(missing);
  await prism.load();
  render(DownloadsToolbar, { openSettings: vi.fn() });
  await userEvent.click(page.getByRole("button", { name: "Install media tools" }));
  expect(native.install).toHaveBeenCalledOnce();
  const say = (payload: object) =>
    native.listeners.get("tools")?.({
      payload: { status: null, progress: null, installing: false, failed: false, ...payload },
    });
  say({ installing: true, progress: { tool: "yt-dlp", bytes_done: 1, total_bytes: 2 } });
  await expect.element(page.getByText("Installing yt-dlp…")).toBeVisible();
  await expect
    .element(page.getByRole("button", { name: "Install media tools" }))
    .not.toBeInTheDocument();
  say({ failed: true });
  await expect.element(page.getByText(/Media tools weren't installed/)).toBeVisible();
  await expect.element(page.getByRole("button", { name: "Install media tools" })).toBeVisible();
  say({ status: ready });
  await expect.element(page.getByText("Media tools ready")).toBeVisible();
});

test("a Private Space has no folder of its own to open", async () => {
  await prism.load();
  native.list.mockResolvedValue(null);
  await prism.load();
  render(DownloadsToolbar, { openSettings: vi.fn() });
  await expect.element(page.getByRole("button", { name: "Download settings" })).toBeVisible();
  await expect.element(page.getByRole("button", { name: "Open folder" })).not.toBeInTheDocument();
});

test("the browser's own list stays out of the way until it holds something", async () => {
  await prism.load();
  const screen = await render(DownloadsList, { profile: PROFILE, beneath: true });
  await expect.poll(() => native.browser.mock.calls.length).toBeGreaterThan(0);
  await expect.poll(() => screen.container.textContent?.trim()).toBe("");
  // A Private Space keeps no Prism downloads, so this list speaks for the page.
  native.list.mockResolvedValue(null);
  await prism.load();
  await expect.element(page.getByRole("region", { name: "Browser downloads" })).toBeVisible();
});

/** What a script sets moving from now on; the list's own motion is all of it. */
function moves() {
  const seen: Element[] = [];
  const animate = Element.prototype.animate;
  vi.spyOn(Element.prototype, "animate").mockImplementation(function (this: Element, ...args) {
    seen.push(this);
    return animate.apply(this, args);
  });
  onTestFinished(() => void vi.mocked(Element.prototype.animate).mockRestore());
  return seen;
}
const rowOf = (screen: { container: Element }, id: string) =>
  screen.container.querySelector(`[data-group] [data-motion-key="${id}"]`)!;

test("deleting the last of a group takes its heading, and the groups below close up", async () => {
  await page.viewport(1200, 800);
  const screen = await render(PrismDownloads, { profile: PROFILE });
  await expect.element(page.getByText("old.pdf")).toBeVisible();
  const [above, heading, below] = ["run", "earlier", "old"].map((id) => rowOf(screen, id));
  const [goneHeading, gone] = [rowOf(screen, "today"), rowOf(screen, "song")];
  const from = box(heading!).top;
  const seen = moves();
  await userEvent.click(
    page.getByRole("button", { name: "Remove The 1975 - About You from the list" }),
  );
  await expect.poll(() => seen.length).toBeGreaterThan(0);
  expect(new Set(seen)).toEqual(new Set([heading, below, goneHeading, gone]));
  expect(seen).not.toContain(above);
  // What fades is a picture of the row: out of reach, and in no group.
  expect(gone!.closest("[inert][aria-hidden='true']")).toBe(gone);
  expect(gone!.closest("[data-group]")).toBeNull();
  await expect.poll(() => gone!.isConnected || goneHeading!.isConnected).toBe(false);
  await expect.poll(() => heading!.getAnimations().length).toBe(0);
  expect(box(heading!).top).toBeLessThan(from - 40);
});

test("a finished download slides to its new group", async () => {
  await page.viewport(1200, 800);
  const screen = await render(PrismDownloads, { profile: PROFILE });
  await expect.element(page.getByText("Active (1)")).toBeVisible();
  const seen = moves();
  native.listeners.get("job")?.({ payload: { job: { ...mixed[0]!, status: "completed" } } });
  await expect.element(page.getByText("Active (1)")).not.toBeInTheDocument();
  const moved = rowOf(screen, "run");
  expect(moved.closest("[data-group]")!.getAttribute("data-group")).toBe("today");
  expect(seen).toContain(moved);
});

test("loading, progress, a search, a filter and a new download move nothing", async () => {
  await page.viewport(1200, 800);
  native.list.mockResolvedValueOnce(listed([]));
  await prism.load();
  const seen = moves();
  const screen = await render(PrismDownloads, { profile: PROFILE });
  await expect.element(page.getByText("old.pdf")).toBeVisible();

  const measured: Element[] = [];
  const measure = Element.prototype.getBoundingClientRect;
  const spy = vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (
    this: Element,
  ) {
    if (this.matches("[data-motion-key]")) measured.push(this);
    return measure.call(this);
  });
  onTestFinished(() => spy.mockRestore());
  for (const done of [2.1, 2.5, 3.1]) {
    native.listeners.get("job")?.({
      payload: { job: { ...mixed[0]!, bytes_done: done * 1024 ** 3 } },
    });
    await expect.element(page.getByText(`${done} GB / 3.8 GB`)).toBeVisible();
  }
  expect(measured).toEqual([]);
  spy.mockRestore();

  const rows = () => screen.container.querySelectorAll("[data-group] li").length;
  const search = page.getByRole("searchbox", { name: "Search downloads" });
  await userEvent.fill(search, "old");
  await expect.poll(rows).toBe(1);
  await userEvent.fill(search, "");
  await expect.poll(rows).toBe(4);
  await userEvent.click(page.getByRole("radio", { name: "Files 3" }));
  await expect.poll(rows).toBe(3);
  await userEvent.click(page.getByRole("radio", { name: "All 4" }));
  await expect.poll(rows).toBe(4);
  native.listeners.get("job")?.({ payload: { job: job({ id: "new", file_name: "new.zip" }) } });
  await expect.poll(rows).toBe(5);
  expect(seen).toEqual([]);
});

test("another Space's shorter list is simply there", async () => {
  await page.viewport(1200, 800);
  const day = ["one", "two", "three"].map((id) => job({ id, file_name: `${id}.zip` }));
  native.list.mockResolvedValue(listed(day));
  await prism.load();
  // Mounted anew for the Space, over the jobs of the one before until it answers.
  native.list.mockResolvedValue({
    ...listed([job({ id: "other", file_name: "other.zip", storage_profile: "other" })]),
    space_id: "01J000000000000000000000S2",
    storage_profile: "other",
  });
  const seen = moves();
  const screen = await render(PrismDownloads, { profile: "other" });
  await expect.element(page.getByText("other.zip")).toBeVisible();
  await expect.element(page.getByText("one.zip")).not.toBeInTheDocument();
  expect(seen).toEqual([]);
  expect(screen.container.querySelector("li[inert]")).toBeNull();
});

test("reduced motion deletes a row and moves nothing", async () => {
  document.documentElement.dataset.reduceMotion = "true";
  onTestFinished(() => void delete document.documentElement.dataset.reduceMotion);
  await render(PrismDownloads, { profile: PROFILE });
  await expect.element(page.getByText("held.zip")).toBeVisible();
  const seen = moves();
  await userEvent.click(page.getByRole("button", { name: "Remove held.zip from the list" }));
  await expect.element(page.getByText("held.zip")).not.toBeInTheDocument();
  expect(seen).toEqual([]);
});
