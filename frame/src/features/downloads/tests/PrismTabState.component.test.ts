import { beforeEach, expect, test, vi } from "vitest";
import type { DetectedMediaView } from "$shared/ipc/bindings";
import { prism } from "../lib/prism.svelte";

type Listener = (event: { payload: unknown }) => void;
const native = vi.hoisted(() => ({
  listeners: new Map<string, Listener>(),
  pickerTab: vi.fn(),
}));

vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({ prismPickerTab: native.pickerTab });
});
vi.mock("$shared/ipc/native-events", () => {
  const event = (name: string) => ({
    listen: (listener: Listener) => {
      native.listeners.set(name, listener);
      return Promise.resolve(() => native.listeners.delete(name));
    },
  });
  return {
    events: {
      prismJobChanged: event("job"),
      prismToolsChanged: event("tools"),
      prismMediaDetected: event("media"),
      prismPickerRequested: event("picker"),
      prismNotice: event("notice"),
    },
  };
});

const media = {
  url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
  site: "youtube",
  title: "A very good video",
} as DetectedMediaView;
const report = (tab_id: string) =>
  native.listeners.get("media")?.({ payload: { tab_id, media: [media] } });

beforeEach(() => {
  prism.dispose();
  prism.closePicker();
  native.pickerTab.mockReset().mockResolvedValue(true);
  prism.init();
});

test("a closed tab's videos are forgotten", () => {
  prism.followTabs("space-a", ["one", "two"]);
  report("one");
  report("two");
  prism.followTabs("space-a", ["two"]);
  expect(prism.detected("one")).toEqual([]);
  expect(prism.detected("two")).toHaveLength(1);
});

test("showing another Space forgets nothing", () => {
  prism.followTabs("space-a", ["one", "two"]);
  report("one");
  prism.followTabs("space-b", ["three"]);
  expect(prism.detected("one")).toHaveLength(1);
  // Closed while the other Space was shown: gone once its Space is back.
  prism.followTabs("space-a", ["two"]);
  expect(prism.detected("one")).toEqual([]);
});

test("native knows which tab the picker is open for", () => {
  // A chrome that starts over has no picker, whatever native last heard.
  expect(native.pickerTab).toHaveBeenLastCalledWith(null);
  native.listeners.get("picker")?.({ payload: { tab_id: "one", media, lookup: null } });
  expect(native.pickerTab).toHaveBeenLastCalledWith("one");
  prism.closePicker();
  expect(native.pickerTab).toHaveBeenLastCalledWith(null);
  prism.openPicker(media, "two");
  expect(native.pickerTab).toHaveBeenLastCalledWith("two");
  prism.closePicker();
  expect(native.pickerTab).toHaveBeenLastCalledWith(null);
});
