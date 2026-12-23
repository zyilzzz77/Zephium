import { afterEach, expect, inject, test } from "vitest";
import { userEvent } from "vitest/browser";

// The markup below follows what each site served on 2026-12-22 (X, Threads,
// Facebook, Google, Bing and DuckDuckGo as a signed-out page prints them),
// cut down to what the grabber reads. Reddit's is its documented post element.

type Media = {
  url: string;
  site: string;
  title: string | null;
  images: string[];
  videos: string[];
  total: number;
  blocked: string | null;
};
type Drained = { media: Media[]; intents: { kind: string; media: Media }[] };
type Asked = [show: boolean, search?: boolean, web?: boolean];
type Installed = { drain: (token: string, ...asked: Asked) => string };
type Grabber = { drain: (...asked: Asked) => string };

let counter = 0;
const live: Grabber[] = [];

function install(href: string): Grabber {
  counter += 1;
  const key = `__zephium_mg_sites_${counter}`;
  const source = inject("mediaGrabberRuntime")
    .replace("__ZEPHIUM_MG_KEY__", key)
    .replace("__ZEPHIUM_MG_TOKEN__", key)
    .replace("/*__ZEPHIUM_MG_PAGE__*/ null", JSON.stringify(href))
    .replace("if (globalThis.top !== globalThis) return;", "");
  Function(source)();
  const installed = (globalThis as unknown as Record<string, Installed>)[key]!;
  const grabber: Grabber = { drain: (...asked) => installed.drain(key, ...asked) };
  live.push(grabber);
  return grabber;
}

function drain(grabber: Grabber, images = { search: false, web: false }): Drained {
  return JSON.parse(grabber.drain(true, images.search, images.web)) as Drained;
}

function mount(html: string) {
  const holder = document.createElement("div");
  holder.dataset.mgFixture = "";
  holder.innerHTML = html;
  document.body.append(holder);
  return holder;
}

const buttons = (scope: ParentNode = document) => [
  ...scope.querySelectorAll<HTMLElement>("zephium-post-download"),
];
const floating = () =>
  document.querySelector<HTMLElement>(
    "zephium-media-grabber[data-on], zephium-image-grabber[data-image-on]",
  );
/** Points at `target`, and gives the script its turn to look. */
async function hover(target: Element) {
  await userEvent.hover(target);
  await new Promise((done) => setTimeout(done, 150));
}

async function press(grabber: Grabber, button: HTMLElement) {
  await userEvent.click(button);
  const { intents } = drain(grabber);
  expect(intents).toHaveLength(1);
  return intents[0]!;
}

const img = (src: string, extra = "", size = 300) =>
  `<img src="${src}" ${extra} style="display:block;width:${size}px;height:${size}px">`;

afterEach(() => {
  for (const grabber of live.splice(0)) grabber.drain(false);
  for (const node of document.querySelectorAll(
    "[data-mg-fixture], zephium-media-grabber, zephium-image-grabber",
  ))
    node.remove();
});

// ── X ─────────────────────────────────────────────────────────────────────

const X_ROW = `<div role="group"><div><button data-testid="reply" aria-label="3 Replies. Reply">r</button></div><div><button aria-label="Bookmark">b</button></div></div>`;
const xPhoto = (id: string, place: number, format = "jpg") =>
  `<a href="/nasa/status/1900000000000000001/photo/${place}">${img(`https://pbs.twimg.com/media/${id}?format=${format}&amp;name=small`)}</a>`;
const xVideo = (poster: string) =>
  `<div><div role="group"><button aria-label="Play">p</button></div><video poster="${poster}" style="display:block;width:300px;height:200px"></video></div>`;
const tweet = (media: string) =>
  `<article data-testid="tweet"><img src="https://pbs.twimg.com/profile_images/1/a_normal.jpg" style="width:40px;height:40px"><a href="/nasa/status/1900000000000000001"><time>1h</time></a><div data-testid="tweetText">Look at this</div>${media}${X_ROW}</article>`;

test("X: photos are named at the page's address, without the avatar or a quoted post", async () => {
  const grabber = install("https://x.com/home");
  const quoted = `<div role="link">${img("https://pbs.twimg.com/media/QUOTED?format=jpg&amp;name=small")}</div>`;
  const holder = mount(tweet(xPhoto("AAA", 1) + xPhoto("BBB", 2, "png") + quoted));
  drain(grabber);
  drain(grabber);
  expect(buttons()).toHaveLength(1);
  // At the end of the post's row, never in the player's.
  const row = holder.querySelector('[data-testid="reply"]')!.closest('[role="group"]')!;
  expect(row.lastElementChild).toBe(buttons()[0]);
  expect(floating()).toBeNull();
  const { media } = await press(grabber, buttons()[0]!);
  expect(media).toMatchObject({
    url: `https://x.com/nasa/status/1900000000000000001`,
    site: "x",
    title: "Look at this",
    images: [
      "https://pbs.twimg.com/media/AAA?format=jpg&name=small",
      "https://pbs.twimg.com/media/BBB?format=png&name=small",
    ],
    videos: [],
    total: 2,
  });
});

