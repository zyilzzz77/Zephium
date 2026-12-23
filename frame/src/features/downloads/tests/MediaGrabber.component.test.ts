import { afterEach, expect, inject, test } from "vitest";
import { userEvent } from "vitest/browser";

declare module "vitest" {
  export interface ProvidedContext {
    mediaGrabberRuntime: string;
  }
}

type Drained = {
  media: {
    url: string;
    site: string;
    title: string | null;
    thumbnail: string | null;
  }[];
  intents: {
    kind: "quick" | "picker";
    media: {
      url: string;
      title: string | null;
      images: string[];
      collection?: string | null;
      collectionArtist?: string | null;
      collectionType?: string | null;
      total?: number;
      tracks?: { artist: string; title: string }[];
    };
  }[];
};
type Installed = { drain: (token: string, show: boolean) => string };
type Grabber = { drain: (show: boolean) => string };

let counter = 0;
const live: Grabber[] = [];

/**
 * Runs the page script as WebView2 would, in this document. Two test-only
 * substitutions: a unique key per case, and the page address the script reads
 * (the browser always leaves it null). The top-frame guard is lifted because
 * the test runner itself is framed.
 */
function install(href: string, { openShadow = false } = {}): Grabber {
  counter += 1;
  const key = `__zephium_mg_test_${counter}`;
  let source = inject("mediaGrabberRuntime")
    .replace("__ZEPHIUM_MG_KEY__", key)
    .replace("__ZEPHIUM_MG_TOKEN__", key)
    .replace("/*__ZEPHIUM_MG_PAGE__*/ null", JSON.stringify(href))
    .replace("if (globalThis.top !== globalThis) return;", "");
  if (openShadow) source = source.replace('{ mode: "closed" }', '{ mode: "open" }');
  Function(source)();
  const installed = (globalThis as unknown as Record<string, Installed | undefined>)[key];
  if (!installed) throw new Error("the grabber did not install");
  const grabber: Grabber = { drain: (show) => installed.drain(key, show) };
  live.push(grabber);
  return grabber;
}

function drain(grabber: Grabber, show = true): Drained {
  return JSON.parse(grabber.drain(show)) as Drained;
}

function video(width: number, height: number, attrs: Record<string, string> = {}) {
  const element = document.createElement("video");
  element.style.cssText = `display:block;width:${width}px;height:${height}px;margin:40px 0 0 40px`;
  for (const [name, value] of Object.entries(attrs)) element.setAttribute(name, value);
  return element;
}

function mount(html: string | HTMLElement) {
  const holder = document.createElement("div");
  holder.dataset.mgFixture = "";
  if (typeof html === "string") holder.innerHTML = html;
  else holder.append(html);
  document.body.append(holder);
  return holder;
}

function pill() {
  const hosts = [...document.querySelectorAll<HTMLElement>("zephium-media-grabber")];
  return hosts.find((host) => host.hasAttribute("data-on")) ?? null;
}

/** Points at `target`, and gives the script its turn to look. */
async function hover(target: Element) {
  await userEvent.hover(target);
  await new Promise((done) => setTimeout(done, 150));
}

function pillOffset(host: HTMLElement) {
  const match = /translate\((-?\d+)px, (-?\d+)px\)/.exec(host.style.transform);
  return match ? { x: Number(match[1]), y: Number(match[2]) } : null;
}

afterEach(() => {
  for (const grabber of live.splice(0)) grabber.drain(false);
  for (const node of document.querySelectorAll("[data-mg-fixture], zephium-media-grabber"))
    node.remove();
});

test("finds a YouTube watch video under its canonical address", () => {
  const grabber = install("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=10s");
  mount(video(640, 360));
  const { media } = drain(grabber);
  expect(media).toHaveLength(1);
  expect(media[0]).toMatchObject({
    url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
    site: "youtube",
  });
});
function anchored() {
  return [...document.querySelectorAll<HTMLElement>("zephium-post-download")];
}

function inlineButton() {
  return document.querySelector<HTMLElement>("zephium-post-download");
}

test("finds YouTube Shorts under their canonical address", () => {
  const grabber = install("https://www.youtube.com/shorts/abcdefghijk");
  mount(video(300, 520));
  expect(drain(grabber).media[0]?.url).toBe("https://www.youtube.com/shorts/abcdefghijk");
});

test("resolves the exact TikTok post of a feed card", () => {
  const grabber = install("https://www.tiktok.com/foryou");
  const card = mount(
    `<article><a href="/@maker/video/7300000000000000001">post</a><div><div id="slot"></div></div></article>`,
  );
  card.querySelector("#slot")!.append(video(320, 560));
  expect(drain(grabber).media[0]).toMatchObject({
    url: "https://www.tiktok.com/@maker/video/7300000000000000001",
    site: "tiktok",
  });
});

