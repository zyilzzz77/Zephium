import "$styles/global.css";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import type { PrismJobView, PrismSettings } from "$shared/ipc/bindings";
import PrismDownloads from "../components/PrismDownloads.svelte";
import { prism } from "../lib/prism.svelte";

type Listener = (event: { payload: unknown }) => void;
const native = vi.hoisted(() => ({ job: null as Listener | null, list: vi.fn() }));

vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    prismPickerTab: () => Promise.resolve(true),
    prismToolsStatus: () => Promise.resolve(null as never),
    prismDownloadsList: native.list,
  });
});
vi.mock("$shared/ipc/native-events", () => {
  const silent = { listen: () => Promise.resolve(() => {}) };
  return {
    events: {
      prismJobChanged: {
        listen: (listener: Listener) => {
          native.job = listener;
          return Promise.resolve(() => {});
        },
      },
      prismToolsChanged: silent,
      prismMediaDetected: silent,
      prismPickerRequested: silent,
      prismNotice: silent,
    },
  };
});

const NOW = Date.now() / 1000;
const job = (id: string, patch: Partial<PrismJobView> = {}): PrismJobView => ({
  id,
  kind: "file",
  url: `https://example.com/${id}.bin`,
  file_name: `${id}.bin`,
  dir: "C:\\Downloads",
  status: "completed",
  bytes_done: 10,
  total_bytes: 10,
  speed_bps: 0,
  eta_secs: null,
  active_connections: 0,
  segments: [],
  storage_profile: "one",
  media_site: null,
  thumbnail_url: null,
  page_title: null,
  format_preset: null,
  error: null,
  error_detail: null,
  error_help: null,
  sign_in: null,
  via_fallback: false,
  created_at: NOW,
  ...patch,
});
/** Four groups, named so that the order read is run, held, day-*, old-*. */
const queue = [
  ...[0, 1, 2].map((at) => job(`old-${at}`, { created_at: NOW - 3 * 86_400 - at })),
  ...[0, 1, 2, 3, 4].map((at) => job(`day-${at}`, { created_at: NOW + 60 - at })),
  job("held", { status: "paused" }),
  job("run", { status: "downloading", total_bytes: 100 }),
];
const FIRST = ["run", "held", "day-0", "day-1", "day-2", "day-3", "day-4", "old-0"];
const listed = (jobs: PrismJobView[], space = "one") => ({
  space_id: space,
  space_name: space,
  storage_profile: space,
  settings: { max_connections: 8, max_concurrent: 3, speed_limit_kib: 0 } as PrismSettings,
  jobs,
  folder: "C:\\Downloads",
});

beforeEach(async () => {
  await page.viewport(1200, 1000);
  // The jobs outlive a page; every test opens it on none.
  native.list.mockResolvedValue(listed([]));
  await prism.load();
  native.list.mockResolvedValue(listed(queue));
  prism.init();
});

afterEach(async () => {
  prism.dispose();
  document.documentElement.removeAttribute("style");
  vi.clearAllMocks();
  await page.viewport(414, 896);
});

const rows = () => [...document.querySelectorAll<HTMLElement>("[data-group] li")];
const id = (row: HTMLElement) => row.dataset.motionKey;
const marked = () => document.querySelectorAll("[data-arriving]").length;
const styled = (row: Element) =>
  row.getAnimations().filter((animation) => animation instanceof CSSAnimation);
const arriving = () => rows().filter((row) => styled(row).length > 0);
const change = (next: PrismJobView) => native.job?.({ payload: { job: next } });
const frame = () => new Promise(requestAnimationFrame);

/** Holds what arrives on its way, however slow the machine. */
const hold = () => document.documentElement.style.setProperty("--motion-base", "60s");

/** Every row CSS sets arriving from now on, with how long it takes. */
function arrivals() {
  const seen: unknown[] = [];
  const read = (event: AnimationEvent) => {
    const row = event.target as HTMLElement;
    if (row.matches("li")) seen.push(styled(row)[0]?.effect?.getTiming().duration);
  };
  document.addEventListener("animationstart", read);
  onTestFinished(() => document.removeEventListener("animationstart", read));
  return seen;
}

/** What CSS sets a row doing at the moment it becomes a fading picture. */
function asItGoes(row: HTMLElement) {
  const seen: number[] = [];
  const observer = new MutationObserver(() => seen.push(styled(row).length));
  observer.observe(row, { attributeFilter: ["inert"] });
  onTestFinished(() => observer.disconnect());
  return seen;
}

/** The page around the list, which stays through a Space switch. */
function library() {
  const target = document.createElement("section");
  target.dataset.library = "downloads";
  document.body.append(target);
  onTestFinished(() => target.remove());
  return (profile: string) => render(PrismDownloads, { target, props: { profile } });
}

test("the first eight arrive in reading order across the groups, by opacity alone", async () => {
  hold();
  await render(PrismDownloads, { profile: "one" });
  await expect.poll(() => rows().length).toBe(10);
  expect(arriving().map(id)).toEqual(FIRST);
  const effects = arriving().map((row) => styled(row)[0]!.effect as KeyframeEffect);
  expect(effects.map((effect) => effect.getTiming().delay)).toEqual([
    0, 20, 40, 60, 80, 100, 120, 140,
  ]);
  for (const effect of effects) {
    expect(effect.getTiming().fill).toBe("backwards");
    const frames = effect.getKeyframes();
    const properties = frames.flatMap((each) =>
      Object.keys(each).filter(
        (key) => !["offset", "computedOffset", "easing", "composite"].includes(key),
      ),
    );
    expect(new Set(properties)).toEqual(new Set(["opacity"]));
    expect(frames.map((each) => each.opacity)).toEqual(["0", "1"]);
    expect(frames[0]!.easing).toBe("cubic-bezier(0.16, 1, 0.3, 1)");
  }
  expect(getComputedStyle(rows()[8]!).opacity).toBe("1");
});

