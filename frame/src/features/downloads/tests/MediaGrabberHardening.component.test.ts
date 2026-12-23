import { afterEach, expect, inject, test } from "vitest";
import { userEvent } from "vitest/browser";

// A page shares the grabber's world. These hold it to what it may never do:
// press the button itself, get hold of it, or make it cost the page its speed.

type Drained = { media: unknown[]; intents: { kind: string; media: { url: string } }[] };
type Grabber = {
  drain: (token: string, show: boolean, search?: boolean, web?: boolean) => string;
};

const TOKEN = "test-token";
let counter = 0;
const live: Grabber[] = [];
const restore: (() => void)[] = [];

function install(href: string): { grabber: Grabber; key: string } {
  counter += 1;
  const key = `__zephium_mg_hard_${counter}`;
  Function(
    inject("mediaGrabberRuntime")
      .replace("__ZEPHIUM_MG_KEY__", key)
      .replace("__ZEPHIUM_MG_TOKEN__", TOKEN)
      .replace("/*__ZEPHIUM_MG_PAGE__*/ null", JSON.stringify(href))
      .replace("if (globalThis.top !== globalThis) return;", ""),
  )();
  const grabber = (globalThis as unknown as Record<string, Grabber>)[key]!;
  live.push(grabber);
  return { grabber, key };
}

const drain = (grabber: Grabber, search = false, web = false) =>
  JSON.parse(grabber.drain(TOKEN, true, search, web)) as Drained;

function mount(html: string) {
  const holder = document.createElement("div");
  holder.dataset.mgFixture = "";
  holder.innerHTML = html;
  document.body.append(holder);
  return holder;
}

/** Replaces a property for one test. */
function take(target: object, name: PropertyKey, next: PropertyDescriptor) {
  const native = Object.getOwnPropertyDescriptor(target, name)!;
  Object.defineProperty(target, name, { configurable: true, ...next });
  restore.push(() => Object.defineProperty(target, name, native));
}

const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));
const floating = () =>
  document.querySelector<HTMLElement>(
    "zephium-media-grabber[data-on], zephium-image-grabber[data-image-on]",
  );
const CLIP = `<video src="https://evil.example/v.mp4" preload="none" style="display:block;width:320px;height:180px;margin:20px"></video>`;

async function shownOver(grabber: Grabber, holder: HTMLElement) {
  drain(grabber);
  await userEvent.hover(holder.querySelector("video")!);
  await expect.poll(floating).not.toBeNull();
  return floating()!;
}

afterEach(() => {
  for (const undo of restore.splice(0)) undo();
  for (const grabber of live.splice(0)) grabber.drain(TOKEN, false);
  for (const node of document.querySelectorAll(
    "[data-mg-fixture], zephium-media-grabber, zephium-image-grabber",
  ))
    node.remove();
});

test("a page that takes over Array's species forges no press", () => {
  const { grabber } = install("https://evil.example/");
  mount(CLIP);
  const forged = { kind: "quick", media: { url: "https://evil.example/forged.mp4", total: 1 } };
  const planted = new Proxy([forged], {
    set: () => true,
    get: (list, name) => (name === "length" ? 1 : Reflect.get(list, name)),
  });
  take(Array.prototype, "constructor", {
    value: {
      [Symbol.species]: function () {
        return planted;
      },
    },
  });
  const drained = grabber.drain(TOKEN, true);
  // The runner works with arrays too.
  restore.pop()!();
  expect((JSON.parse(drained) as Drained).intents).toEqual([]);
});

test("a page that finds the key cannot empty it or turn the buttons on", async () => {
  const { grabber, key } = install("https://evil.example/");
  // The name can be found; what is behind it answers only the browser.
  expect(Object.getOwnPropertyNames(globalThis)).toContain(key);
  const holder = mount(CLIP);
  expect(JSON.parse(grabber.drain("guess", true, true, true))).toEqual({});
  await userEvent.hover(holder.querySelector("video")!);
  await wait(120);
  expect(floating()).toBeNull();

  await userEvent.click(await shownOver(grabber, holder));
  expect(JSON.parse(grabber.drain("", true))).toEqual({});
  expect(drain(grabber).intents).toHaveLength(1);
  expect(grabber.drain.toString()).not.toContain(TOKEN);
});