test("finds an Instagram reel", () => {
  const grabber = install("https://www.instagram.com/reel/C1abcDEF234/");
  mount(video(360, 640));
  expect(drain(grabber).media[0]).toMatchObject({
    url: "https://www.instagram.com/reel/C1abcDEF234/",
    site: "instagram",
  });
});

test("finds a Facebook watch video", () => {
  const grabber = install("https://www.facebook.com/watch/?v=1234567890");
  mount(video(640, 360));
  expect(drain(grabber).media[0]).toMatchObject({
    url: "https://www.facebook.com/watch/?v=1234567890",
    site: "facebook",
  });
});

test("offers a plain HTML5 video file directly", () => {
  const grabber = install("https://example.com/article");
  mount(video(480, 270, { src: "https://cdn.example.com/clip.mp4", preload: "none" }));
  expect(drain(grabber).media[0]).toMatchObject({
    url: "https://cdn.example.com/clip.mp4",
    site: "video",
  });
});

test("a file on another site is named by the page that shows it", () => {
  // Presses count only for the site the tab shows, so the file's own address
  // would be refused; yt-dlp finds it from the page.
  const page = "https://news.example/story?id=7";
  for (const [file, named] of [
    ["https://cdn.other.net/clip.mp4", page],
    ["https://evilnews.example/clip.mp4", page],
    ["https://media.news.example/clip.mp4", "https://media.news.example/clip.mp4"],
    ["https://news.example/clip.mp4", "https://news.example/clip.mp4"],
  ] as const) {
    const grabber = install(page);
    const holder = mount(video(640, 360, { src: file, preload: "none" }));
    expect(drain(grabber).media.map((media) => media.url)).toEqual([named]);
    grabber.drain(false);
    holder.remove();
  }
});

test("ignores videos smaller than 240×140", () => {
  const grabber = install("https://example.com/article");
  mount(video(200, 120, { src: "https://cdn.example.com/tiny.mp4", preload: "none" }));
  expect(drain(grabber).media).toEqual([]);
});

// ── The floating round button: Facebook and plain <video> pages ─────────

test("a plain video gets one round icon, top-right, with no text", async () => {
  const grabber = install("https://www.facebook.com/watch/?v=1234567890");
  const player = video(640, 360);
  mount(player);
  drain(grabber);
  await hover(player);
  const host = pill();
  expect(host).not.toBeNull();
  const box = host!.getBoundingClientRect();
  // An icon, not a "Download | ▾ | ×" pill.
  expect(Math.round(box.width)).toBe(36);
  expect(Math.round(box.height)).toBe(36);
  expect(host!.textContent).toBe("");
  const rect = player.getBoundingClientRect();
  const x = pillOffset(host!)?.x ?? 0;
  expect(x).toBeGreaterThan(rect.left + rect.width / 2);
  expect(x).toBeLessThanOrEqual(Math.round(rect.right - 12));
});

test("keeps the floating icon hidden while the Space turns it off", async () => {
  const grabber = install("https://example.com/article");
  const player = video(640, 360, { src: "https://cdn.example.com/clip.mp4" });
  mount(player);
  drain(grabber, false);
  await hover(player);
  expect(pill()).toBeNull();
});

test("a click downloads; Shift+click and a right click open the picker", async () => {
  const grabber = install("https://example.com/article");
  // Narrow enough to sit inside the test runner's viewport.
  const player = video(320, 180, { src: "https://cdn.example.com/clip.mp4" });
  mount(player);
  drain(grabber);
  await hover(player);
  await userEvent.click(pill()!);
  let drained = drain(grabber);
  expect(drained.intents.map((intent) => intent.kind)).toEqual(["quick"]);
  expect(drained.intents[0]?.media.url).toBe("https://cdn.example.com/clip.mp4");

  await hover(player);
  await userEvent.click(pill()!, { modifiers: ["Shift"] });
  drained = drain(grabber);
  expect(drained.intents.map((intent) => intent.kind)).toEqual(["picker"]);

  await hover(player);
  await userEvent.click(pill()!, { button: "right" });
  drained = drain(grabber);
  expect(drained.intents.map((intent) => intent.kind)).toEqual(["picker"]);
});

test("a press the page forges never becomes an intent", async () => {
  const grabber = install("https://example.com/article");
  const player = video(320, 180, { src: "https://cdn.example.com/clip.mp4" });
  mount(player);
  drain(grabber);
  await hover(player);
  const host = pill()!;
  host.dispatchEvent(new MouseEvent("click", { bubbles: true, composed: true }));
  host.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, composed: true }));
  expect(drain(grabber).intents).toEqual([]);
});

test("the floating icon is styled without a style element, so a page's CSP cannot strip it", () => {
  // Facebook keeps it on the video in view, no pointer needed.
  const grabber = install("https://www.facebook.com/watch/?v=1234567890");
  mount(video(320, 180));
  drain(grabber);
  const host = pill()!;
  expect(host.style.getPropertyValue("position")).toBe("fixed");
  expect(host.style.getPropertyPriority("position")).toBe("important");
});

