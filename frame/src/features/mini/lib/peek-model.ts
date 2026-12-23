import type { PeekLayoutView, PeekRect, PeekView, TabView } from "$shared/ipc/bindings";
import { acceptMiniTab } from "./mini-model";

export type Rect = { x: number; y: number; width: number; height: number };
export type Cut = Rect & { radius: number };
export type Layout = { area: Rect; card: Rect; page: Rect };

/** Native numbers arrive as possibly missing; a missing one is no size. */
const rect = (from: PeekRect): Rect => ({
  x: from.x ?? 0,
  y: from.y ?? 0,
  width: from.width ?? 0,
  height: from.height ?? 0,
});
export const layoutOf = (from: PeekLayoutView | null | undefined): Layout | null =>
  from ? { area: rect(from.area), card: rect(from.card), page: rect(from.page) } : null;

/** The parts of the page area around the previewed page: what the chrome
 *  shows of itself there. They never reach over the page. */
export function surroundings({ area, page }: Layout): Cut[] {
  const right = page.x + page.width;
  const bottom = page.y + page.height;
  const areaRight = area.x + area.width;
  const areaBottom = area.y + area.height;
  return [
    { x: area.x, y: area.y, width: area.width, height: page.y - area.y, radius: 0 },
    { x: area.x, y: bottom, width: area.width, height: areaBottom - bottom, radius: 0 },
    { x: area.x, y: page.y, width: page.x - area.x, height: page.height, radius: 0 },
    { x: right, y: page.y, width: areaRight - right, height: page.height, radius: 0 },
  ].filter((cut) => cut.width > 0 && cut.height > 0);
}

/** The tab to show for a view: the newer of it and the one already shown. */
export function tabOf(current: TabView | null, next: PeekView): TabView | null {
  const tab = next.mini.tab;
  if (!tab || !current || current.id !== tab.id) return tab;
  return acceptMiniTab(current, tab) ? tab : current;
}

export const secure = (url: string | null) => url?.startsWith("https://") ?? false;
