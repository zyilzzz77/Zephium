import "$styles/global.css";
import { afterAll, afterEach, beforeAll, beforeEach, expect, test, vi } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import { AREA, bar, drag, opened, send, tab, view } from "./peek-fixtures";

const native = vi.hoisted(() => ({
  act: vi.fn(),
  backdrop: vi.fn(),
  cuts: vi.fn(),
  place: vi.fn(),
}));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    peekAction: native.act,
    peekBackdrop: native.backdrop,
    peekOrigin: async () => null,
    airspaceCuts: native.cuts,
    peekPlace: native.place,
  });
});

import LinkPeek from "../components/LinkPeek.svelte";

const onfail = vi.fn();
// Where things lie is asked here, so nothing moves by itself: LinkPeekMotion
// has the coming and going.
beforeAll(() => {
  document.documentElement.dataset.reduceMotion = "true";
});
afterAll(() => {
  delete document.documentElement.dataset.reduceMotion;
});
beforeEach(async () => {
  native.act.mockResolvedValue({ accepted: true, operation_id: null });
  native.backdrop.mockResolvedValue(null);
  native.cuts.mockResolvedValue(true);
  native.place.mockResolvedValue(true);
  await page.viewport(1000, 720);
});
afterEach(() => {
  send("zephium:peek", null);
  vi.clearAllMocks();
});

test("the bar names the page and the ground takes the whole area once", async () => {
  await render(LinkPeek, { onfail });
  expect(native.backdrop).not.toHaveBeenCalled();
  send("zephium:peek", view(1));
  const shell = document.querySelector<HTMLElement>("[data-zephium-mini-tab]");
  // In the same turn, as native reads it back.
  expect(shell?.dataset.zephiumMiniTab).toBe("page");
  expect(shell?.querySelector("[data-zephium-address]")?.textContent).toBe("news.example");
  expect(shell?.querySelector("[data-zephium-tab-label]")?.textContent).toBe("A page");
  await opened();
  // The page's own place in it is cut out by native.
  expect(native.cuts.mock.calls).toEqual([
    ["peek-cover", AREA],
    ["peek", AREA],
    ["peek-cover", []],
  ]);

  send("zephium:mini-presentation", { tab: tab(3, { title: "Later" }) });
  expect(shell?.querySelector("[data-zephium-tab-label]")?.textContent).toBe("Later");
  send("zephium:peek", view(2));
  expect(shell?.querySelector("[data-zephium-tab-label]")?.textContent).toBe("Later");
});

test("each control asks native for its own action, and Escape closes", async () => {
  await render(LinkPeek, { onfail });
  send("zephium:peek", view(1, { can_go_back: true }));
  for (const [name, action] of [
    ["Back", "back"],
    ["Reload", "reload"],
    ["Fill the page area", "resize"],
    ["Open as tab", "open_as_tab"],
    ["Open in Split View", "open_in_split"],
    ["Close (Esc)", "close"],
  ] as const) {
    await page.getByRole("button", { name, exact: true }).click();
    expect(native.act).toHaveBeenLastCalledWith(action);
  }
  native.act.mockClear();
  await userEvent.keyboard("{Escape}");
  expect(native.act).toHaveBeenCalledExactlyOnceWith("close");
});

test("a click beside the card closes it, and once gone nothing is left", async () => {
  await render(LinkPeek, { onfail });
  send("zephium:peek", view(1, { url: "http://plain.example/" }));
  await expect.element(page.getByRole("img", { name: "Not secure" })).toBeVisible();
  document.querySelector<HTMLElement>(".ground")?.click();
  expect(native.act).toHaveBeenCalledWith("close");
  await opened();
  send("zephium:peek", null);
  await vi.waitFor(() => expect(document.querySelector(".peek")).toBeNull());
  expect(native.cuts).toHaveBeenLastCalledWith("peek", []);
  expect(native.backdrop).toHaveBeenLastCalledWith(false);
  native.act.mockClear();
  await userEvent.keyboard("{Escape}");
  expect(native.act).not.toHaveBeenCalled();
});

test("filled, its bar stays clear of the page and offers the way back", async () => {
  await render(LinkPeek, { onfail });
  const full = view(1);
  full.expanded = true;
  full.layout = {
    area: { x: 100, y: 10, width: 800, height: 600 },
    card: { x: 100, y: 10, width: 800, height: 600 },
    page: { x: 100, y: 54, width: 800, height: 556 },
    floating: { x: 172, y: 58, width: 656, height: 504 },
  };
  send("zephium:peek", full);
  await opened();
  // Every control stands inside what is left free of the page.
  for (const button of document.querySelectorAll(".bar button")) {
    const box = button.getBoundingClientRect();
    expect(box.top).toBeGreaterThanOrEqual(10);
    expect(box.bottom).toBeLessThanOrEqual(54);
  }
  await page.getByRole("button", { name: "Back to floating size" }).click();
  expect(native.act).toHaveBeenLastCalledWith("resize");
});

test("a control native refuses says so", async () => {
  native.act.mockResolvedValue({ accepted: false, operation_id: null });
  await render(LinkPeek, { onfail });
  send("zephium:peek", view(1));
  await page.getByRole("button", { name: "Close (Esc)" }).click();
  await vi.waitFor(() => expect(onfail).toHaveBeenCalledOnce());
});