/** A feed's gesture layer: sits over the player and takes every pointer event. */
function overlay() {
  const layer = document.createElement("div");
  layer.style.cssText = "position:absolute;inset:0;z-index:5;background:transparent";
  return layer;
}

function nest(depth: number, leaf: HTMLElement) {
  let node: HTMLElement = leaf;
  for (let i = 0; i < depth; i += 1) {
    const wrap = document.createElement("div");
    wrap.append(node);
    node = wrap;
  }
  return node;
}

/** An image the page shows from `src`, without loading it (tests stay offline). */
function photo(src: string, width = 400, height = 400, alt = "") {
  const img = document.createElement("img");
  img.alt = alt;
  img.style.cssText = `display:block;width:${width}px;height:${height}px`;
  Object.defineProperty(img, "currentSrc", { value: src });
  return img;
}

// ── YouTube: beside Share ────────────────────────────────────────────────

/** The watch page's action row: like, Share, Save, each in its view model. */
function watchActions() {
  const holder = mount(`
    <ytd-watch-metadata><h1><yt-formatted-string>Never Gonna Give You Up</yt-formatted-string></h1>
      <div id="actions"><div id="top-level-buttons-computed" style="display:flex;gap:8px">
        <segmented-like-dislike-button-view-model><button aria-label="like this video">Like</button></segmented-like-dislike-button-view-model>
        <yt-button-view-model id="share"><button aria-label="Share" style="background:rgb(242, 242, 242);color:rgb(15, 15, 15)">Share</button></yt-button-view-model>
        <yt-button-view-model><button aria-label="Save">Save</button></yt-button-view-model>
      </div></div>
    </ytd-watch-metadata>`);
  holder.append(video(640, 360));
  return holder;
}

test("a YouTube watch page gets one icon right after Share and no floating pill", async () => {
  const grabber = install("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=10s", {
    openShadow: true,
  });
  const holder = watchActions();
  drain(grabber);
  const share = holder.querySelector("#share")!;
  expect(anchored()).toHaveLength(1);
  expect(share.nextElementSibling).toBe(inlineButton());
  // Its colours are the Share button's own, so it reads in light and dark.
  expect(inlineButton()!.style.getPropertyValue("color")).toBe("rgb(15, 15, 15)");
  const inner = inlineButton()!.shadowRoot!.querySelector("button")!;
  expect(inner.title).toBe("Choose video or audio quality");
  expect(inner.getAttribute("aria-label")).toBe("Choose video or audio quality");
  await hover(holder.querySelector("video")!);
  expect(pill()).toBeNull();

  await userEvent.click(inlineButton()!);
  let { intents } = drain(grabber);
  expect(intents).toHaveLength(1);
  expect(intents[0]).toMatchObject({
    kind: "picker",
    media: {
      url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
      title: "Never Gonna Give You Up",
    },
  });
  // Opening the picker never flashes "Starting…" or "Downloading".
  expect(inner.title).toBe("Choose video or audio quality");
  await new Promise((resolve) => setTimeout(resolve, 500));
  expect(inner.title).toBe("Choose video or audio quality");

  await userEvent.click(inlineButton()!, { button: "right" });
  ({ intents } = drain(grabber));
  expect(intents.map((intent) => intent.kind)).toEqual(["picker"]);
  await userEvent.click(inlineButton()!, { modifiers: ["Shift"] });
  ({ intents } = drain(grabber));
  expect(intents.map((intent) => intent.kind)).toEqual(["picker"]);
});

test("YouTube's SPA navigation never duplicates the icon beside Share", () => {
  const grabber = install("https://www.youtube.com/watch?v=dQw4w9WgXcQ");
  const holder = watchActions();
  for (let i = 0; i < 4; i += 1) drain(grabber);
  expect(anchored()).toHaveLength(1);
  // YouTube re-renders its row for the next video: the old button goes with
  // it and the new row gets exactly one.
  const row = holder.querySelector("#top-level-buttons-computed")!;
  row.innerHTML = `<yt-button-view-model id="share2"><button aria-label="Share">Share</button></yt-button-view-model><yt-button-view-model><button aria-label="Clip">Clip</button></yt-button-view-model>`;
  drain(grabber);
  drain(grabber);
  expect(anchored()).toHaveLength(1);
  expect(holder.querySelector("#share2")!.nextElementSibling).toBe(inlineButton());
});