test("X: one video is the post itself, though its cover lies among the photos", async () => {
  const grabber = install("https://x.com/home");
  const cover = "https://pbs.twimg.com/media/COVER?format=jpg&name=medium";
  mount(tweet(xVideo(cover) + img(cover)));
  drain(grabber);
  const { media } = await press(grabber, buttons()[0]!);
  expect(media).toMatchObject({ images: [], videos: [], total: 1 });
  expect(media.url).toBe("https://x.com/nasa/status/1900000000000000001");
});

test("X: a video among photos is named by its place, a GIF by the post", async () => {
  const grabber = install("https://twitter.com/home");
  const base = "https://twitter.com/nasa/status/1900000000000000001";
  const clip = xVideo("https://pbs.twimg.com/ext_tw_video_thumb/1/pu/img/a.jpg");
  const mixed = mount(tweet(xPhoto("AAA", 1) + clip + xPhoto("CCC", 3)));
  drain(grabber);
  expect((await press(grabber, buttons()[0]!)).media).toMatchObject({
    videos: [`${base}/video/2`],
    total: 3,
  });
  mixed.remove();
  mount(tweet(xPhoto("AAA", 1) + xVideo("https://pbs.twimg.com/tweet_video_thumb/G.jpg")));
  drain(grabber);
  expect((await press(grabber, buttons()[0]!)).media.videos).toEqual([base]);
});

test("X: a post with text alone gets no button", () => {
  const grabber = install("https://x.com/home");
  mount(tweet(""));
  drain(grabber);
  expect(buttons()).toHaveLength(0);
});

// ── Reddit ────────────────────────────────────────────────────────────────

function redditPost(attrs: string, media: string, row = true) {
  const holder = mount(
    `<shreddit-post permalink="/r/pics/comments/1abcde/my_cat/" post-title="My cat" ${attrs} style="display:block;width:380px">${media}</shreddit-post>`,
  );
  const post = holder.querySelector("shreddit-post")!;
  const root = post.attachShadow({ mode: "open" });
  root.innerHTML = `<slot></slot>${row ? '<div data-testid="action-row"><button>1</button><button>2</button></div>' : ""}`;
  return post;
}

test("Reddit: every slide of a gallery is found, loaded or still waiting", async () => {
  const grabber = install("https://www.reddit.com/r/pics/");
  const one = "https://preview.redd.it/my-cat-v0-aaa111.jpg?width=640&s=1";
  const post = redditPost(
    'post-type="gallery"',
    `<gallery-carousel><ul>
      <li>${img(one.replaceAll("&", "&amp;"))}${img("https://preview.redd.it/aaa111.jpg?blur=40")}</li>
      <li>${img("", 'data-lazy-src="https://preview.redd.it/my-cat-v0-bbb222.jpg?width=640"')}</li>
      <li>${img("", 'srcset="https://preview.redd.it/ccc333.png?width=320 320w, https://preview.redd.it/ccc333.png?width=1080 1080w"')}</li>
      <li>${img("https://styles.redditmedia.com/x.png")}</li>
    </ul></gallery-carousel>`,
  );
  drain(grabber);
  drain(grabber);
  expect(buttons(post.shadowRoot!)).toHaveLength(1);
  // Its row carries the button: nothing floats over the post.
  await hover(post);
  expect(floating()).toBeNull();
  const { media } = await press(grabber, buttons(post.shadowRoot!)[0]!);
  expect(media).toMatchObject({
    url: "https://www.reddit.com/r/pics/comments/1abcde/my_cat/",
    site: "reddit",
    title: "My cat",
    images: [
      one,
      "https://preview.redd.it/my-cat-v0-bbb222.jpg?width=640",
      "https://preview.redd.it/ccc333.png?width=1080",
    ],
    total: 4,
  });
});

