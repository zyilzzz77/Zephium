import * as tabDrag from "$session/tab-drag.svelte";
import { captureFrom, inStrip, playTo, type Origin } from "$shared/lib/plate-glide";

/** The current tab's plate, wherever the tab is drawn: a row, a tile, the rail. */
function plateOf(id: string | null): HTMLElement | null {
  if (!id) return null;
  const host = document.querySelector<HTMLElement>(`[data-zephium-tab-id="${CSS.escape(id)}"]`);
  if (!host) return null;
  return host.matches("[data-plate]") ? host : host.querySelector<HTMLElement>("[data-plate]");
}

/** Before the active tab changes: where its plate is drawn. */
export const capture = (id: string | null): Origin | null => captureFrom(plateOf(id));

/** After it changes: carry the plate to the tab that is now active. The top
 *  strip's tabs make way for one being dragged, so nothing glides among them. */
export function play(origin: Origin | null, id: string | null) {
  const plate = plateOf(id);
  if (tabDrag.draggedId() !== null && inStrip(plate)) return;
  playTo(origin, plate);
}