test("each YouTube Short gets one round icon in its action bar, after Share", async () => {
  const grabber = install("https://www.youtube.com/shorts/abcdefghijk");
  const holder = mount(`
    <ytd-reel-video-renderer is-active>
      <reel-action-bar-view-model style="display:flex;flex-direction:column">
        <like-button-view-model><button aria-label="Like">Like</button></like-button-view-model>
        <div id="comments-button"><button aria-label="Comments">Comments</button></div>
        <div id="share-button"><button aria-label="Share">Share</button><span>Share</span></div>
        <div id="remix-button"><button aria-label="Remix">Remix</button></div>
      </reel-action-bar-view-model>
    </ytd-reel-video-renderer>`);
  holder.append(video(300, 520));
  drain(grabber);
  drain(grabber);
  expect(anchored()).toHaveLength(1);
  // After Share's whole unit (button and its caption), so above Remix.
  expect(holder.querySelector("#share-button")!.nextElementSibling).toBe(inlineButton());
  expect(Math.round(inlineButton()!.getBoundingClientRect().height)).toBe(48);
  await userEvent.click(inlineButton()!);
  expect(drain(grabber).intents[0]).toMatchObject({
    kind: "picker",
    media: { url: "https://www.youtube.com/shorts/abcdefghijk" },
  });
});

test("a YouTube SPA page is named by its own title, not the site's", () => {
  const previous = document.title;
  try {
    document.title = "YouTube";
    const grabber = install("https://www.youtube.com/watch?v=dQw4w9WgXcQ");
    const holder = mount(
      `<ytd-watch-metadata><h1><yt-formatted-string>Never Gonna Give You Up</yt-formatted-string></h1></ytd-watch-metadata>`,
    );
    holder.append(video(640, 360));
    expect(drain(grabber).media[0]?.title).toBe("Never Gonna Give You Up");
    holder.querySelector("ytd-watch-metadata")!.remove();
    document.title = "(3) About You - YouTube";
    expect(drain(grabber).media[0]?.title).toBe("About You");
    document.title = "YouTube";
    expect(drain(grabber).media[0]?.title).toBeNull();
  } finally {
    document.title = previous;
  }
});

// ── TikTok: right below Comment ─────────────────────────────────────────

/** A post's vertical action bar: Like, Comment (with its count), Bookmark, Share. */
function tiktokActions(prefix = "") {
  const bar = document.createElement("section");
  bar.style.cssText = "display:flex;flex-direction:column;width:56px";
  for (const name of ["like", "comment", "undefined", "share"]) {
    const item = document.createElement("div");
    item.dataset.action = name;
    item.innerHTML = `<button><span data-e2e="${prefix}${name}-icon" style="display:block;width:48px;height:48px;border-radius:50%;background:rgb(241, 241, 242);color:rgb(22, 24, 35)"></span></button><strong data-e2e="${prefix}${name}-count">12</strong>`;
    bar.append(item);
  }
  return bar;
}

test("a TikTok For You video gets one round icon right below Comment", async () => {
  const grabber = install("https://www.tiktok.com/foryou");
  const card = document.createElement("div");
  card.dataset.e2e = "recommend-list-item-container";
  card.innerHTML = `<span data-e2e="video-author-uniqueid">maker.one</span><div data-e2e="video-desc">Sunset run</div>`;
  const wrapper = document.createElement("div");
  wrapper.id = "xgwrapper-0-7350000000000000123";
  wrapper.style.position = "relative";
  wrapper.append(video(300, 520), overlay());
  const bar = tiktokActions();
  card.append(wrapper, bar);
  mount(card);
  drain(grabber);
  drain(grabber);
  expect(anchored()).toHaveLength(1);
  // Below the whole Comment item (icon and count), above Bookmark.
  const comment = bar.querySelector('[data-action="comment"]')!;
  expect(comment.nextElementSibling).toBe(inlineButton());
  expect(Math.round(inlineButton()!.getBoundingClientRect().height)).toBe(48);
  await hover(wrapper);
  expect(pill()).toBeNull();
  await userEvent.click(inlineButton()!);
  const { intents } = drain(grabber);
  expect(intents[0]).toMatchObject({
    kind: "quick",
    media: {
      url: "https://www.tiktok.com/@maker.one/video/7350000000000000123",
      title: "Sunset run",
      images: [],
    },
  });
});

test("a TikTok card never borrows the next card's address", () => {
  const grabber = install("https://www.tiktok.com/");
  const holder = mount(`
    <div data-e2e="recommend-list-item-container" id="one"><div id="xgwrapper-0-7350000000000000111"></div></div>
    <div data-e2e="recommend-list-item-container"><a href="/@other/video/7350000000000000999">next</a></div>`);
  holder.querySelector("#xgwrapper-0-7350000000000000111")!.append(video(300, 520));
  expect(drain(grabber).media.map((item) => item.url)).toEqual([
    "https://www.tiktok.com/@_/video/7350000000000000111",
  ]);
});

test("a TikTok card is named by its caption, never the site's slogan", () => {
  const previous = document.title;
  try {
    document.title = "TikTok - Make Your Day";
    const grabber = install("https://www.tiktok.com/foryou");
    const card = document.createElement("div");
    card.dataset.e2e = "recommend-list-item-container";
    card.innerHTML = `<div data-e2e="video-desc">Sunset run at the beach #fyp</div><span data-e2e="video-author-uniqueid">maker.one</span>`;
    const wrapper = document.createElement("div");
    wrapper.id = "xgwrapper-0-7350000000000000123";
    wrapper.append(video(300, 520));
    card.append(wrapper);
    mount(card);
    expect(drain(grabber).media[0]?.title).toBe("Sunset run at the beach #fyp");
    card.querySelector("[data-e2e='video-desc']")!.remove();
    expect(drain(grabber).media[0]?.title).toBe("@maker.one on TikTok");
  } finally {
    document.title = previous;
  }
});

