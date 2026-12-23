import "$styles/global.css";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { page } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import type { ClipboardUse } from "$shared/ipc/bindings";
import { fromApp, fromSite, history, picture, unknown } from "$shared/testing/clipboard";

type Listener = (event: { payload: unknown }) => void;
const native = vi.hoisted(() => ({
  settings: {} as Record<string, string>,
  listeners: new Set<Listener>(),
  list: vi.fn(),
  text: vi.fn(),
  use: vi.fn(),
  pin: vi.fn(),
  remove: vi.fn(),
  clear: vi.fn(),
}));

vi.mock("$shared/platform", async (original) => ({
  ...(await original<typeof import("$shared/platform")>()),
  IS_WINDOWS: true,
  IS_MAC: false,
}));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    airspaceCuts: () => Promise.resolve(null as never),
    settingGet: async (key: string) => native.settings[key] ?? null,
    settingSet: async (key: string, value: string) => {
      native.settings[key] = value;
      return { accepted: true, operation_id: null };
    },
    clipboardList: native.list,
    clipboardText: native.text,
    clipboardUse: native.use,
    clipboardPin: native.pin,
    clipboardDelete: native.remove,
    clipboardClear: native.clear,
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
import ClipboardPage from "../components/sections/ClipboardPage.svelte";
import { shownSections } from "../lib/settings-model";
import * as settings from "../lib/settings-state.svelte";

const store = history([]);
const changed = () => {
  for (const listener of native.listeners) listener({ payload: {} });
};
const entryOf = (text: string) => page.getByRole("listitem").filter({ hasText: text });

beforeEach(async () => {
  store.set([fromSite, fromApp, picture, unknown]);
  store.lock(false);
  native.settings = { "clipboard.enabled": "true" };
  native.list.mockImplementation(store.list);
  native.text.mockResolvedValue("teks utuh");
  native.use.mockResolvedValue("copied" satisfies ClipboardUse);
  native.clear.mockResolvedValue(true);
  native.pin.mockImplementation(async (id: string, pinned: boolean) => {
    store.set(store.items().map((item) => (item.id === id ? { ...item, pinned } : item)));
    changed();
    return true;
  });
  native.remove.mockImplementation(async (id: string) => {
    store.set(store.items().filter((item) => item.id !== id));
    changed();
    return true;
  });
  await page.viewport(1000, 900);
  await preferences.init();
});

afterEach(() => {
  preferences.dispose();
  vi.clearAllMocks();
});

test("Settings shows each copy with its site or app and when it was copied", async () => {
  await render(ClipboardPage);
  const site = entryOf("git clone");
  await expect.element(site.getByText("github.com", { exact: true })).toBeVisible();
  await expect.element(site.getByText("Zephium", { exact: true })).toBeVisible();
  await expect.element(site.getByText("Pull request #12")).toBeVisible();
  await expect.element(site.getByText("2 minutes ago")).toBeVisible();
  const exact = new Intl.DateTimeFormat("en-US", { dateStyle: "medium", timeStyle: "short" });
  await expect.element(site.getByText(exact.format(fromSite.copied_at * 1000))).toBeVisible();
  await expect.element(site.getByText("35 characters")).toBeVisible();

  const app = entryOf("Catatan rapat");
  await expect.element(app.getByText("Notepad", { exact: true })).toBeVisible();
  await expect.element(app.getByText("Windows", { exact: true })).toBeVisible();
  await expect.element(app.getByText("Last used 5 minutes ago")).toBeVisible();
  await expect.element(app.getByText("25 characters, 2 lines")).toBeVisible();

  const shot = entryOf("Snipping Tool");
  await expect.element(shot.getByText("1920×1080, 469 KB")).toBeVisible();
  expect(shot.element().querySelector("img")?.getAttribute("src")).toBe(
    `http://zephium-media.localhost/clipboard/${picture.thumbnail}`,
  );
  await expect.element(entryOf("tanpa sumber").getByText("Unknown source")).toBeVisible();
});

