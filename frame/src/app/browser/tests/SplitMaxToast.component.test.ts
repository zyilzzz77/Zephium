import "$styles/global.css";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { cleanup, render } from "vitest-browser-svelte";
import { page } from "vitest/browser";
import { emitNativeEvent } from "$shared/testing/native-events";
import { tabs } from "$domain/tabs";
import { surface } from "$domain/surface";
import { uiCommands } from "$domain/ui-commands";
import Shell from "../Shell.svelte";

const native = vi.hoisted(() => ({
  cuts: vi.fn(async (_key: string, _cuts: unknown[]) => true),
}));

vi.mock("../WorkWorkspace.svelte", async () => await import("./StageStub.svelte"));
vi.mock("$features/tools", () => ({ loadToolSlot: () => import("./SplitToolStub.svelte") }));
vi.mock("$features/notes", () => ({ loadNotesPage: () => import("./StageStub.svelte") }));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    captionReplay: async () => {},
    downloadIndicatorRects: async () => false,
    prismPickerTab: async () => true,
    airspaceCuts: native.cuts,
    pagePermissionCardHost: async () => {},
    tabsBootstrap: async () => {},
    settingGet: async () => null,
    settingSet: async () => ({ accepted: true, operation_id: null }),
    sidebarSetHidden: async () => {},
    sidebarSetWidth: async () => {},
    sidebarPeek: async () => {},
    sidebarResize: async () => false,
    sidebarResizeGuide: async () => true,
  });
});

beforeEach(async () => {
  await page.viewport(900, 700);
  await surface.init();
  await tabs.init();
  await uiCommands.init();
});

afterEach(async () => {
  await cleanup();
  surface.dispose();
  tabs.dispose();
  uiCommands.dispose();
  vi.clearAllMocks();
});

test("the split limit's capsule stands still, cut to its own round ends", async () => {
  const seen: Element[] = [];
  const note = (event: Event) => seen.push(event.target as Element);
  document.addEventListener("animationstart", note);
  await render(Shell);
  emitNativeEvent("uiCommand", "split.max");
  await expect.element(page.getByText("Maximum 3 split tabs at a time.")).toBeVisible();
  const capsule = document.querySelector(".split-max-toast")!;
  const words = capsule.firstElementChild!;
  await vi.waitFor(() => expect(seen).toContain(words));
  document.removeEventListener("animationstart", note);
  expect(seen).not.toContain(capsule);
  expect(getComputedStyle(capsule).animationName).toBe("none");
  expect(getComputedStyle(capsule).opacity).toBe("1");

  const { x, y, width, height } = capsule.getBoundingClientRect();
  // Native does not round past what it is told: half the height is a capsule.
  await vi.waitFor(() =>
    expect(native.cuts.mock.calls.filter(([key]) => key === "split-toast")).toEqual([
      ["split-toast", [{ x, y, width, height, radius: height / 2 }]],
    ]),
  );
});