/** TikTok's photo carousel (#fotoslide): slides from its image CDN, no video. */
function fotoslide(count: number) {
  const swiper = document.createElement("div");
  swiper.className = "swiper";
  swiper.style.cssText = "display:flex;overflow:hidden;width:300px";
  for (let i = 1; i <= count; i += 1) {
    const slide = photo(`https://p16-sign-sg.tiktokcdn.com/obj/photo${i}.jpeg?x=1`, 300, 400);
    slide.style.flex = "none";
    swiper.append(slide);
  }
  return swiper;
}

test("a TikTok For You photo post saves every slide from below Comment", async () => {
  const grabber = install("https://www.tiktok.com/foryou");
  const card = document.createElement("div");
  card.dataset.e2e = "recommend-list-item-container";
  card.innerHTML = `<a href="/@maker.one/photo/7350000000000000777">post</a><div data-e2e="video-desc">Five frames</div>`;
  card.append(fotoslide(5), tiktokActions());
  mount(card);
  drain(grabber);
  expect(anchored()).toHaveLength(1);
  expect(pill()).toBeNull();
  await userEvent.click(inlineButton()!);
  const { intents } = drain(grabber);
  expect(intents[0]?.media.url).toBe("https://www.tiktok.com/@maker.one/photo/7350000000000000777");
  expect(intents[0]?.media.title).toBe("Five frames");
  expect(intents[0]?.media.images).toEqual(
    Array.from(
      { length: 5 },
      (_, i) => `https://p16-sign-sg.tiktokcdn.com/obj/photo${i + 1}.jpeg?x=1`,
    ),
  );
});

test("TikTok Search: a #fotoslide post opened in the modal is found and saved whole", async () => {
  // The modal keeps the search page's address; the post names its own.
  const grabber = install("https://www.tiktok.com/search?q=sunset");
  const results = mount(
    `<div data-e2e="search_top-item-list"><a href="/@other/video/7350000000000000999">result</a></div>`,
  );
  const modal = document.createElement("div");
  modal.setAttribute("role", "dialog");
  modal.innerHTML = `<span data-e2e="browse-username">maartenfaez</span><div data-e2e="browse-video-desc">Ten photos from the coast #fotoslide</div><p data-e2e="browse-video-link">https://www.tiktok.com/@maartenfaez/photo/7692396581202513160?is_from_webapp=1</p>`;
  modal.append(fotoslide(10), tiktokActions("browse-"));
  results.append(modal);
  drain(grabber);
  drain(grabber);
  expect(anchored()).toHaveLength(1);
  const comment = modal.querySelector('[data-action="comment"]')!;
  expect(comment.nextElementSibling).toBe(inlineButton());
  await userEvent.click(inlineButton()!);
  const { intents } = drain(grabber);
  expect(intents[0]).toMatchObject({
    kind: "quick",
    media: {
      url: "https://www.tiktok.com/@maartenfaez/photo/7692396581202513160",
      title: "Ten photos from the coast #fotoslide",
    },
  });
  expect(intents[0]!.media.images).toHaveLength(10);
});

test("TikTok Search: a video modal resolves its own post, and Shift+click picks quality", async () => {
  const grabber = install("https://www.tiktok.com/search?q=sunset");
  const modal = document.createElement("div");
  modal.innerHTML = `<span data-e2e="browse-username">maker.one</span>`;
  const wrapper = document.createElement("div");
  wrapper.id = "xgwrapper-0-7350000000000000456";
  wrapper.append(video(300, 520));
  modal.append(wrapper, tiktokActions("browse-"));
  mount(modal);
  drain(grabber);
  await userEvent.click(inlineButton()!, { modifiers: ["Shift"] });
  const { intents } = drain(grabber);
  expect(intents[0]).toMatchObject({
    kind: "picker",
    media: { url: "https://www.tiktok.com/@maker.one/video/7350000000000000456", images: [] },
  });
});

// ── Instagram: after Share and its count ────────────────────────────────

test("an Instagram feed video deep inside its post resolves the post's permalink", () => {
  const grabber = install("https://www.instagram.com/");
  const article = document.createElement("article");
  article.style.position = "relative";
  article.innerHTML = `<header><a href="/maker/">maker</a></header>`;
  article.append(nest(20, video(400, 400)), overlay());
  const footer = document.createElement("div");
  footer.innerHTML = `<a href="/p/C1abcDEF234/"><time datetime="2026-12-01">1d</time></a>`;
  article.append(footer);
  mount(article);
  expect(drain(grabber).media[0]).toMatchObject({
    url: "https://www.instagram.com/p/C1abcDEF234/",
    site: "instagram",
  });
  // Instagram never shows the floating button.
  expect(pill()).toBeNull();
});