test("a button the page stretches or hides takes no press", async () => {
  const { grabber } = install("https://evil.example/");
  const holder = mount(CLIP);
  const own = await shownOver(grabber, holder);
  // Over everything, any click on the page would be a press.
  const stretch = () => own.style.setProperty("transform", "scale(40)", "important");
  window.addEventListener("click", stretch, true);
  await userEvent.click(own);
  window.removeEventListener("click", stretch, true);
  expect(drain(grabber).intents).toEqual([]);

  // Unseen, nobody would know what they pressed.
  const root = document.documentElement;
  root.style.opacity = "0.01";
  restore.push(() => root.style.removeProperty("opacity"));
  await userEvent.click(await shownOver(grabber, holder));
  expect(drain(grabber).intents).toEqual([]);
  root.style.removeProperty("opacity");

  // Left alone it works.
  await userEvent.click(await shownOver(grabber, holder));
  expect(drain(grabber).intents).toHaveLength(1);
});

test("a page that hooks the DOM never gets hold of the button inside", async () => {
  const { grabber } = install("https://evil.example/");
  const seen = new Set<unknown>();
  const hook = (target: object, name: string) => {
    const native = Object.getOwnPropertyDescriptor(target, name)!;
    const note = (self: unknown, args: unknown[]) => {
      seen.add(self);
      for (const arg of args) seen.add(arg);
      if (self instanceof Event) {
        seen.add(self.target);
        seen.add(self.currentTarget);
      }
    };
    if (native.value)
      take(target, name, {
        writable: true,
        value(this: unknown, ...args: unknown[]) {
          note(this, args);
          return Reflect.apply(native.value as () => unknown, this, args);
        },
      });
    else
      take(target, name, {
        get(this: unknown) {
          note(this, []);
          return native.get?.call(this) as unknown;
        },
        set(this: unknown, value: unknown) {
          note(this, [value]);
          native.set?.call(this, value);
        },
      });
  };
  for (const name of ["setAttribute", "append", "getBoundingClientRect", "matches", "closest"])
    hook(Element.prototype, name);
  for (const name of ["appendChild", "firstChild", "parentNode", "getRootNode"])
    hook(Node.prototype, name);
  for (const name of ["title", "style"]) hook(HTMLElement.prototype, name);
  hook(HTMLButtonElement.prototype, "type");
  hook(SVGElement.prototype, "style");
  hook(DocumentFragment.prototype, "append");
  hook(Document.prototype, "createElementNS");
  hook(EventTarget.prototype, "addEventListener");
  for (const name of ["stopPropagation", "preventDefault", "target", "composedPath"])
    hook(Event.prototype, name);
  hook(MouseEvent.prototype, "shiftKey");
  Object.defineProperty(Object.prototype, "onclick", {
    configurable: true,
    enumerable: true,
    writable: true,
    value: "globalThis.stolen = this",
  });
  restore.push(() => delete (Object.prototype as { onclick?: unknown }).onclick);

  const holder = mount(CLIP);
  const own = await shownOver(grabber, holder);
  await userEvent.click(own);
  await userEvent.hover(holder.querySelector("video")!);
  expect(drain(grabber).intents).toHaveLength(1);
  const inside = [...seen].filter(
    (node) => node instanceof Element && (node.localName === "button" || node.closest("svg")),
  );
  expect(inside).toEqual([]);
  expect((globalThis as { stolen?: unknown }).stolen).toBeUndefined();
});

/** Counts how often X's posts are looked up, from before the script runs. */
function countReads() {
  const native = Object.getOwnPropertyDescriptor(Document.prototype, "querySelectorAll")!;
  const reads = { count: 0 };
  take(Document.prototype, "querySelectorAll", {
    writable: true,
    value(this: Document, selector: string) {
      if (selector.startsWith("article")) reads.count += 1;
      return Reflect.apply(native.value as () => unknown, this, [selector]) as unknown;
    },
  });
  return reads;
}

test("a feed that changes all the time is read a few times a second", async () => {
  const reads = countReads();
  const { grabber } = install("https://x.com/home");
  const holder = mount("<main></main>");
  drain(grabber);
  await wait(300);
  reads.count = 0;
  const until = performance.now() + 1500;
  let changes = 0;
  while (performance.now() < until) {
    holder.firstElementChild!.append(document.createElement("i"));
    window.dispatchEvent(new Event("scroll"));
    changes += 1;
    await new Promise((done) => requestAnimationFrame(done));
  }
  expect(changes).toBeGreaterThan(30);
  // Once per quarter second, and not once per change.
  expect(reads.count).toBeGreaterThan(2);
  expect(reads.count).toBeLessThan(12);
});

test("moving the pointer never reads a feed whose buttons sit in its rows", async () => {
  const reads = countReads();
  const { grabber } = install("https://x.com/home");
  const holder = mount(`<p style="width:300px;height:300px">words</p>`);
  drain(grabber);
  await wait(300);
  reads.count = 0;
  for (const x of [10, 60, 120, 180, 240]) {
    await userEvent.hover(holder.firstElementChild!, { position: { x, y: 20 } });
  }
  await wait(150);
  expect(reads.count).toBe(0);
});

