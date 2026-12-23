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
}));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    downloadCall: native.call,
    downloadIndicatorRects: async () => true,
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