const FULL = {
  area: { x: 100, y: 10, width: 800, height: 600 },
  card: { x: 100, y: 10, width: 800, height: 600 },
  page: { x: 100, y: 54, width: 800, height: 556 },
  floating: { x: 172, y: 58, width: 656, height: 504 },
};
test("the bar carries the preview, with the page covered meanwhile", async () => {
  await render(LinkPeek, { onfail });
  send("zephium:peek", view(1));
  await opened();
  native.cuts.mockClear();
  const { held } = await drag(bar(), [400, 80], [430, 60]);
  expect([held?.x, held?.y]).toEqual([202, 38]);
  expect(native.cuts.mock.calls).toEqual([["peek-cover", AREA]]);
  expect(native.place.mock.calls).toContainEqual([[102, 28, 656, 504], false]);
  expect(native.place).toHaveBeenLastCalledWith([102, 28, 656, 504], true);
  // Let go, the native place counts again.
  await vi.waitFor(() => expect(native.cuts).toHaveBeenLastCalledWith("peek-cover", []));
  expect(bar().getBoundingClientRect().x).toBe(172);
});

test("a press on the bar or its buttons is no drag, and twice fills the area", async () => {
  await render(LinkPeek, { onfail });
  send("zephium:peek", view(1));
  await drag(bar(), [400, 80], [402, 81]);
  await drag(page.getByRole("button", { name: "Reload" }).element(), [260, 80], [400, 200]);
  expect(native.place).not.toHaveBeenCalled();
  await userEvent.dblClick(document.querySelector(".page") as HTMLElement);
  expect(native.act).toHaveBeenCalledExactlyOnceWith("resize");
});

test("every edge resizes within reach and shows its way", async () => {
  await render(LinkPeek, { onfail });
  send("zephium:peek", view(1));
  const cursors = {
    n: "ns-resize",
    s: "ns-resize",
    e: "ew-resize",
    w: "ew-resize",
    ne: "nesw-resize",
    sw: "nesw-resize",
    nw: "nwse-resize",
    se: "nwse-resize",
  };
  const card = { x: 172, y: 58, right: 828, bottom: 562 };
  for (const [edge, cursor] of Object.entries(cursors)) {
    const handle = document.querySelector(`[data-edge="${edge}"]`) as HTMLElement;
    expect(getComputedStyle(handle, "::after").cursor).toBe(cursor);
    const x = edge.includes("w") ? card.x : edge.includes("e") ? card.right : 500;
    const y = edge.startsWith("n") ? card.y : edge.startsWith("s") ? card.bottom : 300;
    // What lies at the edge is the handle, over the bar and the ground.
    expect(document.elementFromPoint(x, y)).toBe(handle);
    await drag(handle, [x, y], [x + 20, y + 20]);
    const [[left, top, width, height]] = native.place.mock.calls.at(-1) as [number[]];
    expect([left, width]).toEqual(
      edge.includes("w") ? [92, 636] : edge.includes("e") ? [72, 676] : [72, 656],
    );
    expect([top, height]).toEqual(
      edge.startsWith("n") ? [68, 484] : edge.startsWith("s") ? [48, 524] : [48, 504],
    );
    send("zephium:peek", null);
    send("zephium:peek", view(2));
  }
  // The buttons are still under the pointer.
  const close = page.getByRole("button", { name: "Close (Esc)" }).element();
  const box = close.getBoundingClientRect();
  const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
  expect(close.contains(hit)).toBe(true);
});

test("taken by its bar while it fills the area, it floats under the pointer", async () => {
  await render(LinkPeek, { onfail });
  send("zephium:peek", { ...view(1), expanded: true, layout: FULL });
  expect(document.querySelector("[data-edge]")).toBeNull();
  const { held } = await drag(bar(), [500, 30], [510, 60]);
  expect([held?.x, held?.y, held?.width]).toEqual([182, 40, 656]);
  expect(native.place).toHaveBeenLastCalledWith([82, 30, 656, 504], true);
});

test("however narrow, a host is told by its end", async () => {
  await render(LinkPeek, { onfail });
  const narrow = view(1, {
    url: "https://accounts.google.com.sign-in.secure.evil.test/x",
    title: "Google",
  });
  const card = { x: 172, y: 58, width: 360, height: 280 };
  narrow.layout = {
    ...FULL,
    card,
    floating: card,
    page: { x: 178, y: 102, width: 348, height: 230 },
  };
  send("zephium:peek", narrow);
  const address = document.querySelector("[data-zephium-address]") as HTMLElement;
  expect(address.textContent).toBe("accounts.google.com.sign-in.secure.evil.test");
  const seen = (address.parentElement as HTMLElement).getBoundingClientRect();
  const whole = address.getBoundingClientRect();
  // Its beginning is what is cut off, and its end is in sight, in room enough.
  expect(whole.left).toBeLessThan(seen.left);
  expect(Math.abs(whole.right - seen.right)).toBeLessThanOrEqual(1);
  expect(seen.width).toBeGreaterThan(90);
  expect(getComputedStyle(document.querySelector(".title") as HTMLElement).display).toBe("none");
  for (const name of ["Fill the page area", "Open as tab", "Close (Esc)"])
    await expect.element(page.getByRole("button", { name })).toBeVisible();
});
