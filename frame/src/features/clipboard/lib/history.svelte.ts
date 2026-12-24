import {
  commands,
  type ClipboardFrom,
  type ClipboardItem,
  type ClipboardKind,
} from "$shared/ipc/bindings";
import { events } from "$shared/ipc/native-events";

const PAGE = 40;
const TYPING_MS = 120;

/**
 * One view of the clipboard history: what it filters by, and the entries Rust
 * found. Searching happens there; this only asks again when the question or
 * the history changes. Call within a component: it stops with it.
 */
export function createHistory() {
  let kind = $state<ClipboardKind>("all");
  let from = $state<ClipboardFrom>("all");
  let query = $state("");
  let items = $state.raw<ClipboardItem[]>([]);
  let matching = $state(0);
  let loaded = $state(false);
  let failed = $state(false);
  let locked = $state(false);
  let shown = $state(PAGE);
  let request = 0;
  let answered = "";
  let edited = false;

  async function load() {
    const mine = ++request;
    const asked = `${kind} ${from} ${shown} ${query}`;
    // A longer list is read in pages, so what is shown stays in place.
    const found: ClipboardItem[] = [];
    for (;;) {
      const page = await commands
        .clipboardList(kind, from, query, found.length, PAGE)
        .catch(() => null);
      if (mine !== request) return;
      failed = page === null;
      loaded = true;
      if (page === null) return;
      found.push(...page.items);
      if (page.items.length === PAGE && found.length < shown) continue;
      // A copy always comes first, new or not, and in a full history the oldest
      // makes room for it: the count tells nothing, only what is first now.
      const next = items.find((old) => found.some((item) => item.id === old.id));
      edited = asked === answered && next?.id === found[0]?.id;
      answered = asked;
      items = found;
      matching = page.matching;
      locked = page.locked;
      return;
    }
  }

  $effect(() => {
    void kind;
    void from;
    void query;
    void shown;
    const timer = setTimeout(() => void load(), loaded && query ? TYPING_MS : 0);
    return () => clearTimeout(timer);
  });

  $effect(() => {
    let live = true;
    let stop: (() => void) | null = null;
    void events.clipboardChanged
      .listen(() => void load())
      .then((unlisten) => {
        if (live) stop = unlisten;
        else unlisten();
      });
    return () => {
      live = false;
      request++;
      stop?.();
    };
  });

  return {
    get kind() {
      return kind;
    },
    set kind(next) {
      kind = next;
      shown = PAGE;
    },
    get from() {
      return from;
    },
    set from(next) {
      from = next;
      shown = PAGE;
    },
    get query() {
      return query;
    },
    set query(next) {
      query = next;
      shown = PAGE;
    },
    items: () => items,
    loaded: () => loaded,
    failed: () => failed,
    /** Whether the entries belong to another Windows account. */
    locked: () => locked,
    more: () => items.length < matching,
    /** Whether the entries last changed by some going: the question is the one
     *  before, and nothing was copied. Not reactive. */
    edited: () => edited,
    showMore() {
      shown += PAGE;
    },
    /** Whether anything narrows the list, so an empty one says so. */
    narrowed: () => kind !== "all" || from !== "all" || query.trim() !== "",
  };
}
