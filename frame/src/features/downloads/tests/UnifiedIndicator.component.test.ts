import "$styles/global.css";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { page } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import type { DownloadIndicatorEntry, DownloadIndicatorSnapshot } from "$shared/ipc/bindings";

const native = vi.hoisted(() => ({
  call: vi.fn(),
  prism: vi.fn(),
  drag: vi.fn(),
  copy: vi.fn(),
  rects: vi.fn(),
}));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    downloadCall: native.call,
    downloadIndicatorRects: native.rects,
    prismDownloadAction: native.prism,
    prismThumbnail: async () => null,
    fileDrag: native.drag,
    fileCopy: native.copy,
    captionReplay: (async () => null) as never,
  });
});

import DownloadIndicator from "../components/DownloadIndicator.svelte";

const entry = (more: Partial<DownloadIndicatorEntry>): DownloadIndicatorEntry => ({
  id: "1",
  source: "browser",
  site: null,
  thumbnail_url: null,
  filename: "report.pdf",
  state: "completed",
  received: 2048,
  total: 2048,
  percent: 100,
  speed_bps: 0,
  speed_text: "0 B/s",
  can_pause: false,
  can_resume: false,
  can_cancel: false,
  can_open: true,
  can_reveal: true,
  can_hand_over: true,
  can_retry: false,
  error: null,
  error_detail: null,
  error_help: null,
  settled_ago_ms: 10,
  ...more,
});
const snapshot = (entries: DownloadIndicatorEntry[]): DownloadIndicatorSnapshot => ({
  phase: "downloading",
  active_count: 1,
  total_speed_bps: 1024,
  total_speed_text: "1.0 KB/s",
  received_total: 500,
  received_text: "500 B",
  total: 1000,
  percent: 50,
  entries,
  settled_ago_ms: 10,
  settled_ok: true,
});
const running = entry({
  id: "job",
  source: "prism",
  site: "youtube",
  filename: "clip.mp4",
  state: "downloading",
  percent: 50,
  can_pause: true,
  can_cancel: true,
  can_open: false,
  can_reveal: false,
  can_hand_over: false,
  can_retry: false,
  error: null,
  error_detail: null,
  error_help: null,
  settled_ago_ms: null,
});

beforeEach(async () => {
  native.call.mockResolvedValue({
    kind: "indicator",
    snapshot: snapshot([
      running,
      entry({}),
      entry({ id: "song", source: "prism", filename: "a.mp3" }),
    ]),
  });
  native.prism.mockResolvedValue(true);
  native.rects.mockResolvedValue(true);
  native.drag.mockResolvedValue("dropped");
  native.copy.mockResolvedValue("copied");
  await page.viewport(1000, 720);
});
afterEach(() => vi.clearAllMocks());

const row = (name: string) => page.getByRole("listitem").filter({ hasText: name });

async function open(onviewall = vi.fn()) {
  await render(DownloadIndicator, { profile: "profile", onviewall });
  await page.getByRole("button", { name: /clip/ }).click();
  await expect.element(row("report.pdf")).toBeVisible();
  return onviewall;
}

test("both downloaders share one list and each answers its own buttons", async () => {
  const viewed = await open();
  await expect.element(row("clip.mp4").getByText("YouTube")).toBeVisible();
  await row("clip.mp4").getByRole("button", { name: "Pause" }).click();
  expect(native.prism).toHaveBeenCalledWith({ space_id: null, id: "job", action: "pause" });
  await vi.waitFor(async () => {
    await row("report.pdf").getByRole("button", { name: "Open" }).first().click();
    expect(native.call).toHaveBeenCalledWith("profile", { kind: "open", id: "1" });
  });
  await page.getByRole("button", { name: "View all downloads" }).click();
  expect(viewed).toHaveBeenCalledOnce();
});

test("only a finished file is copied or dragged, past the threshold", async () => {
  await open();
  await row("a.mp3").getByRole("button", { name: "Copy file a.mp3" }).click();
  expect(native.copy).toHaveBeenCalledWith({ kind: "prism", space_id: null, id: "song" });

  const drag = (name: string, by: number) => {
    const element = row(name).element();
    const { left, top } = element.getBoundingClientRect();
    for (const [kind, x] of [
      ["pointerdown", 0],
      ["pointermove", by],
    ] as const)
      element.dispatchEvent(
        new PointerEvent(kind, {
          bubbles: true,
          clientX: left + 60 + x,
          clientY: top + 10,
          button: 0,
          buttons: 1,
          pointerId: 1,
          isPrimary: true,
        }),
      );
  };
  drag("report.pdf", 4);
  window.dispatchEvent(new PointerEvent("pointerup"));
  drag("clip.mp4", 40);
  expect(native.drag).not.toHaveBeenCalled();
  drag("report.pdf", 5);
  expect(native.drag).toHaveBeenCalledExactlyOnceWith({
    kind: "download",
    profile: "profile",
    id: "1",
  });
});

test("a refused video explains itself in the floating list and can be tried again", async () => {
  native.call.mockResolvedValue({
    kind: "indicator",
    snapshot: {
      ...snapshot([
        entry({
          id: "yt",
          source: "prism",
          site: "youtube",
          filename: "clip.mp4",
          state: "failed",
          can_open: false,
          can_reveal: false,
          can_hand_over: false,
          can_retry: true,
          error: "sign_in_check",
          error_detail: "[youtube] x: Sign in to confirm you’re not a bot",
          error_help: { vpn: "Cloudflare WARP", proxy: false, sign_in: "off" },
        }),
      ]),
      phase: "failed",
      active_count: 0,
      settled_ok: false,
    },
  });
  const onsettings = vi.fn();
  await render(DownloadIndicator, { profile: "profile", onsettings });
  await page.getByRole("button", { name: /clip/ }).first().click();
  await expect.element(page.getByText(/^Cloudflare WARP is on\. Turn it off/)).toBeVisible();
  const words = page.getByText("[youtube] x: Sign in to confirm you’re not a bot");
  await expect.element(words).not.toBeVisible();
  // Opened, the list is taller, and so is the hole native leaves for it.
  const tallest = () =>
    Math.max(
      ...(native.rects.mock.calls.at(-1)?.[0] ?? []).map((r: { height: number }) => r.height),
    );
  const before = tallest();
  await page.getByText("Detail", { exact: true }).click();
  await expect.element(words).toBeVisible();
  await expect.poll(tallest).toBeGreaterThan(before);
  await row("clip.mp4")
    .getByRole("button", { name: /^Retry/ })
    .click();
  expect(native.prism).toHaveBeenCalledWith({ space_id: null, id: "yt", action: "resume" });
  await page.getByRole("button", { name: "Open download settings" }).click();
  expect(onsettings).toHaveBeenCalledOnce();
});
