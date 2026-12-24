import {
  commands,
  type ScreenshotArea,
  type ScreenshotCut,
  type ScreenshotKeep,
  type ScreenshotReply,
  type ScreenshotView,
} from "$shared/ipc/bindings";
import * as notices from "$session/notice.svelte";
import * as m from "$shared/i18n/messages";

type Ready = Extract<ScreenshotReply, { kind: "ready" }>;

/** The picture being cut, the last one taken, and whether one is on its way. */
let ready = $state.raw<Ready | null>(null);
let taken = $state.raw<ScreenshotView | null>(null);
let busy = $state(false);

export const choosing = () => ready;
export const lastTaken = () => taken;

const FAILED: ScreenshotReply = { kind: "refused", reason: "failed" };

function settle(reply: ScreenshotReply) {
  if (reply.kind === "ready") {
    ready = reply;
    // The keys of the choice come here; the page gets them back after it.
    void commands.clipboardPanel(true).catch(() => {});
  } else if (reply.kind === "taken") {
    taken = reply.shot;
  } else {
    notices.show(reply.reason === "no_page" ? m.screenshot_no_page() : m.screenshot_failed());
  }
}

async function run(work: () => Promise<ScreenshotReply>) {
  if (busy) return;
  busy = true;
  try {
    settle(await work());
  } catch {
    settle(FAILED);
  } finally {
    busy = false;
  }
}

function leave() {
  ready = null;
  void commands.clipboardPanel(false).catch(() => {});
}

export function take(area: ScreenshotArea) {
  return run(() => commands.screenshotTake(area));
}

/** The shortcut and the tray: opens the choice, or puts it away. */
export function toggle() {
  if (ready) cancel();
  else void take("region");
}

export function cancel() {
  const token = ready?.token;
  if (!token) return;
  leave();
  void commands.screenshotCancel(token).catch(() => {});
}

/** Keeps a part of the picture, all of it without one. */
export function finish(cut: ScreenshotCut | null, keep: ScreenshotKeep) {
  const token = ready?.token;
  if (!token || busy) return Promise.resolve();
  leave();
  return run(() => commands.screenshotFinish(token, cut, keep));
}

/** The whole page has to be taken anew, from the page itself. */
export function takeFull() {
  cancel();
  return take("full");
}

/** One saved elsewhere, such as Windows' own. */
export function announce(shot: ScreenshotView) {
  taken = shot;
}

export function dismiss(token: string) {
  if (taken?.token !== token) return;
  taken = null;
  void commands.screenshotAction(token, "release").catch(() => {});
}