test("source, type and search narrow the list together", async () => {
  await render(ClipboardPage);
  await expect.element(entryOf("git clone")).toBeVisible();
  const count = () => page.getByRole("listitem").elements().length;

  await page.getByRole("radio", { name: "Windows", exact: true }).click();
  await expect.poll(count).toBe(2);
  await page.getByRole("radio", { name: "Images", exact: true }).click();
  await expect.poll(count).toBe(1);
  await page.getByRole("radio", { name: "All", exact: true }).click();
  await page.getByRole("radio", { name: "Zephium", exact: true }).click();
  await expect.poll(count).toBe(1);
  await expect.element(entryOf("git clone")).toBeVisible();

  await page.getByRole("radio", { name: "All sources", exact: true }).click();
  const search = page.getByRole("searchbox", { name: "Search text, websites or apps" });
  await search.fill("GITHUB");
  await expect.poll(count).toBe(1);
  await search.fill("notepad");
  await expect.element(entryOf("Catatan rapat")).toBeVisible();
  await expect.poll(count).toBe(1);
  await search.fill("tidak ada");
  await expect.element(page.getByText("No items match your search or filters.")).toBeVisible();
});

test("an entry is copied, pinned and deleted from its row", async () => {
  await render(ClipboardPage);
  const app = entryOf("Catatan rapat");
  await app.getByRole("button", { name: "Copy", exact: true }).click();
  expect(native.use).toHaveBeenCalledWith("app", false);
  await expect.element(app.getByRole("status")).toHaveTextContent("Copied");
  await app.getByRole("button", { name: "Pin", exact: true }).click();
  await expect.element(app.getByRole("button", { name: "Unpin", exact: true })).toBeVisible();
  await app.getByRole("button", { name: "Delete", exact: true }).click();
  await expect.element(page.getByText("Catatan rapat")).not.toBeInTheDocument();
});

test("a long text opens whole and a picture opens larger", async () => {
  store.set([{ ...fromSite, chars: 2_000, lines: 40 }, picture]);
  await render(ClipboardPage);
  await page.getByRole("button", { name: "git clone", exact: false }).click();
  await expect.element(page.getByText("teks utuh")).toBeVisible();
  expect(native.text).toHaveBeenCalledWith("site");

  await page.getByRole("button", { name: "View larger" }).click();
  const dialog = page.getByRole("dialog", { name: "View larger" });
  await expect.element(dialog).toBeVisible();
  expect(dialog.element().querySelector("img")?.src).toContain(picture.image);
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect.element(dialog).not.toBeInTheDocument();
});

test("the switches save, and clearing asks first", async () => {
  await render(ClipboardPage);
  const record = page.getByRole("switch", { name: "Record source app and website hostname" });
  await expect.element(record).toBeChecked();
  await record.click();
  await expect.poll(() => native.settings["clipboard.record-source"]).toBe("false");

  await page.getByRole("button", { name: "Clear unpinned" }).click();
  expect(native.clear).not.toHaveBeenCalled();
  await page.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("button", { name: "Clear all history" }).click();
  await expect.element(page.getByText("pinned ones too", { exact: false })).toBeVisible();
  await page.getByRole("button", { name: "Delete", exact: true }).first().click();
  expect(native.clear).toHaveBeenCalledExactlyOnceWith(true);
});

test("a history of another Windows account says so, and clearing it starts over", async () => {
  store.lock(true);
  native.clear.mockImplementation(async () => {
    store.lock(false);
    store.set([]);
    changed();
    return true;
  });
  await render(ClipboardPage);
  await expect
    .element(page.getByRole("alert"))
    .toHaveTextContent("encrypted for another Windows account");
  expect(page.getByRole("listitem").elements()).toHaveLength(0);
  await page.getByRole("button", { name: "Clear all history" }).click();
  await page.getByRole("button", { name: "Delete", exact: true }).click();
  await expect.element(page.getByText("Nothing copied yet", { exact: false })).toBeVisible();
  expect(native.clear).toHaveBeenCalledWith(true);
});

test("an item that no longer opens says so and can still be deleted", async () => {
  store.set([{ ...fromApp, text: null }, picture]);
  await render(ClipboardPage);
  const lost = entryOf("This item can no longer be opened.");
  await expect.element(lost.getByText("Notepad", { exact: true })).toBeVisible();
  await lost.getByRole("button", { name: "Delete" }).click();
  await expect.poll(() => page.getByRole("listitem").elements().length).toBe(1);
});

test("the page is a Settings section and its shortcut leads to the recorder", async () => {
  expect(shownSections().some((section) => section.id === "clipboard")).toBe(true);
  settings.handleNativeSection("settings.section.clipboard");
  expect(settings.section()).toBe("clipboard");
  await render(ClipboardPage);
  await page.getByRole("button", { name: "Change" }).click();
  expect(settings.section()).toBe("shortcuts");
  expect(settings.highlighted()).toBe("keymap.clipboard.show");
});
