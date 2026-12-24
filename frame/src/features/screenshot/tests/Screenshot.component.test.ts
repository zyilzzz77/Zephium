import "$styles/global.css";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import type { ScreenshotReply } from "$shared/ipc/bindings";

const PIXEL =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const native = vi.hoisted(() => ({
  take: vi.fn(),
  finish: vi.fn(),
  cancel: vi.fn(),
  action: vi.fn(),
  drag: vi.fn(),
  cuts: vi.fn(),
}));

vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    screenshotTake: native.take,
    screenshotFinish: native.finish,
    screenshotCancel: native.cancel,
    screenshotAction: native.action,
    fileDrag: native.drag,
    airspaceCuts: native.cuts,
    clipboardPanel: async () => true,
  });
});

import * as screenshot from "../lib/screenshot.svelte";
import ScreenshotChrome from "../components/ScreenshotChrome.svelte";

/** A page shown at 150%: three pixels of the picture to two of the interface. */
const ready: ScreenshotReply = {
  kind: "ready",
  token: "shot",
  image: PIXEL,
  width: 1200,
  height: 900,
  frame: { x: 40, y: 20, width: 800, height: 600 },
};
const taken: ScreenshotReply = {
  kind: "taken",
  shot: {
    token: "done",
    thumbnail: PIXEL,
    width: 300,
    height: 150,
    file_name: "zephium-example.com-20261223-101500.png",
    copied: true,
    save_failed: false,
    clamped: false,
  },
};

beforeEach(async () => {
  native.take.mockResolvedValue(ready);
  native.finish.mockResolvedValue(taken);
  native.cancel.mockResolvedValue(true);
  native.action.mockResolvedValue(true);
  native.drag.mockResolvedValue("dropped");
  native.cuts.mockResolvedValue(true);
  await page.viewport(1000, 720);
});

afterEach(() => {
  screenshot.cancel();
  screenshot.dismiss("done");
  vi.clearAllMocks();
});

const stage = () => page.getByRole("dialog", { name: "Screenshot" });

function press(kind: string, x: number, y: number, target?: Element) {
  const element = target ?? document.elementFromPoint(x, y);
  element?.dispatchEvent(
    new PointerEvent(kind, {
      bubbles: true,
      cancelable: true,
      clientX: x,
      clientY: y,
      button: 0,
      buttons: kind === "pointerup" ? 0 : 1,
      pointerId: 1,
      isPrimary: true,
    }),
  );
}

async function drawBox() {
  await render(ScreenshotChrome);
  await screenshot.take("region");
  await expect.element(stage()).toBeVisible();
  const element = stage().element() as HTMLElement;
  element.setPointerCapture = () => {};
  press("pointerdown", 240, 320, element);
  press("pointermove", 440, 420, element);
  await expect.element(page.getByText("300 × 150 px")).toBeVisible();
  press("pointerup", 440, 420, element);
  await expect.element(page.getByRole("spinbutton", { name: "Width in pixels" })).toHaveValue(300);
}

test("a stroke over the page is kept in the picture's own pixels", async () => {
  await drawBox();
  await expect.element(page.getByRole("spinbutton", { name: "Height in pixels" })).toHaveValue(150);
  await page.getByRole("button", { name: "Capture" }).click();
  expect(native.finish).toHaveBeenCalledWith(
    "shot",
    { x: 300, y: 450, width: 300, height: 150 },
    "settings",
  );
  await expect.element(page.getByText("300 × 150 · Saved and copied")).toBeVisible();
});

test("a typed size, a locked shape and the keyboard change the box before it is taken", async () => {
  await drawBox();
  const width = page.getByRole("spinbutton", { name: "Width in pixels" });
  await width.fill("640");
  await userEvent.keyboard("{Enter}");
  await expect.element(width).toHaveValue(640);
  expect(native.finish).not.toHaveBeenCalled();
  await page
    .getByRole("radio", { name: "1:1" })
    .or(page.getByRole("button", { name: "1:1" }))
    .click();
  await expect.element(width).toHaveValue(150);
  (stage().element() as HTMLElement).focus();
  await userEvent.keyboard("{Enter}");
  await vi.waitFor(() => expect(native.finish).toHaveBeenCalled());
  expect(native.finish.mock.calls[0]?.[1]).toMatchObject({ width: 150, height: 150 });
});

test("copy only and save say so, and Escape forgets the picture", async () => {
  await drawBox();
  await page.getByRole("button", { name: "Copy only" }).click();
  expect(native.finish.mock.calls[0]?.[2]).toBe("copy");
  await screenshot.take("region");
  await expect.element(stage()).toBeVisible();
  await userEvent.keyboard("{Escape}");
  await expect.element(stage()).not.toBeInTheDocument();
  expect(native.cancel).toHaveBeenCalledWith("shot");
});

test("the visible area is the picture taken, the full page a new one", async () => {
  await render(ScreenshotChrome);
  await screenshot.take("region");
  await page.getByRole("button", { name: "Visible page" }).click();
  expect(native.finish).toHaveBeenCalledWith("shot", null, "settings");
  await screenshot.take("region");
  native.take.mockResolvedValue({ ...taken, shot: { ...taken.shot, clamped: true } });
  await page.getByRole("button", { name: "Full page" }).click();
  expect(native.take).toHaveBeenLastCalledWith("full");
  await expect.element(page.getByText("longer than one picture", { exact: false })).toBeVisible();
});

test("the notice's picture is dragged out as the saved file", async () => {
  await drawBox();
  await page.getByRole("button", { name: "Capture" }).click();
  const picture = page.getByTitle("Drag file to another app or tab");
  await expect.element(picture).toBeVisible();
  const box = picture.element().getBoundingClientRect();
  press("pointerdown", box.left + 20, box.top + 20, picture.element());
  press("pointermove", box.left + 22, box.top + 22, picture.element());
  expect(native.drag).not.toHaveBeenCalled();
  press("pointermove", box.left + 30, box.top + 20, picture.element());
  expect(native.drag).toHaveBeenCalledExactlyOnceWith({ kind: "screenshot", token: "done" });
  await page.getByRole("button", { name: "Open folder" }).click();
  expect(native.action).toHaveBeenCalledWith("done", "reveal");
});

test("a screenshot Windows took is shown the same way", async () => {
  await render(ScreenshotChrome);
  window.dispatchEvent(new CustomEvent("zephium:screenshot-taken", { detail: taken.shot }));
  await expect.element(page.getByTitle("Drag file to another app or tab")).toBeVisible();
});