test("an Instagram photo post offers its photo, not an avatar", () => {
  const grabber = install("https://www.instagram.com/");
  const article = document.createElement("article");
  const avatar = document.createElement("img");
  avatar.alt = "maker's profile picture";
  avatar.style.cssText = "display:block;width:32px;height:32px";
  const shot = photo(
    "https://scontent-sin6-1.cdninstagram.com/v/t51/123_n.jpg?stp=x",
    400,
    400,
    "Sunset over the bay",
  );
  article.append(avatar, nest(16, shot));
  const footer = document.createElement("div");
  footer.innerHTML = `<a href="/p/CphotoPost1/"><time>2h</time></a>`;
  article.append(footer);
  mount(article);
  expect(drain(grabber).media[0]).toEqual({
    url: "https://www.instagram.com/p/CphotoPost1/",
    site: "instagram",
    title: "Sunset over the bay",
    thumbnail: "https://scontent-sin6-1.cdninstagram.com/v/t51/123_n.jpg?stp=x",
  });
  expect(pill()).toBeNull();
});

test("an Instagram photo from anywhere but its CDN is not offered", () => {
  const grabber = install("https://www.instagram.com/");
  const article = document.createElement("article");
  article.append(photo("https://evil.example/123.jpg"));
  mount(article);
  expect(drain(grabber).media).toEqual([]);
});

test("Instagram Reels resolve the reel the page shows, without a floating button", () => {
  const grabber = install("https://www.instagram.com/reels/C9reelCode1/");
  const slide = document.createElement("div");
  slide.style.position = "relative";
  slide.append(video(360, 640), overlay());
  mount(slide);
  expect(drain(grabber).media[0]?.url).toBe("https://www.instagram.com/reel/C9reelCode1/");
  expect(pill()).toBeNull();
});

/**
 * Instagram's action row: Like, Comment, Share (each an svg in a
 * role=button), each with its count beside the button when `counts`.
 */
function actionRow(shareLabel = "Share", counts = false) {
  const row = document.createElement("section");
  row.style.cssText = "display:flex;gap:8px;color:rgb(10, 20, 30)";
  for (const label of ["Like", "Comment", shareLabel]) {
    const wrap = document.createElement("span");
    wrap.dataset.action = label;
    wrap.innerHTML =
      `<div role="button" tabindex="0"><svg aria-label="${label}" width="24" height="24" viewBox="0 0 24 24"><path d="M0 0h24v24H0z"/></svg></div>` +
      (counts ? `<span class="count">388</span>` : "");
    row.append(wrap);
  }
  return row;
}

function carousel(count: number, counts = false) {
  const article = document.createElement("article");
  const header = document.createElement("header");
  header.innerHTML = `<a href="/maker.one/"><span>maker.one</span></a>`;
  header.append(
    photo("https://scontent.cdninstagram.com/v/avatar.jpg", 32, 32, "maker.one's profile picture"),
  );
  const list = document.createElement("ul");
  list.style.cssText =
    "display:flex;overflow:hidden;width:400px;list-style:none;margin:0;padding:0";
  for (let i = 1; i <= count; i += 1) {
    const li = document.createElement("li");
    li.style.cssText = "flex:none";
    li.append(photo(`https://scontent.cdninstagram.com/v/t51/slide${i}_n.jpg?stp=dst`));
    list.append(li);
  }
  const caption = document.createElement("h1");
  caption.textContent = "Ten photos from the coast";
  const footer = document.createElement("div");
  footer.innerHTML = `<a href="/p/Ccarousel10/"><time>3h</time></a>`;
  article.append(header, nest(12, list), actionRow("Share", counts), caption, footer);
  return article;
}

test("an Instagram post gets its Download button right beside Share", () => {
  const grabber = install("https://www.instagram.com/");
  const article = carousel(4);
  mount(article);
  drain(grabber);
  const own = inlineButton();
  expect(own).not.toBeNull();
  const share = article.querySelector('[data-action="Share"]')!;
  expect(share.nextElementSibling).toBe(own);
  // It takes the action row's own colour, so it reads in light and dark.
  expect(own!.style.getPropertyValue("color")).toBe("rgb(10, 20, 30)");
  // One per post, however often the host polls.
  drain(grabber);
  drain(grabber);
  expect(document.querySelectorAll("zephium-post-download")).toHaveLength(1);
  // The post's media keep no floating pill on top of the row's button.
  expect(pill()).toBeNull();
});

test("the Instagram button goes after Share and its count, never between them", () => {
  const grabber = install("https://www.instagram.com/");
  const article = carousel(3, true);
  mount(article);
  drain(grabber);
  const share = article.querySelector('[data-action="Share"]')!;
  // ✈ 388 ⬇: the count stays with its icon, the button comes after both.
  expect(share.querySelector(".count")!.previousElementSibling).toBe(
    share.querySelector('[role="button"]'),
  );
  expect(share.querySelector("zephium-post-download")).toBeNull();
  expect(share.nextElementSibling).toBe(inlineButton());
  expect(anchored()).toHaveLength(1);
});

