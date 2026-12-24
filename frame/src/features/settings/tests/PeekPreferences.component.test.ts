import "$styles/global.css";
import { afterEach, expect, test, vi } from "vitest";
import { render } from "vitest-browser-svelte";
import { preferences } from "$domain/preferences";
import PeekPreferences from "../components/PeekPreferences.svelte";
import { fields } from "../lib/catalog";

const native = vi.hoisted(() => ({ get: vi.fn(), set: vi.fn() }));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    settingGet: native.get,
    settingSet: native.set,
    searchShortcutDefaults: async () => [],
  });
});

const stored = new Map<string, string>();
async function shown(values: Record<string, string> = {}) {
  stored.clear();
  for (const [key, value] of Object.entries(values)) stored.set(key, value);
  native.get.mockImplementation(async (key: string) => stored.get(key) ?? null);
  native.set.mockImplementation(async (key: string, value: string) => {
    stored.set(key, value);
    return { accepted: true, operation_id: null };
  });
  await preferences.init();
  return render(PeekPreferences);
}

afterEach(() => {
  preferences.dispose();
  vi.resetAllMocks();
});

test("Smart is the default, with its switches as they ship", async () => {
  const screen = await shown();
  await expect.element(screen.getByText("Smart (messages, email and sign-in)")).toBeVisible();
  for (const [name, on] of [
    ["Leave search results alone", true],
    ["Links from messages and email", true],
    ["Sign-in windows", true],
    ["Links from other apps", false],
    ["Remember size and position", true],
  ] as const) {
    const control = screen.getByRole("switch", { name });
    if (on) await expect.element(control).toBeChecked();
    else await expect.element(control).not.toBeChecked();
  }
  // Smart leaves search results alone whatever this says.
  await expect
    .element(screen.getByRole("switch", { name: "Leave search results alone" }))
    .toBeDisabled();
  await screen.getByRole("switch", { name: "Sign-in windows" }).click();
  await expect.poll(() => stored.get("peek.logins")).toBe("false");
});

test("what depends on opening by itself waits while nothing does", async () => {
  const screen = await shown({ "peek.trigger": "menu" });
  for (const name of [
    "Leave search results alone",
    "Links from messages and email",
    "Sign-in windows",
    "Links from other apps",
  ])
    await expect.element(screen.getByRole("switch", { name })).toBeDisabled();
  await expect
    .element(screen.getByRole("switch", { name: "Remember size and position" }))
    .toBeEnabled();
});

test("a kept place can be given up, once there is one", async () => {
  const screen = await shown({ "peek.frame": "20,30,500,400" });
  const reset = screen.getByRole("button", { name: "Reset" });
  await reset.click();
  await expect.poll(() => stored.get("peek.frame")).toBe("");
  await expect.element(reset).toBeDisabled();
});

test("search finds every row of it on the Tabs page", () => {
  const rows = Object.entries(fields).filter(([id]) => id.startsWith("peek."));
  expect(rows).toHaveLength(7);
  for (const [, field] of rows) expect(field.section).toBe("tabs");
});
