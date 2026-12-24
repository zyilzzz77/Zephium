import "$styles/global.css";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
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

import * as notices from "$session/notice.svelte";
import * as m from "$shared/i18n/messages";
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
  vi.restoreAllMocks();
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
  const cuts = native.cuts.mock.calls.filter(([name]) => name === key).map(([, cut]) => cut);
  expect(cuts.length).toBeGreaterThan(0);
  const radius = Number.parseFloat(style.borderTopLeftRadius);
  for (const cut of cuts) expect(cut).toEqual([{ x, y, width, height, radius }]);
}

test("the notice stands still while its words arrive and its picture settles", async () => {
  await render(ScreenshotChrome);
  const seen = entrances();
  window.dispatchEvent(new CustomEvent("zephium:screenshot-taken", { detail: taken.shot }));
  await expect.element(page.getByText("300 × 150 · Saved and copied")).toBeVisible();
  const plate = document.querySelector(".shot-toast")!;
  const moving = [".picture img", ".copy", ".close"].map((name) => plate.querySelector(name)!);
  await vi.waitFor(() => expect(new Set(seen)).toEqual(new Set(moving)));
  await vi.waitFor(() => expectStill(plate, "screenshot-toast"));
  // The picture grows inside its frame, which hides what the spring overshoots.
  expect(getComputedStyle(plate.querySelector(".picture")!).overflow).toBe("hidden");

  native.action.mockResolvedValue(false);
  await page.getByRole("button", { name: "Open folder" }).click();
  await expect.element(page.getByText("300 × 150 · Saved and copied")).not.toBeInTheDocument();
  expect(seen).toHaveLength(moving.length);
});

const BROKEN = "data:image/png;base64,AAAA";
const stageCuts = () => native.cuts.mock.calls.filter(([key]) => key === "screenshot");
const drawn = async (frames = 3) => {
  for (let i = 0; i < frames; i += 1) await new Promise(requestAnimationFrame);
};
/** Pictures that are drawn only when the test says so, the oldest first. */
function heldPictures() {
  const held: { done: () => void; fail: () => void }[] = [];
  vi.spyOn(HTMLImageElement.prototype, "decode").mockImplementation(
    () =>
      new Promise<void>((resolve, reject) =>
        held.push({ done: resolve, fail: () => reject(new DOMException("", "EncodingError")) }),
      ),
  );
  return held;
}

test("the page stays until the picture of it can be drawn", async () => {
  const held = heldPictures();
  await render(ScreenshotChrome);
  await screenshot.take("region");
  await expect.element(stage()).toHaveFocus();
  await drawn();
  expect(stageCuts()).toEqual([]);
  // Nor does its bare ground show through a cut that is already open.
  expect(getComputedStyle(stage().element()).opacity).toBe("0");
  held[0]?.done();
  await vi.waitFor(() =>
    expect(stageCuts()).toEqual([
      ["screenshot", [{ x: 40, y: 20, width: 800, height: 600, radius: 8 }]],
    ]),
  );
  const style = getComputedStyle(stage().element());
  expect([style.opacity, style.borderTopLeftRadius]).toEqual(["1", "8px"]);
  expect(stage().element().getAnimations()).toEqual([]);
});

test("a picture that takes too long does not keep the choice away", async () => {
  heldPictures();
  await render(ScreenshotChrome);
  await screenshot.take("region");
  await vi.waitFor(() => expect(stageCuts()).toHaveLength(1), { timeout: 3000 });
});

test("a picture that cannot be read gives the page back and says so", async () => {
  native.take.mockResolvedValue({ ...ready, image: BROKEN });
  await render(ScreenshotChrome);
  await screenshot.take("region");
  await vi.waitFor(() => expect(native.cancel).toHaveBeenCalledExactlyOnceWith("shot"));
  await expect.element(stage()).not.toBeInTheDocument();
  const said = notices.notice();
  expect(said?.text).toBe(m.screenshot_failed());
  notices.dismiss(said!.id);
  expect(stageCuts()).toEqual([]);
});

test("Escape works while the picture is on its way, and a late answer touches nothing", async () => {
  const held = heldPictures();
  native.take.mockResolvedValueOnce({ ...ready, image: BROKEN });
  await render(ScreenshotChrome);
  await screenshot.take("region");
  await expect.element(stage()).toHaveFocus();
  await userEvent.keyboard("{Escape}");
  await expect.element(stage()).not.toBeInTheDocument();
  await drawn();
  expect(stageCuts()).toEqual([]);

  native.take.mockResolvedValueOnce({ ...ready, token: "next" });
  await screenshot.take("region");
  await expect.element(stage()).toBeVisible();
  held[0]?.fail();
  held[1]?.done();
  await vi.waitFor(() => expect(stageCuts()).toHaveLength(1));
  await expect.element(stage()).toBeVisible();
  expect(native.cancel).toHaveBeenCalledExactlyOnceWith("shot");
});