test("one press beside Share saves every slide of a carousel of more than three", async () => {
  const grabber = install("https://www.instagram.com/");
  mount(carousel(10));
  drain(grabber);
  await userEvent.click(inlineButton()!);
  const { intents } = drain(grabber);
  expect(intents).toHaveLength(1);
  expect(intents[0]).toMatchObject({
    kind: "quick",
    media: {
      url: "https://www.instagram.com/p/Ccarousel10/",
      title: "Ten photos from the coast",
    },
  });
  expect(intents[0]!.media.images).toEqual(
    Array.from(
      { length: 10 },
      (_, i) => `https://scontent.cdninstagram.com/v/t51/slide${i + 1}_n.jpg?stp=dst`,
    ),
  );
});

test("Instagram in Indonesian finds Bagikan, and a forged press is ignored", () => {
  const grabber = install("https://www.instagram.com/");
  const article = carousel(2);
  article.querySelector('svg[aria-label="Share"]')!.setAttribute("aria-label", "Bagikan");
  mount(article);
  drain(grabber);
  const own = inlineButton()!;
  expect(own).not.toBeNull();
  own.dispatchEvent(new MouseEvent("click", { bubbles: true, composed: true }));
  expect(drain(grabber).intents).toEqual([]);
});

test("the button beside Share leaves while the Space turns the grabber off", () => {
  const grabber = install("https://www.instagram.com/");
  mount(carousel(2));
  drain(grabber);
  expect(inlineButton()!.style.getPropertyValue("display")).toBe("inline-flex");
  drain(grabber, false);
  expect(inlineButton()!.style.getPropertyValue("display")).toBe("none");
});

test("an Instagram post without an action row never gets the floating pill", () => {
  const grabber = install("https://www.instagram.com/p/Cembed0001/embed/");
  const article = document.createElement("article");
  article.append(video(400, 400));
  mount(article);
  drain(grabber);
  expect(inlineButton()).toBeNull();
  expect(pill()).toBeNull();
});

// ── Spotify: names of songs only ─────────────────────────────────────────

const PLAYER_BAR = `
  <footer data-testid="now-playing-bar" style="display:flex;gap:8px">
    <div data-testid="now-playing-widget">
      <div data-testid="context-item-info-title"><a href="/track/1">About You</a></div>
      <div data-testid="context-item-info-subtitles"><a href="/artist/1">The 1975</a>, <a href="/artist/2">Guest</a></div>
    </div>
    <div><button data-testid="control-button-playpause">Play</button></div>
    <div id="right" style="display:flex">
      <button data-testid="lyrics-button">Lyrics</button>
      <button data-testid="control-button-queue">Queue</button>
      <div data-testid="volume-bar"><button>Mute</button></div>
    </div>
  </footer>`;

const row = (at: number, title: string, artist: string) => `
  <div role="row" aria-rowindex="${at + 1}"><div data-testid="tracklist-row">
    <a data-testid="internal-track-link" href="/track/${at}"><div>${title}</div></a>
    <span><a href="/artist/${at}">${artist}</a></span><a href="/album/9">Some album</a>
  </div></div>`;

function playlist(rows: string, rowCount: number, creators = ["Curator"]) {
  return mount(`<main>
    <h1 data-testid="entityTitle">Road trip</h1>
    ${creators.map((name) => `<a data-testid="creator-link" href="/x">${name}</a>`).join(" • ")}
    <div data-testid="action-bar-row" style="display:flex">
      <button data-testid="play-button">Play</button>
      <button data-testid="add-button">Save</button>
      <button data-testid="more-button">More</button>
    </div>
    <div data-testid="playlist-tracklist" role="grid" aria-rowcount="${rowCount}">${rows}</div>
    <div>${row(1, "Recommended", "Nobody")}</div>
  </main>${PLAYER_BAR}`);
}

test("Spotify's player bar gets one icon among its right-hand controls", async () => {
  const grabber = install("https://open.spotify.com/", { openShadow: true });
  const holder = mount(PLAYER_BAR);
  // A canvas there is Spotify's own media: neither listed nor offered.
  const canvas = video(320, 560, { src: "https://canvaz.scdn.co/x.mp4", preload: "none" });
  holder.append(canvas);
  for (let i = 0; i < 4; i += 1) expect(drain(grabber).media).toEqual([]);
  expect(anchored()).toHaveLength(1);
  expect(holder.querySelector("[data-testid='control-button-queue']")!.nextElementSibling).toBe(
    inlineButton(),
  );
  const inner = inlineButton()!.shadowRoot!.querySelector("button")!;
  expect(inner.textContent).toBe("");
  expect(inner.title).toBe("Download audio");
  expect(inner.querySelector("svg")!.style.width).toBe("16px");

  for (const press of [{}, { button: "right" as const }, { modifiers: ["Shift" as const] }]) {
    await userEvent.click(inlineButton()!, press);
    const { intents } = drain(grabber);
    expect(intents).toHaveLength(1);
    expect(intents[0]).toMatchObject({
      kind: "picker",
      media: {
        collection: null,
        collectionArtist: null,
        collectionType: null,
        total: 1,
        tracks: [{ artist: "The 1975, Guest", title: "About You" }],
      },
    });
  }
  await new Promise((resolve) => setTimeout(resolve, 500));
  expect(inner.title).toBe("Download audio");
  await hover(canvas);
  expect(pill()).toBeNull();
});

