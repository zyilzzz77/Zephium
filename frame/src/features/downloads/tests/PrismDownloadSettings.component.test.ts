import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import type { PrismSettings } from "$shared/ipc/bindings";
import "$styles/global.css";
import PrismChrome from "../components/PrismChrome.svelte";
import PrismDownloadSettings from "../components/PrismDownloadSettings.svelte";
import { prism } from "../lib/prism.svelte";

const native = vi.hoisted(() => ({ list: vi.fn(), save: vi.fn() }));

vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    prismPickerTab: () => Promise.resolve(true),
    airspaceCuts: () => Promise.resolve(null as never),
    prismToolsStatus: () => Promise.resolve(null as never),
    prismDownloadsList: native.list,
    prismSettingsSave: native.save,
  });
});
vi.mock("$shared/ipc/native-events", () => {
  const event = { listen: () => Promise.resolve(() => {}) };
  return {
    events: {
      prismJobChanged: event,
      prismToolsChanged: event,
      prismMediaDetected: event,
      prismPickerRequested: event,
      prismNotice: event,
    },
  };
});

const PROFILE = "01J000000000000000000000SP";
const SPACE = "01J000000000000000000000S1";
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
  fallback_api_enabled: false,
  fallback_api_base_url: "https://api.neoxr.eu",
  has_fallback_api_key: false,
};
const listed = (space = SPACE, saved = settings) => ({
  space_id: space,
  space_name: "Work",
  storage_profile: PROFILE,
  settings: saved,
  jobs: [],
  folder: "C:\\Downloads",
});
/** A save native has not answered yet. */
function held() {
  const answers: Array<(saved: PrismSettings | null) => void> = [];
  native.save.mockImplementation(
    () => new Promise<PrismSettings | null>((resolve) => answers.push(resolve)),
  );
  return answers;
}
/** What the `n`th save asked native to store. */
const sent = (n: number) => native.save.mock.calls[n]?.[1] as PrismSettings | undefined;

beforeEach(() => {
  native.list.mockResolvedValue(listed());
  native.save.mockImplementation((_space: string, next: PrismSettings) => Promise.resolve(next));
  prism.init();
});

afterEach(() => {
  prism.dismissNotice();
  prism.dispose();
  vi.clearAllMocks();
});

const connections = () => page.getByRole("slider", { name: "Connections per file" });
const concurrent = () => page.getByRole("slider", { name: "Downloads at once" });

test("both sliders have a rail wide enough to drag along", async () => {
  render(PrismDownloadSettings, { profile: PROFILE });
  for (const slider of [connections(), concurrent()]) {
    await expect.element(slider).toBeInTheDocument();
    expect(slider.element().getBoundingClientRect().width).toBeGreaterThan(150);
    const groove = slider.element().parentElement?.querySelector(".groove");
    expect(groove?.getBoundingClientRect().width).toBeGreaterThan(150);
  }
});

test("dragging a slider saves the value it is let go at", async () => {
  render(PrismDownloadSettings, { profile: PROFILE });
  await expect.element(connections()).toBeInTheDocument();
  const { width } = connections().element().getBoundingClientRect();
  await userEvent.dragAndDrop(connections(), connections(), {
    sourcePosition: { x: 20, y: 11 },
    targetPosition: { x: width - 1, y: 11 },
  });
  await expect.poll(() => sent(0)?.max_connections).toBe(32);
  await expect.element(connections()).toHaveAttribute("aria-valuenow", "32");
});

test("Enter on a slider leaves it draggable", async () => {
  render(PrismDownloadSettings, { profile: PROFILE });
  await expect.element(concurrent()).toBeInTheDocument();
  (concurrent().element() as HTMLElement).focus();
  await userEvent.keyboard("{Enter}");
  const { width } = concurrent().element().getBoundingClientRect();
  await userEvent.click(concurrent(), { position: { x: width - 1, y: 11 } });
  await expect.poll(() => sent(0)?.max_concurrent).toBe(10);
});