test("Reddit: a video names its post; one without a row still gets the floating icon", async () => {
  const grabber = install("https://www.reddit.com/r/pics/");
  const player =
    '<shreddit-player style="display:block;width:360px;height:240px"></shreddit-player>';
  const post = redditPost('post-type="video"', player, false);
  drain(grabber);
  await hover(post);
  const { media } = await press(grabber, floating()!);
  expect(media).toMatchObject({
    url: "https://www.reddit.com/r/pics/comments/1abcde/my_cat/",
    images: [],
    videos: [],
  });
});

test("Reddit: a text post gets nothing", () => {
  const grabber = install("https://www.reddit.com/r/pics/");
  const post = redditPost('post-type="text"', "<p>words</p>");
  drain(grabber);
  expect(buttons(post.shadowRoot!)).toHaveLength(0);
});

// ── Facebook ──────────────────────────────────────────────────────────────

const FB_ROW = `<div class="row"><div><div role="button">Like</div></div><div><div role="button" aria-label="Leave a comment">Comment</div></div><div><div role="button">Share</div></div></div>`;
const fbPhoto = (n: number, over = "") =>
  `<a href="https://www.facebook.com/photo/?fbid=${n}">${img(`https://scontent-cgk2-2.xx.fbcdn.net/v/${n}_n.jpg?oh=1`, "", 160)}${over}</a>`;

test("Facebook: a long post says how many of its photos are there", async () => {
  const grabber = install("https://www.facebook.com/");
  const photos = [1, 2, 3, 4].map((n) => fbPhoto(n)).join("") + fbPhoto(5, "<div>+7</div>");
  const comment = `<div role="article" aria-label="Comment by A">${fbPhoto(99)}<div role="button">Share</div></div>`;
  mount(
    `<div role="article" aria-posinset="1"><div data-ad-preview="message">Launch day</div>${photos}${FB_ROW}${comment}</div>`,
  );
  drain(grabber);
  drain(grabber);
  expect(buttons()).toHaveLength(1);
  expect(buttons()[0]!.parentElement!.className).toBe("row");
  const { media } = await press(grabber, buttons()[0]!);
  expect(media.images).toHaveLength(5);
  expect(media).toMatchObject({ site: "facebook", title: "Launch day", total: 12 });
});

test("Facebook: a feed video has one button, in its row or floating, never both", async () => {
  const grabber = install("https://www.facebook.com/");
  const player = '<video style="display:block;width:360px;height:200px"></video>';
  const link = '<a href="/reel/2282986745765292/?x=1">reel</a>';
  const post = mount(`<div role="article" aria-posinset="1">${link}${player}${FB_ROW}</div>`);
  drain(grabber);
  await hover(post.querySelector("video")!);
  expect(buttons()).toHaveLength(1);
  expect(floating()).toBeNull();
  const { media } = await press(grabber, buttons()[0]!);
  expect(media.url).toContain("/reel/2282986745765292/");
  post.remove();
  mount(`<div role="article" aria-posinset="2">${link}${player}</div>`);
  await hover(document.querySelector("video")!);
  drain(grabber);
  expect(buttons()).toHaveLength(0);
  expect(floating()).not.toBeNull();
});

// ── Threads ───────────────────────────────────────────────────────────────

const threadsIcon = (name: string) =>
  `<div><div role="button"><svg width="20" height="20"><title>${name}</title></svg><span>7</span></div></div>`;
const thread = (media: string, share = "Share") =>
  `<div data-pressable-container="true"><img alt="zuck's profile picture" src="https://scontent.cdninstagram.com/v/me.jpg" style="width:36px;height:36px"><a href="/@zuck/post/DhD-7YKEjlC"><time>4d</time></a>${media}<div class="row">${threadsIcon("Like")}${threadsIcon(share)}</div></div>`;

test("Threads: photos and the video's own file, by itself or its <source>", async () => {
  const grabber = install("https://www.threads.com/@zuck");
  const file = "https://scontent-cgk2-2.cdninstagram.com/o1/v/a.mp4?x=1";
  mount(
    thread(
      `${img("https://instagram.fcgk53-1.fna.fbcdn.net/v/p1.jpg?a=1")}<video style="width:200px;height:300px"><source src="${file}"></video>`,
      "Bagikan",
    ),
  );
  drain(grabber);
  drain(grabber);
  expect(buttons()).toHaveLength(1);
  expect(floating()).toBeNull();
  const { media } = await press(grabber, buttons()[0]!);
  expect(media).toEqual(
    expect.objectContaining({
      url: "https://www.threads.com/@zuck/post/DhD-7YKEjlC",
      site: "threads",
      title: "@zuck on Threads",
      images: ["https://instagram.fcgk53-1.fna.fbcdn.net/v/p1.jpg?a=1"],
      videos: [file],
      total: 2,
      blocked: null,
    }),
  );
});