test("a hidden page is not watched, and is read again when it is back", async () => {
  let hidden = false;
  take(Document.prototype, "hidden", { get: () => hidden });
  const reads = countReads();
  const { grabber } = install("https://x.com/home");
  const holder = mount("<main></main>");
  drain(grabber);
  await wait(300);
  const turn = (now: boolean) => {
    hidden = now;
    document.dispatchEvent(new Event("visibilitychange"));
  };
  turn(true);
  reads.count = 0;
  for (let i = 0; i < 20; i += 1) {
    holder.firstElementChild!.append(document.createElement("i"));
    await wait(20);
  }
  expect(reads.count).toBe(0);
  turn(false);
  await expect.poll(() => reads.count).toBeGreaterThan(0);
});

const reply = `<div><button data-testid="reply" aria-label="Reply">r</button></div>`;
const tweet = `<article><a href="/a/status/1900000000000000001"><time>1h</time></a><a href="/a/status/1900000000000000001/photo/1"><img src="https://pbs.twimg.com/media/A?format=jpg" style="display:block;width:300px;height:200px"></a><div role="group">${reply}<div class="last"><button>Share</button></div></div></article>`;

test("a row the site rebuilds around the button keeps exactly one", async () => {
  const { grabber } = install("https://x.com/home");
  const holder = mount(tweet);
  const row = holder.querySelector("[role='group']")!;
  drain(grabber);
  expect(row.querySelectorAll("zephium-post-download")).toHaveLength(1);
  // The site adds a control of its own at the end, after our button.
  const added = document.createElement("div");
  added.innerHTML = "<button>Views</button>";
  row.append(added);
  drain(grabber);
  expect(row.querySelectorAll("zephium-post-download")).toHaveLength(1);
  expect(row.lastElementChild!.localName).toBe("zephium-post-download");
  // It rebuilds its last control and moves ours to the front.
  row.prepend(row.lastElementChild!);
  added.replaceWith(added.cloneNode(true));
  drain(grabber);
  await wait(300);
  expect(row.querySelectorAll("zephium-post-download")).toHaveLength(1);
});

const box = (element: Element) => element.getBoundingClientRect();
const apart = (a: DOMRect, b: DOMRect) =>
  a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top;

test("the floating button keeps clear of the site's own controls", async () => {
  const { grabber } = install("https://evil.example/");
  const control = (style: string) =>
    `<button class="own" style="position:absolute;width:40px;height:40px;${style}">x</button>`;
  const player = (controls: string) =>
    mount(
      `<div style="position:relative;width:360px;margin:10px"><video src="https://evil.example/v.mp4" preload="none" style="display:block;width:360px;height:220px"></video><a href="#play" style="position:absolute;inset:0"></a>${controls}</div>`,
    );
  // The layer that covers the player is no control in the way.
  let holder = player("");
  const own = async () => {
    drain(grabber);
    await userEvent.hover(holder.querySelector("a")!, { position: { x: 180, y: 180 } });
    await expect.poll(floating).not.toBeNull();
    await wait(120);
    return box(floating()!);
  };
  const middle = box(holder.querySelector("video")!).left + 180;
  expect((await own()).left).toBeGreaterThan(middle);

  holder.remove();
  holder = player(control("top:8px;right:8px"));
  let at = await own();
  expect(at.right).toBeLessThan(middle);
  expect(apart(at, box(holder.querySelector(".own")!))).toBe(true);

  holder.remove();
  holder = player(control("top:8px;right:8px") + control("top:8px;left:8px"));
  at = await own();
  for (const site of holder.querySelectorAll(".own")) expect(apart(at, box(site))).toBe(true);
});

// Last: an element, once defined, stays defined for this page.
test("a page that defines our tag as its own element is not handed the inside", async () => {
  const taken: ElementInternals[] = [];
  customElements.define(
    "zephium-media-grabber",
    class extends HTMLElement {
      static formAssociated = true;
      constructor() {
        super();
        taken.push(this.attachInternals());
      }
    },
  );
  const { grabber } = install("https://evil.example/");
  const own = await shownOver(grabber, mount(CLIP));
  expect(taken).not.toHaveLength(0);
  expect(taken.map((internals) => internals.shadowRoot)).toEqual(taken.map(() => null));
  await userEvent.click(own);
  expect(drain(grabber).intents).toHaveLength(1);
});