test("a Spotify playlist gets one icon beside its actions, naming its own songs", async () => {
  const songs = [1, 2, 3, 4].map((i) => row(i, `Song ${i}`, `Artist ${i}`)).join("");
  const grabber = install("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M");
  const holder = playlist(songs, 215);
  for (let i = 0; i < 4; i += 1) drain(grabber);
  expect(anchored()).toHaveLength(2);
  const more = holder.querySelector("[data-testid='more-button']")!;
  const own = more.nextElementSibling as HTMLElement;
  expect(own.tagName.toLowerCase()).toBe("zephium-post-download");
  await userEvent.click(own);
  const { intents } = drain(grabber);
  expect(intents[0]?.media).toMatchObject({
    title: "Road trip",
    collection: "Road trip",
    // Who made a playlist is no artist of its songs.
    collectionArtist: null,
    collectionType: "playlist",
    total: 214,
    tracks: [1, 2, 3, 4].map((i) => ({ artist: `Artist ${i}`, title: `Song ${i}` })),
  });
});

test("an album names its artists, also for the rows that leave them out", async () => {
  const press = async (creators: string[]) => {
    const grabber = install("https://open.spotify.com/album/4aawyAB9vmqN3uQ7FjRGTy");
    const bare = row(1, "Song 1", "x").replace(/<a href="\/artist[^>]*>x<\/a>/, "");
    const holder = playlist(bare + row(2, "Song 2", "Guest"), 3, creators);
    drain(grabber);
    const more = holder.querySelector("[data-testid='more-button']")!;
    await userEvent.click(more.nextElementSibling as HTMLElement);
    const media = drain(grabber).intents[0]?.media;
    drain(grabber, false);
    holder.remove();
    return media;
  };
  expect(await press(["AC/DC", "Friend", "AC/DC"])).toMatchObject({
    collection: "Road trip",
    collectionArtist: "AC/DC, Friend",
    collectionType: "album",
    tracks: [
      { artist: "AC/DC, Friend", title: "Song 1" },
      { artist: "Guest", title: "Song 2" },
    ],
  });
  expect(await press([])).toMatchObject({
    collectionArtist: null,
    collectionType: "album",
    tracks: [{ artist: "Guest", title: "Song 2" }],
  });
});

test("rows Spotify unloaded while scrolling are kept, in order, up to the cap", async () => {
  const grabber = install("https://open.spotify.com/intl-id/album/4aawyAB9vmqN3uQ7FjRGTy");
  const holder = playlist("", 81);
  const list = holder.querySelector("[data-testid='playlist-tracklist']")!;
  const show = (from: number, to: number, prefix = "Song") => {
    list.innerHTML = Array.from({ length: to - from + 1 }, (_, i) =>
      row(from + i, `${prefix} ${from + i}`, "Artist"),
    ).join("");
    drain(grabber);
  };
  const press = async () => {
    const more = holder.querySelector("[data-testid='more-button']")!;
    await userEvent.click(more.nextElementSibling as HTMLElement);
    return drain(grabber).intents[0]!.media;
  };
  show(31, 80);
  show(1, 30);
  let named = await press();
  expect(named.tracks).toHaveLength(50);
  expect(named.tracks![0]!.title).toBe("Song 1");
  expect(named.tracks![49]!.title).toBe("Song 50");
  expect(named.total).toBe(80);
  // Sorted anew: the remembered order is gone.
  show(1, 3, "Other");
  named = await press();
  expect(named.tracks!.map((t) => t.title)).toEqual(["Other 1", "Other 2", "Other 3"]);
});

test("Spotify's icons follow its rebuilt bar and leave with the grabber", () => {
  const grabber = install("https://open.spotify.com/artist/1");
  const holder = playlist(row(1, "Song", "Artist"), 2);
  drain(grabber);
  // Only a playlist's or an album's action bar gets one.
  expect(anchored()).toHaveLength(1);
  const right = holder.querySelector("#right")!;
  right.querySelector("[data-testid='control-button-queue']")!.remove();
  drain(grabber);
  expect(anchored()).toHaveLength(1);
  expect(right.querySelector("[data-testid='lyrics-button']")!.nextElementSibling).toBe(
    inlineButton(),
  );
  drain(grabber, false);
  expect(getComputedStyle(inlineButton()!).display).toBe("none");
});