test("it is short, and once it is over nothing makes a download arrive again", async () => {
  const seen = arrivals();
  await render(PrismDownloads, { profile: "one" });
  await expect.poll(() => seen.length).toBe(8);
  expect(seen).toEqual(FIRST.map(() => 200));
  await expect.poll(marked).toBe(0);
  seen.length = 0;

  const search = page.getByRole("searchbox", { name: "Search downloads" });
  await userEvent.fill(search, "old");
  await expect.poll(() => rows().length).toBe(3);
  await userEvent.fill(search, "");
  await expect.poll(() => rows().length).toBe(10);
  await userEvent.click(page.getByRole("radio", { name: "Paused 1" }));
  await expect.poll(() => rows().length).toBe(1);
  await userEvent.click(page.getByRole("radio", { name: "All 10" }));
  await expect.poll(() => rows().length).toBe(10);
  const run = queue.at(-1)!;
  change({ ...run, bytes_done: 50 });
  await expect.element(page.getByText("50 B / 100 B")).toBeVisible();
  change({ ...run, status: "completed" });
  await expect.element(page.getByText("Active (1)")).not.toBeInTheDocument();
  change(job("new"));
  await expect.poll(() => rows().length).toBe(11);
  await frame();
  expect(arriving()).toEqual([]);
  await frame();
  expect(seen).toEqual([]);
  expect(marked()).toBe(0);
});

test("a download that moves or is added while they arrive does not arrive itself", async () => {
  hold();
  await render(PrismDownloads, { profile: "one" });
  await expect.poll(() => arriving().length).toBe(8);
  change({ ...queue.at(-1)!, status: "completed" });
  change(job("new"));
  await expect.poll(() => rows().length).toBe(11);
  expect(arriving().map(id).sort()).toEqual(FIRST.filter((key) => key !== "run").sort());
});

test("the first download into an empty list is simply there", async () => {
  hold();
  native.list.mockResolvedValue(listed([]));
  await render(PrismDownloads, { profile: "one" });
  await expect.poll(() => prism.loading()).toBe(false);
  await frame();
  change(job("new"));
  await expect.poll(() => rows().length).toBe(1);
  expect(arriving()).toEqual([]);
});

test("a Space switched to and back does not arrive, and the page opened again does", async () => {
  hold();
  const show = library();
  const one = await show("one");
  await expect.poll(() => arriving().length).toBe(8);

  let answer = (_: ReturnType<typeof listed>) => {};
  native.list.mockReturnValue(new Promise((resolve) => (answer = resolve)));
  await one.unmount();
  const two = await show("two");
  // Over the list of the Space before it, until its own is there.
  expect(rows()).toHaveLength(10);
  expect(marked()).toBe(0);
  answer(listed([job("other", { storage_profile: "two" })], "two"));
  await expect.poll(() => rows().map(id)).toEqual(["other"]);
  expect(arriving()).toEqual([]);

  native.list.mockResolvedValue(listed(queue));
  await two.unmount();
  const back = await show("one");
  await expect.poll(() => rows().length).toBe(10);
  expect(arriving()).toEqual([]);

  await back.unmount();
  await library()("one");
  await expect.poll(() => arriving().length).toBe(8);
});

test("a download removed while it arrives fades where it was, and the others go on", async () => {
  hold();
  await render(PrismDownloads, { profile: "one" });
  await expect.poll(() => arriving().length).toBe(8);
  const gone = rows()[2]!;
  const before = rows().filter((row) => row !== gone);
  const running = before.flatMap(styled);
  const going = asItGoes(gone);
  native.list.mockResolvedValue(listed(queue.filter((each) => each.id !== "day-0")));
  await prism.load();
  await expect.poll(() => rows()).toEqual(before);
  expect(gone.inert).toBe(true);
  // One fade out, and no second arrival.
  expect(going).toEqual([0]);
  expect(styled(gone)).toEqual([]);
  expect(gone.getAnimations()).toHaveLength(1);
  expect(before.flatMap(styled)).toEqual(running);
  // The ninth took the eighth's place, not its arrival.
  expect(arriving()).toHaveLength(7);
  for (const animation of running) animation.finish();
  await expect.poll(marked).toBe(0);
});

test("reduced motion shows every download at once", async () => {
  document.documentElement.dataset.reduceMotion = "true";
  onTestFinished(() => void delete document.documentElement.dataset.reduceMotion);
  hold();
  const seen = arrivals();
  await render(PrismDownloads, { profile: "one" });
  await expect.poll(() => rows().length).toBe(10);
  expect(marked()).toBe(0);
  expect(arriving()).toEqual([]);
  expect(rows().map((row) => getComputedStyle(row).opacity)).toEqual(rows().map(() => "1"));
  await frame();
  await frame();
  expect(seen).toEqual([]);
});
