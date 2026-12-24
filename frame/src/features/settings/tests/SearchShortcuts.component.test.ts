import "$styles/global.css";
import { afterEach, expect, test, vi } from "vitest";
import { render } from "vitest-browser-svelte";
import { userEvent } from "vitest/browser";
import { preferences } from "$domain/preferences";
import SearchShortcuts from "../components/SearchShortcuts.svelte";

const native = vi.hoisted(() => ({ stored: "", reject: false }));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    settingGet: async (key: string) => (key === "search.shortcuts" ? native.stored : null),
    settingSet: async (_key: string, value: string) => {
      if (native.reject) return { accepted: false, operation_id: null };
      native.stored = value;
      return { accepted: true, operation_id: null };
    },
    searchShortcutDefaults: async () => [
      {
        id: "youtube",
        name: "YouTube",
        keywords: ["yt"],
        domain: "youtube.com",
        enabled: true,
        search_url: "https://youtube.com/?q={query}",
        home_url: "https://youtube.com/",
        suggestions: null,
      },
    ],
  });
});
vi.mock("$domain/operations", () => ({
  settle: async (admission: Promise<{ accepted: boolean }>) => {
    return { outcome: (await admission).accepted ? "deferred" : "rejected" };
  },
}));
afterEach(() => {
  preferences.dispose();
  native.stored = "";
  native.reject = false;
});

async function addExample(screen: Awaited<ReturnType<typeof render>>, keyword: string) {
  await userEvent.click(screen.getByRole("button", { name: "Add shortcut" }));
  await userEvent.fill(screen.getByRole("textbox", { name: "Name", exact: true }), "Example");
  await userEvent.fill(screen.getByRole("textbox", { name: "Keyword", exact: true }), keyword);
  await userEvent.fill(
    screen.getByRole("textbox", { name: "Search URL with {query}" }),
    "https://example.com/?q={query}",
  );
  await userEvent.click(screen.getByRole("button", { name: "Add", exact: true }));
}

test("toggles, edits, adds, removes and resets persisted shortcuts", async () => {
  await preferences.init();
  const screen = await render(SearchShortcuts);
  await userEvent.click(screen.getByRole("switch", { name: "Enable YouTube" }));
  await expect.poll(() => preferences.searchShortcuts()[0]?.enabled).toBe(false);
  // Switched off here, it stays in view.
  await expect.element(screen.getByRole("switch", { name: "Enable YouTube" })).toBeVisible();
  const keyword = screen.getByRole("textbox", { name: "Keyword, YouTube" });
  await userEvent.fill(keyword, "video");
  await userEvent.keyboard("{Enter}");
  await expect.poll(() => preferences.searchShortcuts()[0]?.keywords).toEqual(["video"]);
  await addExample(screen, "ex");
  await expect.poll(() => preferences.searchShortcuts().length).toBe(2);
  await userEvent.click(screen.getByRole("button", { name: "Remove shortcut, Example" }));
  await expect.poll(() => preferences.searchShortcuts().length).toBe(1);
  await userEvent.click(screen.getByRole("button", { name: "Reset shortcuts to defaults" }));
  await expect.poll(() => native.stored).toBe("");
  expect(preferences.searchShortcuts()[0]).toMatchObject({ enabled: true, keywords: ["yt"] });
});

test("duplicate keywords are refused without saving", async () => {
  await preferences.init();
  const screen = await render(SearchShortcuts);
  await addExample(screen, "YT");
  await expect.element(screen.getByRole("alert")).toBeVisible();
  expect(native.stored).toBe("");
});

