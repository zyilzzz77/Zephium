import "$styles/global.css";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import type { PeekView, TabView } from "$shared/ipc/bindings";

const native = vi.hoisted(() => ({ act: vi.fn(), backdrop: vi.fn(), cuts: vi.fn() }));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    peekAction: native.act,
    peekBackdrop: native.backdrop,
    airspaceCuts: native.cuts,
  });
});

import LinkPeek from "../components/LinkPeek.svelte";

const onfail = vi.fn();
const revision = (n: number) => n.toString(16).padStart(32, "0");
const tab = (n: number, more: Partial<TabView> = {}) =>
  ({
    id: "page",
    title: "A page",
    url: "https://news.example/story",
    projection_revision: revision(n),
    can_go_back: false,
    can_go_forward: false,
    loading: false,
    ...more,
  }) as TabView;
const view = (n: number, more: Partial<TabView> = {}): PeekView => ({
  mini: { window: 7, tab: tab(n, more), spaces: [], space: null, pinned: false },
  expanded: false,
  layout: {
    area: { x: 100, y: 10, width: 800, height: 600 },
    card: { x: 172, y: 58, width: 656, height: 504 },
    page: { x: 178, y: 102, width: 644, height: 454 },
  },
});
const send = (name: string, detail: unknown) =>
  window.dispatchEvent(new CustomEvent(name, { detail }));

beforeEach(async () => {
  native.act.mockResolvedValue({ accepted: true, operation_id: null });
  native.backdrop.mockResolvedValue(null);
  native.cuts.mockResolvedValue(true);
  await page.viewport(1000, 720);
});
afterEach(() => {
  send("zephium:peek", null);
  vi.clearAllMocks();
});

test("the bar names the page and the ground leaves its place free", async () => {
  await render(LinkPeek, { onfail });
  expect(native.backdrop).not.toHaveBeenCalled();
  send("zephium:peek", view(1));
  const shell = document.querySelector<HTMLElement>("[data-zephium-mini-tab]");
  // In the same turn, as native reads it back.
  expect(shell?.dataset.zephiumMiniTab).toBe("page");
  expect(shell?.querySelector("[data-zephium-address]")?.textContent).toBe("news.example");
  expect(shell?.querySelector("[data-zephium-tab-label]")?.textContent).toBe("A page");
  await vi.waitFor(() => expect(native.cuts).toHaveBeenCalled());
  const [key, cuts] = native.cuts.mock.calls.at(-1) as [string, unknown[]];
  expect([key, cuts.length]).toEqual(["peek", 4]);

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
  await vi.waitFor(() => expect(native.cuts).toHaveBeenCalled());
  send("zephium:peek", null);
  await expect.element(page.getByRole("dialog")).not.toBeInTheDocument();
  await vi.waitFor(() => expect(native.cuts).toHaveBeenLastCalledWith("peek", []));
  expect(native.backdrop).toHaveBeenLastCalledWith(false);
  native.act.mockClear();
  await userEvent.keyboard("{Escape}");
  expect(native.act).not.toHaveBeenCalled();
});

test("filled, only the bar is left of the ground, and it offers the way back", async () => {
  await render(LinkPeek, { onfail });
  const full = view(1);
  full.expanded = true;
  full.layout = {
    area: { x: 100, y: 10, width: 800, height: 600 },
    card: { x: 100, y: 10, width: 800, height: 600 },
    page: { x: 100, y: 54, width: 800, height: 556 },
  };
  send("zephium:peek", full);
  await vi.waitFor(() =>
    expect(native.cuts).toHaveBeenLastCalledWith("peek", [
      { x: 100, y: 10, width: 800, height: 44, radius: 0 },
    ]),
  );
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
