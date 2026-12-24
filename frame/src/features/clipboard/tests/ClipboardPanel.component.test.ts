import "$styles/global.css";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import type { ClipboardUse } from "$shared/ipc/bindings";
import { fromApp, fromSite, history, picture } from "$shared/testing/clipboard";

type Listener = (event: { payload: unknown }) => void;
const native = vi.hoisted(() => ({
  settings: {} as Record<string, string>,
  listeners: new Set<Listener>(),
  list: vi.fn(),
  use: vi.fn(),
  panel: vi.fn(),
  run: vi.fn(),
  cuts: vi.fn(async (_key: string, _cuts: unknown[]) => true),
}));

vi.mock("$shared/platform", async (original) => ({
  ...(await original<typeof import("$shared/platform")>()),
  IS_WINDOWS: true,
  IS_MAC: false,
}));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    airspaceCuts: native.cuts,
    settingGet: async (key: string) => native.settings[key] ?? null,
    settingSet: async (key: string, value: string) => {
      native.settings[key] = value;
      return { accepted: true, operation_id: null };
    },
    runCommand: native.run,
    clipboardList: native.list,
    clipboardUse: native.use,
    clipboardPanel: native.panel,
  });
});
vi.mock("$shared/ipc/native-events", async (original) => {
  const real = await original<typeof import("$shared/ipc/native-events")>();
  return {
    ...real,
    events: {
      ...real.events,
      clipboardChanged: {
        listen: (listener: Listener) => {
          native.listeners.add(listener);
          return Promise.resolve(() => native.listeners.delete(listener));
        },
      },
    },
  };
});

import { preferences } from "$domain/preferences";
import ClipboardPanel from "../components/ClipboardPanel.svelte";
import * as panel from "../lib/panel.svelte";

const store = history([]);
const entryOf = (text: string) => page.getByRole("listitem").filter({ hasText: text });

beforeEach(async () => {
  store.set([fromSite, fromApp, picture]);
  native.settings = { "clipboard.enabled": "true" };
  native.list.mockImplementation(store.list);
  native.use.mockResolvedValue("copied" satisfies ClipboardUse);
  native.panel.mockResolvedValue(true);
  native.run.mockResolvedValue({ accepted: true, operation_id: null });
  await page.viewport(1000, 900);
  await preferences.init();
});

afterEach(() => {
  panel.dismiss(false);
  panel.dismissNotice();
  preferences.dispose();
  vi.clearAllMocks();
});

test("the quick panel is one click from on, and says what is skipped", async () => {
  native.settings = {};
  preferences.dispose();
  await preferences.init();
  await render(ClipboardPanel);
  panel.toggle();
  await expect
    .element(page.getByText("copies from private windows", { exact: false }))
    .toBeVisible();
  expect(native.panel).toHaveBeenCalledWith(true);
  expect(native.list).not.toHaveBeenCalled();
  await page.getByRole("button", { name: "Enable clipboard history" }).click();
  await expect.poll(() => native.settings["clipboard.enabled"]).toBe("true");
});

test("choosing an entry in the quick panel pastes it and closes the panel", async () => {
  native.use.mockResolvedValue("pasted" satisfies ClipboardUse);
  await render(ClipboardPanel);
  panel.show();
  const dialog = page.getByRole("dialog", { name: "Clipboard history" });
  await expect.element(dialog.getByText("github.com", { exact: true })).toBeVisible();
  await expect.element(dialog.getByText("Notepad", { exact: true })).toBeVisible();
  await dialog.getByRole("button", { name: "Paste git clone", exact: false }).click();
  expect(native.use).toHaveBeenCalledExactlyOnceWith("site", true);
  await expect.element(dialog).not.toBeInTheDocument();
  expect(page.getByRole("status").elements()).toHaveLength(0);
});

test("what a page cannot take is left on the clipboard with a hint", async () => {
  await render(ClipboardPanel);
  panel.show();
  await page.getByRole("button", { name: "Paste git clone", exact: false }).click();
  await expect.element(page.getByText("Copied. Press Ctrl+V to paste.")).toBeVisible();
});

test("the keyboard alone finds and pastes, and Escape gives the page its keys back", async () => {
  await render(ClipboardPanel);
  panel.show();
  const search = page.getByRole("searchbox", { name: "Search text, websites or apps" });
  await expect.element(search).toHaveFocus();
  await expect.element(entryOf("git clone")).toBeVisible();
  await userEvent.keyboard("{ArrowDown}{ArrowDown}{Enter}");
  expect(native.use).toHaveBeenLastCalledWith("app", true);

  panel.show();
  await search.fill("notepad");
  await expect.poll(() => page.getByRole("listitem").elements().length).toBe(1);
  await userEvent.keyboard("{Enter}");
  expect(native.use).toHaveBeenLastCalledWith("app", true);

  panel.show();
  await expect.element(search).toHaveFocus();
  await userEvent.keyboard("{Escape}");
  await expect.element(search).not.toBeInTheDocument();
  expect(native.panel).toHaveBeenLastCalledWith(false);
});

test("the full history opens in Settings", async () => {
  await render(ClipboardPanel);
  panel.show();
  await page.getByRole("button", { name: "Open full history in Settings" }).click();
  expect(native.run).toHaveBeenCalledWith("settings.clipboard");
  await expect
    .element(page.getByRole("dialog", { name: "Clipboard history" }))
    .not.toBeInTheDocument();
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

test("the panel stands still while its parts arrive, and a search brings none again", async () => {
  await render(ClipboardPanel);
  const seen = entrances();
  panel.show();
  const dialog = page.getByRole("dialog", { name: "Clipboard history" });
  await expect.element(dialog).toBeVisible();
  const plate = dialog.element();
  const parts = [...plate.children];
  const entered = () => seen.filter((node) => node === plate || node.parentElement === plate);
  await vi.waitFor(() => expect(entered()).toEqual(parts));
  await page.getByRole("searchbox", { name: "Search text, websites or apps" }).fill("notepad");
  await expect.poll(() => page.getByRole("listitem").elements().length).toBe(1);
  expect([...plate.children]).toEqual(parts);
  expect(entered()).toEqual(parts);
  native.cuts.mockClear();
  (plate as HTMLElement).style.width = "300px";
  await vi.waitFor(() => expectStill(plate, "clipboard-panel"));
});

test("turning the history on changes the panel's middle without entering again", async () => {
  native.settings = {};
  preferences.dispose();
  await preferences.init();
  await render(ClipboardPanel);
  const seen = entrances();
  panel.show();
  const dialog = page.getByRole("dialog", { name: "Clipboard history" });
  await expect.element(dialog).toBeVisible();
  const plate = dialog.element();
  const parts = [...plate.children];
  const entered = () => seen.filter((node) => node.parentElement === plate);
  await vi.waitFor(() => expect(entered()).toEqual(parts));
  await page.getByRole("button", { name: "Enable clipboard history" }).click();
  await expect.element(entryOf("git clone")).toBeVisible();
  expect([...plate.children]).toEqual(parts);
  expect(entered()).toEqual(parts);
});

test("the hint is cut to its own corners", async () => {
  await render(ClipboardPanel);
  panel.show();
  await page.getByRole("button", { name: "Paste git clone", exact: false }).click();
  await expect.element(page.getByText("Copied. Press Ctrl+V to paste.")).toBeVisible();
  await vi.waitFor(() => expectStill(document.querySelector(".ui-toast")!, "clipboard-toast"));
});