test.each([
  { key: "Enter", isComposing: true },
  { key: "Escape", isComposing: true },
  { key: "Enter", isComposing: false, keyCode: 229 },
])("IME key $key leaves keyword composition alone ($isComposing)", async (event) => {
  await preferences.init();
  const screen = await render(SearchShortcuts);
  const keyword = screen.getByRole("textbox", { name: "Keyword, YouTube" });
  await userEvent.fill(keyword, "video");
  keyword.element().dispatchEvent(new KeyboardEvent("keydown", { ...event, bubbles: true }));
  await expect.element(keyword).toHaveFocus();
  await expect.element(keyword).toHaveValue("video");
  expect(native.stored).toBe("");

  await userEvent.keyboard("{Enter}");
  await expect.poll(() => preferences.searchShortcuts()[0]?.keywords).toEqual(["video"]);
});

test("a rejected keyword edit restores the saved keyword without a validation error", async () => {
  await preferences.init();
  const screen = await render(SearchShortcuts);
  const keyword = screen.getByRole("textbox", { name: "Keyword, YouTube" });
  native.reject = true;
  await userEvent.fill(keyword, "video");
  await userEvent.keyboard("{Enter}");
  await expect.poll(preferences.saveFailed).toBe(true);
  await expect.element(keyword).toHaveValue("yt");
  await expect.element(screen.getByRole("alert")).not.toBeInTheDocument();

  native.reject = false;
  await userEvent.fill(keyword, "video");
  await userEvent.keyboard("{Enter}");
  await expect.poll(() => preferences.searchShortcuts()[0]?.keywords).toEqual(["video"]);
});

/** YouTube as given and Maps, which is off. */
async function withMapsOff(youtube = true) {
  await preferences.init();
  const [first] = preferences.searchShortcuts();
  await preferences.set(
    "search.shortcuts",
    JSON.stringify([
      { ...first, enabled: youtube },
      { ...first, id: "maps", name: "Maps", keywords: ["map"], enabled: false },
    ]),
  );
}

test("the places that are off unfold under the ones in use, and leave when folded up", async () => {
  await withMapsOff();
  const screen = await render(SearchShortcuts);
  await screen.getByRole("button", { name: "1 more" }).click();
  const maps = screen.getByRole("switch", { name: "Enable Maps" });
  await expect.element(maps).toBeVisible();
  await expect.element(screen.getByRole("list", { name: "1 more" })).toBeVisible();
  await screen.getByRole("button", { name: "Show fewer" }).click();
  await expect.element(maps).not.toBeInTheDocument();
  await expect.element(screen.getByRole("switch", { name: "Enable YouTube" })).toBeVisible();
});

test("the last place that was off moves up without the card jumping", async () => {
  await withMapsOff();
  const screen = await render(SearchShortcuts);
  await screen.getByRole("button", { name: "1 more" }).click();
  await expect.element(screen.getByRole("list", { name: "1 more" })).toBeVisible();
  await expect.poll(() => screen.container.getAnimations({ subtree: true }).length).toBe(0);
  const seen = () => ({
    height: screen.container.getBoundingClientRect().height,
    rows: screen.container.querySelectorAll(".shortcut").length,
  });
  const before = seen();
  expect(before.rows).toBe(2);

  const maps = screen.getByRole("switch", { name: "Enable Maps" }).element();
  if (!(maps instanceof HTMLElement)) throw new Error("no switch");
  maps.click();
  for (let frame = 0; frame < 5; frame += 1) {
    await new Promise(requestAnimationFrame);
    expect(seen()).toEqual(before);
  }
  await expect.poll(() => preferences.searchShortcuts()[1]?.enabled).toBe(true);
  await expect.element(screen.getByRole("list", { name: "more" })).not.toBeInTheDocument();
});

test.each([
  { youtube: true, more: "1 more", line: '""' },
  { youtube: false, more: "2 more", line: "none" },
])("$more: a line parts them only from places above", async ({ youtube, more, line }) => {
  await withMapsOff(youtube);
  const screen = await render(SearchShortcuts);
  await screen.getByRole("button", { name: more }).click();
  const list = screen.getByRole("list", { name: more });
  await expect.element(list).toBeVisible();
  const first = list.element().firstElementChild;
  if (!first) throw new Error("no row");
  expect(getComputedStyle(first, "::before").content).toBe(line);
});