test("images have their own two switches: on for searches, off for the rest of the web", async () => {
  const answers = held();
  render(PrismDownloadSettings, { profile: PROFILE });
  const search = page.getByRole("switch", {
    name: "Show Download button on images in image search",
  });
  const web = page.getByRole("switch", { name: "Show Download button on images on other sites" });
  await expect.element(search).toBeChecked();
  await expect.element(web).not.toBeChecked();
  await userEvent.click(web);
  expect(sent(0)).toMatchObject({
    image_button_search: true,
    image_button_web: true,
    floating_button: true,
  });
  answers[0]?.(sent(0) ?? null);
  await expect.poll(() => prism.settings()?.image_button_web).toBe(true);
});

test("a second change waits for the first and keeps it", async () => {
  const answers = held();
  render(PrismDownloadSettings, { profile: PROFILE });
  await userEvent.click(page.getByRole("switch", { name: "Show Download button on videos" }));
  await userEvent.fill(page.getByLabelText("Speed limit (KB/s, 0 for none)"), "500");
  await userEvent.keyboard("{Enter}");
  expect(native.save).toHaveBeenCalledTimes(1);
  answers[0]?.(sent(0) ?? null);
  await expect.poll(() => native.save.mock.calls.length).toBe(2);
  expect(sent(1)).toMatchObject({ floating_button: false, speed_limit_kib: 500 });
  answers[1]?.(sent(1) ?? null);
  await expect.poll(() => prism.settings()?.speed_limit_kib).toBe(500);
  expect(prism.settings()?.floating_button).toBe(false);
});

test("quick key presses are not taken back by an earlier save's answer", async () => {
  const answers = held();
  render(PrismDownloadSettings, { profile: PROFILE });
  await expect.element(connections()).toBeInTheDocument();
  (connections().element() as HTMLElement).focus();
  await userEvent.keyboard("{ArrowRight}{ArrowRight}");
  answers[0]?.(sent(0) ?? null);
  await expect.poll(() => native.save.mock.calls.length).toBe(2);
  await expect.element(connections()).toHaveAttribute("aria-valuenow", "10");
  answers[1]?.(sent(1) ?? null);
  await expect.poll(() => prism.settings()?.max_connections).toBe(10);
});

test("a number being typed survives another setting's save", async () => {
  const answers = held();
  render(PrismDownloadSettings, { profile: PROFILE });
  const minSize = page.getByLabelText("Only files larger than (MB)");
  await userEvent.click(page.getByRole("switch", { name: "Show Download button on videos" }));
  await userEvent.fill(minSize, "64");
  answers[0]?.(sent(0) ?? null);
  await expect.poll(() => prism.settings()?.floating_button).toBe(false);
  await expect.element(minSize).toHaveValue(64);
  await userEvent.keyboard("{Enter}");
  await expect.poll(() => sent(1)?.accelerate_min_mib).toBe(64);
  expect(sent(1)?.floating_button).toBe(false);
  answers[1]?.(sent(1) ?? null);
  await expect.poll(() => prism.settings()?.accelerate_min_mib).toBe(64);
});

test("a change that cannot be saved says so and shows the saved value again", async () => {
  native.save.mockResolvedValue(null);
  render(PrismChrome, { onopen: () => {} });
  render(PrismDownloadSettings, { profile: PROFILE });
  const speed = page.getByLabelText("Speed limit (KB/s, 0 for none)");
  await userEvent.fill(speed, "500");
  await userEvent.keyboard("{Enter}");
  await expect
    .element(page.getByText("Your download settings couldn't be saved. Try again."))
    .toBeVisible();
  await expect.element(speed).toHaveValue(0);
  (connections().element() as HTMLElement).focus();
  await userEvent.keyboard("{ArrowRight}");
  await expect.element(connections()).toHaveAttribute("aria-valuenow", "8");
});

test("a change made in one Space is never saved over another's settings", async () => {
  const answers = held();
  await prism.load();
  const first = prism.saveSettings({ floating_button: false });
  const second = prism.saveSettings({ subtitles: true });
  const OTHER = "01J000000000000000000000S2";
  native.list.mockResolvedValue(listed(OTHER, { ...settings, max_connections: 2 }));
  await prism.load();
  answers[0]?.(sent(0) ?? null);
  await first;
  answers[1]?.(sent(1) ?? null);
  await second;
  expect(native.save.mock.calls.map(([space]) => space as string)).toEqual([SPACE, SPACE]);
  expect(sent(1)).toMatchObject({ max_connections: 8, floating_button: false, subtitles: true });
  expect(prism.settings()).toMatchObject({ max_connections: 2, subtitles: false });
});