test("Threads: a video fed from memory is said to be unsupported", async () => {
  const grabber = install("https://www.threads.net/@zuck");
  mount(
    thread('<video src="blob:https://www.threads.net/1" style="width:200px;height:300px"></video>'),
  );
  drain(grabber);
  const { media } = await press(grabber, buttons()[0]!);
  expect(media).toMatchObject({ images: [], videos: [], total: 1, blocked: "blob_video" });
  expect(media.url).toBe("https://www.threads.net/@zuck/post/DhD-7YKEjlC");
});

// ── Images ────────────────────────────────────────────────────────────────

const GOOGLE = "https://www.google.com/search?q=mountain&udm=2";
const searches = { search: true, web: false };
const everywhere = { search: true, web: true };
const DATA = `data:image/svg+xml,${encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="300" height="300"/>')}`;

async function pressImage(grabber: Grabber, target: Element, on = searches) {
  drain(grabber, on);
  await hover(target);
  const own = floating();
  expect(own).not.toBeNull();
  await userEvent.click(own!);
  const { intents } = drain(grabber, on);
  expect(intents).toHaveLength(1);
  expect(intents[0]!.kind).toBe("image");
  return intents[0]!.media;
}

test("Google Images: the address is read when pressed, not when the tile was drawn", async () => {
  const grabber = install(GOOGLE);
  const holder = mount(
    `<div data-docid="T0y" data-lpage="https://e.example/">${`<a>${img(DATA, 'alt="Mountain"')}<div style="position:absolute;inset:0"></div></a>`}</div>`,
  );
  (holder.firstElementChild as HTMLElement).style.position = "relative";
  drain(grabber, searches);
  await hover(holder.querySelector("a")!);
  // Google fills the link in only now.
  const file = "https://media.example.com/a/mountain.jpg?s=612";
  holder.querySelector("a")!.href = `/imgres?imgurl=${encodeURIComponent(file)}&imgrefurl=x`;
  const media = await pressImage(grabber, holder.querySelector("a")!);
  expect(media).toMatchObject({
    url: "https://www.google.com/",
    title: "Mountain",
    images: [file],
    blocked: null,
  });
});

test("Google Images: the open preview follows its image from thumbnail to full size", async () => {
  const grabber = install(GOOGLE);
  const holder = mount(`<div data-docid="x">${img(DATA)}</div>`);
  const shown = holder.querySelector("img")!;
  expect(await pressImage(grabber, shown)).toMatchObject({ images: [], blocked: "inline_image" });
  shown.src = "https://photos.example.com/full.jpg";
  expect(await pressImage(grabber, shown)).toMatchObject({
    images: ["https://photos.example.com/full.jpg"],
    blocked: null,
  });
});

test("Bing and DuckDuckGo results name the image itself, not the search's copy", async () => {
  const bing = install("https://www.bing.com/images/search?q=mountain");
  const m = JSON.stringify({
    murl: "https://wall.example/wp/R.jpg",
    turl: "https://ts1.mm.bing.net/th?id=1",
  });
  const tile = mount(`<a class="iusc" m='${m}'>${img(DATA)}</a>`);
  expect((await pressImage(bing, tile.querySelector("img")!)).images).toEqual([
    "https://wall.example/wp/R.jpg",
  ]);
  bing.drain(false);
  tile.remove();
  const duck = install("https://duckduckgo.com/?q=mountain&iax=images&ia=images");
  const original = "https://site.example/m.jpg";
  const proxied = `https://external-content.duckduckgo.com/iu/?u=${encodeURIComponent(original)}&amp;f=1`;
  const result = mount(`<figure>${img(proxied)}</figure>`);
  expect((await pressImage(duck, result.querySelector("img")!)).images).toEqual([original]);
});

test("images follow their two settings, and small ones are left alone", async () => {
  const search = install(GOOGLE);
  const holder = mount(img("https://photos.example.com/full.jpg"));
  drain(search);
  await hover(holder.querySelector("img")!);
  expect(floating()).toBeNull();
  search.drain(false);

  const page = install("https://example.com/gallery");
  drain(page, searches);
  await hover(holder.querySelector("img")!);
  expect(floating()).toBeNull();
  const media = await pressImage(page, holder.querySelector("img")!, everywhere);
  expect(media.images).toEqual(["https://photos.example.com/full.jpg"]);

  holder.innerHTML = img("https://photos.example.com/icon.png", "", 60);
  drain(page, everywhere);
  await hover(holder.querySelector("img")!);
  expect(floating()).toBeNull();
});
