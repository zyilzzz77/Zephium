import { commands } from "$shared/ipc/bindings";

/** Whether the quick panel shows, and what the last choice there came to. */
let open = $state(false);
let notice = $state<{ text: "ready" | "failed"; seq: number } | null>(null);
let seq = 0;

export const isOpen = () => open;
export const lastNotice = () => notice;

export function show() {
  if (open) return;
  open = true;
  notice = null;
  // The page keeps its caret; only the keyboard comes here.
  void commands.clipboardPanel(true).catch(() => {});
}

/** Closes without a choice. `back` returns the keyboard to the page; a click
 *  elsewhere has already put it where it belongs. */
export function dismiss(back = true) {
  if (!open) return;
  open = false;
  if (back) void commands.clipboardPanel(false).catch(() => {});
}

export function toggle() {
  if (open) dismiss();
  else show();
}

/** Puts an entry into the page in front. When the page cannot take it, it is
 *  on the clipboard and the person is told how to paste it. */
export async function paste(id: string) {
  open = false;
  const outcome = await commands.clipboardUse(id, true).catch(() => "failed" as const);
  notice =
    outcome === "pasted" ? null : { text: outcome === "copied" ? "ready" : "failed", seq: ++seq };
}

export function dismissNotice() {
  notice = null;
}
