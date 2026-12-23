import type { ClipboardItem, ClipboardList } from "$shared/ipc/bindings";

const HASH = "a".repeat(64);
const ago = (minutes: number) => Math.floor(Date.now() / 1000) - minutes * 60;

function entry(id: string, over: Partial<ClipboardItem>): ClipboardItem {
  return {
    id,
    text: null,
    image: null,
    thumbnail: null,
    width: null,
    height: null,
    chars: null,
    lines: null,
    bytes: 10,
    source: null,
    app: null,
    site_host: null,
    site_title: null,
    pinned: false,
    copied_at: ago(2),
    used_at: null,
    ...over,
  };
}

export const fromSite = entry("site", {
  text: "git clone https://example.test/repo",
  chars: 35,
  lines: 1,
  source: "zephium",
  app: "Zephium",
  site_host: "github.com",
  site_title: "Pull request #12",
});
export const fromApp = entry("app", {
  text: "Catatan rapat\nbaris kedua",
  chars: 25,
  lines: 2,
  source: "windows",
  app: "Notepad",
  copied_at: ago(180),
  used_at: ago(5),
});
export const picture = entry("picture", {
  image: `${HASH}.sealed`,
  thumbnail: `${HASH}.thumb.sealed`,
  width: 1920,
  height: 1080,
  bytes: 480_000,
  source: "windows",
  app: "Snipping Tool",
  pinned: true,
});
export const unknown = entry("unknown", {
  text: "tanpa sumber",
  chars: 12,
  lines: 1,
  source: "unknown",
});

/** Answers as the Rust commands do, from entries a test may change. */
export function history(items: ClipboardItem[]) {
  let kept = [...items];
  let locked = false;
  return {
    items: () => kept,
    set(next: ClipboardItem[]) {
      kept = next;
    },
    /** As after the profile moved to another Windows account. */
    lock(on: boolean) {
      locked = on;
    },
    list(
      kind: string,
      from: string,
      query: string,
      offset: number,
      limit: number,
    ): Promise<ClipboardList> {
      if (locked) return Promise.resolve({ items: [], matching: 0, total: kept.length, locked });
      const words = query.trim().toLowerCase();
      const found = kept.filter(
        (item) =>
          (kind === "all" ||
            (kind === "pinned" ? item.pinned : (kind === "image") === (item.image !== null))) &&
          (from === "all" || item.source === from) &&
          [item.text, item.site_host, item.site_title, item.app].some(
            (field) => words === "" || field?.toLowerCase().includes(words),
          ),
      );
      return Promise.resolve({
        items: found.slice(offset, offset + limit),
        matching: found.length,
        total: kept.length,
        locked,
      });
    },
  };
}
