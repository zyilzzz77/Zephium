// Zephium media grabber: finds the page's downloadable videos and photo posts
// and puts one download icon where the site keeps its own actions: after
// Share on Instagram and YouTube (watch pages and Shorts), right below Comment
// on TikTok, at the end of the action row on X, Reddit, Facebook and Threads.
// Plain <video> pages, and Facebook or Reddit posts whose row is not found,
// get one floating round icon on the media in use; so do images, by their own
// two settings (image searches, any other page). On Spotify the icon only names songs (the one playing,
// or a playlist's rows) as the page prints them; nothing there reads or
// offers the site's own audio. A left click downloads with the Space's default; Shift+
// click or a right click opens the Quality Picker. The host polls
// `drain(token, show, searchImages, webImages)` for the visible tab; the result
// is untrusted, and the host checks and rations every press again.
//
// The page shares this world. It can find `drain()` by its key but not the
// token it answers to. What stands between it and a press: the button sits in
// a closed shadow root and is only ever touched with methods taken before any
// page script ran, so no hook of the page's is handed it; a press is a trusted
// event on a button that still looks and sits as drawn; and presses wait in a
// list no method or prototype of the page's takes part in.
//
// Feeds (TikTok For You, Instagram feed and Reels, YouTube Shorts) recycle
// their items, so nothing here waits for an event on the media itself: a
// mutation observer, scroll and resize, SPA navigation and the host's poll
// all re-anchor the buttons, at most one per action bar. However busy the page
// is, its rows are read a few times a second, and never while it is hidden.
(function () {
  "use strict";
  const KEY = "__ZEPHIUM_MG_KEY__";
  const TOKEN = "__ZEPHIUM_MG_TOKEN__";
  if (Object.prototype.hasOwnProperty.call(globalThis, KEY)) return;
  if (globalThis.top !== globalThis) return;

  // Captured before any page script runs (document start): a page that
  // later replaces Reflect, Array or Set methods cannot steer these.
  const reflectApply = Reflect.apply;
  const arrayFilter = Array.prototype.filter;
  const arrayIncludes = Array.prototype.includes;
  const defineProperty = Object.defineProperty;
  const stringify = JSON.stringify;
  const getRect = Element.prototype.getBoundingClientRect;
  const qsa = Document.prototype.querySelectorAll;
  const elementQsa = Element.prototype.querySelectorAll;
  const elementQs = Element.prototype.querySelector;
  const closest = Element.prototype.closest;
  const getAttribute = Element.prototype.getAttribute;
  const setAttribute = Element.prototype.setAttribute;
  const addListener = EventTarget.prototype.addEventListener;
  const createElement = Document.prototype.createElement;
  const createElementNS = Document.prototype.createElementNS;
  const createDocument = DOMImplementation.prototype.createHTMLDocument;
  const appendChild = Node.prototype.appendChild;
  const rootOf = Node.prototype.getRootNode;
  const stopPropagation = Event.prototype.stopPropagation;
  const preventDefault = Event.prototype.preventDefault;
  const setProperty = CSSStyleDeclaration.prototype.setProperty;
  const getProperty = CSSStyleDeclaration.prototype.getPropertyValue;
  const hasOwn = Object.prototype.hasOwnProperty;
  const getter = (proto, name) =>
    Object.getOwnPropertyDescriptor(proto, name).get;
  const styleOf = getter(HTMLElement.prototype, "style");
  const svgStyleOf = getter(SVGElement.prototype, "style");
  const shiftKeyOf = getter(MouseEvent.prototype, "shiftKey");
  const parentOf = getter(Node.prototype, "parentNode");
  const kindOf = getter(Node.prototype, "nodeType");
  const shadowHostOf = getter(ShadowRoot.prototype, "host");
  const widthOf = getter(DOMRectReadOnly.prototype, "width");
  const heightOf = getter(DOMRectReadOnly.prototype, "height");
  const hiddenOf = getter(Document.prototype, "hidden");
  const implementationOf = getter(Document.prototype, "implementation");
  const attachShadow = Element.prototype.attachShadow;
  const insertAfter = Element.prototype.after;
  const removeNode = Element.prototype.remove;
  const elementsAt = Document.prototype.elementsFromPoint;
  const computedStyle = globalThis.getComputedStyle.bind(globalThis);
  const NativeURL = globalThis.URL;
  const NativeMutationObserver = globalThis.MutationObserver;
  const NativeNumber = globalThis.Number;
  const raf = globalThis.requestAnimationFrame.bind(globalThis);
  const later = globalThis.setTimeout.bind(globalThis);
  const cancel = globalThis.clearTimeout.bind(globalThis);
  const clock = performance.now.bind(performance);
  const arrayPush = Array.prototype.push;
  // Tests stand a page address in here; the browser always leaves it null.
  const PAGE_OVERRIDE = /*__ZEPHIUM_MG_PAGE__*/ null;
  let hereHref = null;
  let hereUrl = null;
  // The page's address, parsed once for as long as it stays the same.
  function here() {
    const href = PAGE_OVERRIDE || location.href;
    if (href !== hereHref) {
      hereUrl = new NativeURL(href);
      hereHref = href;
    }
    return hereUrl;
  }

  const MIN_W = 240;
  const MIN_H = 140;
  const MIN_IMAGE_H = 200;
  const MAX_MEDIA = 16;
  const MAX_INTENTS = 8;
  const MAX_IMAGES = 30;
  const MAX_TRACKS = 50;
  const FEEDBACK_MS = 2500;
  const INSET = 12;
  // Least time between two readings of the page's action rows, and between two
  // looks for the media in use.
  const ROWS_MS = 250;
  const PICK_MS = 80;
  // A press counts on a button at most this many times its size and at least
  // this visible: the page owns the element around it.
  const MOST_GROWTH = 3;
  const LEAST_OPACITY = 0.15;

  let show = false;
  let searchImages = false;
  let webImages = false;
  let imageHost = null;
  let currentImage = null;
  let imageHovered = false;
  let host = null;
  let current = null;
  let hovered = false;
  let pointer = null;
  let playing = null;
  let playingUntil = 0;
  // Presses the host has not heard of, newest first, linked by hand: a method
  // of Array asks the page's Array what to make of its result.
  let pressed = null;
  let presses = 0;
  // Buttons placed beside a site's own actions, each keyed by the unit it
  // follows, and the display each takes while shown.
  const owned = new Set();
  const ownFor = new WeakMap();
  const displayOf = new WeakMap();

  function apply(fn, self, args) {
    return reflectApply(fn, self, args);
  }

  function attr(el, name) {
    return el ? apply(getAttribute, el, [name]) : null;
  }

  function within(el, selector) {
    return el ? apply(closest, el, [selector]) : null;
  }

  function all(scope, selector) {
    return scope === document
      ? apply(qsa, document, [selector])
      : apply(elementQsa, scope, [selector]);
  }

  function first(scope, selector) {
    return scope ? apply(elementQs, scope, [selector]) : null;
  }

  function text(value, max) {
    if (typeof value !== "string") return null;
    const t = value.replace(/\s+/g, " ").trim();
    return t ? t.slice(0, max) : null;
  }

  function absolute(raw) {
    try {
      const u = new NativeURL(raw, here().href);
      if (u.protocol !== "https:" && u.protocol !== "http:") return null;
      if (u.username || u.password) return null;
      return u.href.length <= 4096 ? u.href : null;
    } catch (_) {
      return null;
    }
  }

  function site() {
    const h = here().hostname.toLowerCase();
    const is = (d) => h === d || h.endsWith("." + d);
    if (is("youtube.com") || h === "youtu.be" || is("youtube-nocookie.com"))
      return "youtube";
    if (is("tiktok.com")) return "tiktok";
    if (is("instagram.com")) return "instagram";
    if (is("facebook.com") || h === "fb.watch") return "facebook";
    if (h === "open.spotify.com") return "spotify";
    if (is("threads.com") || is("threads.net")) return "threads";
    if (is("x.com") || is("twitter.com")) return "x";
    if (is("reddit.com")) return "reddit";
    return "video";
  }

  function meta(name) {
    const el = document.querySelector(
      `meta[property="${name}"],meta[name="${name}"]`,
    );
    return el ? attr(el, "content") : null;
  }

  // ── Addresses ─────────────────────────────────────────────────────────

  function youtubeUrl(video) {
    const p = here().pathname;
    const shorts = p.match(/^\/shorts\/([\w-]{6,20})/);
    if (shorts) return `https://www.youtube.com/shorts/${shorts[1]}`;
    const v = here().searchParams.get("v");
    if (p === "/watch" && v && /^[\w-]{6,20}$/.test(v))
      return `https://www.youtube.com/watch?v=${v}`;
    const embed = p.match(/^\/embed\/([\w-]{6,20})/);
    if (embed) return `https://www.youtube.com/watch?v=${embed[1]}`;
    // Feed previews and inline players: the nearest video link.
    const card = within(
      video,
      "ytd-rich-item-renderer,ytd-video-renderer,ytd-reel-item-renderer,ytm-shorts-lockup-view-model,a",
    );
    const link =
      card &&
      (card.matches("a")
        ? card
        : first(card, 'a[href*="/watch?v="],a[href*="/shorts/"]'));
    return link ? absolute(attr(link, "href")) : null;
  }

  // The title the watch page or the active Short shows: YouTube's SPA keeps
  // the first page's og:title and often leaves document.title at "YouTube".
  function youtubeTitle() {
    for (const selector of [
      "ytd-watch-metadata h1 yt-formatted-string",
      "h1.ytd-watch-metadata",
      "#above-the-fold #title h1",
      "#title h1 yt-formatted-string",
      "ytd-reel-video-renderer[is-active] h2",
      "ytd-reel-video-renderer[is-active] yt-shorts-video-title-view-model",
      "yt-shorts-video-title-view-model h2",
      "ytm-shorts-video-title-view-model",
      "h1.slim-video-information-title",
    ]) {
      const el = document.querySelector(selector);
      const t = el && text(el.textContent, 300);
      if (t) return t;
    }
    const t = text(document.title, 300);
    const stripped =
      t &&
      t
        .replace(/^\(\d+\+?\)\s*/, "")
        .replace(/\s*-\s*YouTube$/i, "")
        .trim();
    return stripped && stripped.toLowerCase() !== "youtube" ? stripped : null;
  }

  const TIKTOK_CARD =
    "[data-e2e='recommend-list-item-container'],[data-e2e='user-post-item'],[data-e2e='feed-video'],article";
  const TIKTOK_POST = /\/@([\w.-]{1,40})\/(video|photo)\/(\d{6,25})/;

  // A site's own name is no title: TikTok's feed keeps "TikTok - Make Your
  // Day" in og:title and document.title whatever card is in view.
  const GENERIC_TITLE =
    /^(tiktok( - make your day)?|instagram|facebook|watch|reels?|youtube)$/i;

  function pageTitle() {
    const t = text(meta("og:title"), 300) || text(document.title, 300);
    return t && !GENERIC_TITLE.test(t) ? t : null;
  }

  // The card's caption, else its author: never the next card's.
  function tiktokTitle(scope) {
    const desc = first(
      scope,
      "[data-e2e='video-desc'],[data-e2e='browse-video-desc'],[data-e2e='new-desc-span']",
    );
    const caption = desc && text(desc.textContent, 300);
    if (caption) return caption;
    const handle = tiktokHandle(scope);
    return handle ? `@${handle} on TikTok` : null;
  }

  function instagramTitle(scope) {
    const caption = first(scope, "h1");
    const t = caption && text(caption.textContent, 300);
    if (t) return t;
    const author = first(scope, "header a[href^='/'] span,header a[href^='/']");
    const name = author && text(author.textContent, 40);
    return name && /^[\w.]{1,40}$/.test(name) ? `@${name} on Instagram` : null;
  }

  function tiktokHandle(scope) {
    const author = first(
      scope,
      "[data-e2e='video-author-uniqueid'],[data-e2e='browse-username']",
    );
    const name = author && text(author.textContent, 40);
    if (name && /^@?[\w.-]{1,40}$/.test(name)) return name.replace(/^@/, "");
    for (const a of all(scope, 'a[href^="/@"],a[href*="tiktok.com/@"]')) {
      const m = (attr(a, "href") || "").match(/\/@([\w.-]{1,40})(?:[/?#]|$)/);
      if (m) return m[1];
    }
    return null;
  }

  function tiktokId(scope, video) {
    const wrappers = [within(video, '[id^="xgwrapper-"]')];
    for (const el of all(
      scope,
      '[id^="xgwrapper-"],[data-item-id],[data-video-id]',
    ))
      apply(arrayPush, wrappers, [el]);
    for (const el of wrappers) {
      if (!el) continue;
      const raw =
        attr(el, "data-item-id") ||
        attr(el, "data-video-id") ||
        attr(el, "id") ||
        "";
      const m = raw.match(/(\d{15,25})$/);
      if (m) return m[1];
    }
    return null;
  }

  const tiktokPost = (m) => `https://www.tiktok.com/@${m[1]}/${m[2]}/${m[3]}`;

  // The post's own address inside `scope`: a link to it, else the address
  // a viewer prints ("Copy link"), else its item id. A post with no video
  // of its own is a photo post (#fotoslide).
  function tiktokOwnUrl(scope, el) {
    for (const a of all(scope, 'a[href*="/video/"],a[href*="/photo/"]')) {
      const m = (attr(a, "href") || "").match(TIKTOK_POST);
      if (m) return tiktokPost(m);
    }
    for (const node of all(
      scope,
      "[data-e2e='browse-video-link'],[data-e2e$='video-link'],[data-e2e$='copy-link']",
    )) {
      const m = (node.textContent || attr(node, "href") || "").match(
        TIKTOK_POST,
      );
      if (m) return tiktokPost(m);
    }
    const id = tiktokId(scope, el);
    if (!id) return null;
    const kind = first(scope, "video") ? "video" : "photo";
    return `https://www.tiktok.com/@${tiktokHandle(scope) || "_"}/${kind}/${id}`;
  }

  // Strictly inside the card the media sits in: a feed never lends one
  // card's address to the media of the next. A viewer opened over another
  // page (Search, a profile) keeps that page's address, so the post's own
  // comes from inside `scope`, the viewer.
  function tiktokUrl(el, scope) {
    const card = within(el, TIKTOK_CARD);
    if (card) {
      const own = tiktokOwnUrl(card, el);
      if (own) return own;
    }
    const page = here().pathname.match(TIKTOK_POST);
    const feedCard =
      card && card.matches("[data-e2e='recommend-list-item-container']");
    if (page && !feedCard) return tiktokPost(page);
    return scope && scope !== card ? tiktokOwnUrl(scope, el) : null;
  }

  const IG_POST =
    /^(?:https?:\/\/(?:www\.)?instagram\.com)?\/(?:[\w.]+\/)?(reels?|p|tv)\/([\w-]{5,40})/;

  function instagramPermalink(kind, code) {
    return `https://www.instagram.com/${kind === "reels" ? "reel" : kind}/${code}/`;
  }

  // The post a feed item, a reel slide or a post page shows: links inside
  // the enclosing <article> (the timestamp's first), else the page address.
  function instagramUrl(el) {
    const article = within(el, "article");
    if (article) {
      const time = first(article, "a time");
      const own = time && within(time, "a");
      const links = own ? [own] : [];
      for (const a of all(
        article,
        'a[href*="/p/"],a[href*="/reel/"],a[href*="/reels/"],a[href*="/tv/"]',
      ))
        apply(arrayPush, links, [a]);
      for (const a of links) {
        const m = (attr(a, "href") || "").match(IG_POST);
        if (m) return instagramPermalink(m[1], m[2]);
      }
    }
    const m = here().pathname.match(IG_POST);
    return m ? instagramPermalink(m[1], m[2]) : null;
  }

  function facebookUrl(video) {
    const scope =
      within(video, "[role='article'],[data-pagelet^='FeedUnit']") || null;
    for (const a of scope ? all(scope, "a[href]") : []) {
      const href = attr(a, "href") || "";
      if (/\/(reel|videos)\/\d+/.test(href) || /\/watch\/?\?v=\d+/.test(href)) {
        const url = absolute(href);
        if (url) return url;
      }
    }
    const p = here().pathname;
    if (
      /\/(reel|videos)\/\d+/.test(p) ||
      (p.startsWith("/watch") && here().search.includes("v="))
    ) {
      return absolute(here().pathname + here().search);
    }
    return null;
  }

  // As the browser judges a press: the same host, or one a part of the other.
  function onThisSite(address) {
    const bare = (host) => host.toLowerCase().replace(/^(www|m)\./, "");
    const own = bare(here().hostname);
    const other = bare(new NativeURL(address).hostname);
    return (
      own === other || own.endsWith(`.${other}`) || other.endsWith(`.${own}`)
    );
  }

  function pageUrlFor(video) {
    switch (site()) {
      case "youtube":
        return youtubeUrl(video);
      case "tiktok":
        return tiktokUrl(video);
      case "instagram":
        return instagramUrl(video);
      case "facebook":
        return facebookUrl(video);
      case "x": {
        const post = xPost(within(video, X_POST));
        return post && post.url;
      }
      case "threads":
        return fileOf(video);
      case "reddit": {
        const post = within(video, REDDIT_POST);
        return post && redditUrl(post);
      }
      default: {
        const src = video.currentSrc || video.src;
        // A plain file can be fetched directly; a stream needs the page, and
        // so does a file of another site, which the browser would refuse.
        const direct = src && !src.startsWith("blob:") ? absolute(src) : null;
        return direct && onThisSite(direct) ? direct : absolute(here().href);
      }
    }
  }

  // ── Instagram photos ──────────────────────────────────────────────────

  const IG_CDN = /(^|\.)(cdninstagram\.com|fbcdn\.net)$/;

  // The largest candidate of an image's srcset, else what it shows.
  function bestImageUrl(img) {
    let best = img.currentSrc || img.src || "";
    let bestWidth = img.naturalWidth || 0;
    for (const part of (attr(img, "srcset") || "").split(",")) {
      const [src, size] = part.trim().split(/\s+/);
      const width = parseInt(size || "", 10);
      if (src && width > bestWidth) {
        best = src;
        bestWidth = width;
      }
    }
    const url = absolute(best);
    if (!url) return null;
    const u = new NativeURL(url);
    return u.protocol === "https:" && IG_CDN.test(u.hostname) ? url : null;
  }

  const TIKTOK_CDN =
    /(^|\.)(tiktokcdn(-[a-z]+)?\.com|ibyteimg\.com|byteimg\.com|tiktokv\.com)$/;

  function cdnImage(img, cdn) {
    const url =
      cdn === IG_CDN
        ? bestImageUrl(img)
        : absolute(img.currentSrc || img.src || "");
    if (!url) return null;
    const u = new NativeURL(url);
    return u.protocol === "https:" && cdn.test(u.hostname) ? url : null;
  }

  // Every photo of a post, in order: the slides a carousel has loaded, never
  // an avatar (in the header, or named a profile picture) or an icon.
  function postImages(scope, cdn) {
    const out = [];
    const seen = new Set();
    for (const img of all(scope, "img")) {
      if (out.length >= MAX_IMAGES) break;
      if (
        within(img, "header") ||
        /profile picture|foto profil|avatar/i.test(attr(img, "alt") || "")
      )
        continue;
      const r = apply(getRect, img, []);
      const width = Math.max(r.width, img.naturalWidth || 0);
      if (
        width < MIN_W ||
        Math.max(r.height, img.naturalHeight || 0) < MIN_IMAGE_H
      )
        continue;
      const url = cdnImage(img, cdn);
      if (!url) continue;
      const key = new NativeURL(url).pathname;
      if (seen.has(key)) continue;
      seen.add(key);
      apply(arrayPush, out, [url]);
    }
    return out;
  }

  // A TikTok photo post: a card with photos and no video of its own.
  function tiktokPhoto(card) {
    if (first(card, "video")) return null;
    let best = null;
    let bestArea = 0;
    for (const img of all(card, "img")) {
      const r = apply(getRect, img, []);
      if (r.width < MIN_W || r.height < MIN_IMAGE_H) continue;
      if (within(img, "a[href^='/@']") || !cdnImage(img, TIKTOK_CDN)) continue;
      const area = visibleArea(r);
      if (area > bestArea) {
        best = img;
        bestArea = area;
      }
    }
    return best;
  }

  // A feed post with no video: its main photo (the carousel slide in view),
  // never an avatar or an icon.
  function instagramPhoto(article) {
    let best = null;
    let bestArea = 0;
    for (const img of all(article, "img")) {
      const r = apply(getRect, img, []);
      if (r.width < MIN_W || r.height < MIN_IMAGE_H) continue;
      if ((img.naturalWidth || r.width) < MIN_W) continue;
      if (/profile picture/i.test(attr(img, "alt") || "")) continue;
      const area = visibleArea(r);
      if (area > bestArea && bestImageUrl(img)) {
        best = img;
        bestArea = area;
      }
    }
    return best;
  }

  // ── Candidates ────────────────────────────────────────────────────────

  function visibleArea(r) {
    const w = Math.min(r.right, innerWidth) - Math.max(r.left, 0);
    const h = Math.min(r.bottom, innerHeight) - Math.max(r.top, 0);
    return w > 0 && h > 0 ? w * h : 0;
  }

  function onScreen(r) {
    return !(
      r.bottom <= 0 ||
      r.right <= 0 ||
      r.top >= innerHeight ||
      r.left >= innerWidth
    );
  }

  function visibleVideos() {
    const out = [];
    for (const v of all(document, "video")) {
      const r = apply(getRect, v, []);
      if (r.width < MIN_W || r.height < MIN_H || !onScreen(r)) continue;
      apply(arrayPush, out, [v]);
      if (out.length >= MAX_MEDIA) break;
    }
    return out;
  }

  // Every media element of the page: big visible videos, and on Instagram
  // the photo of each feed post that has no video.
  function candidates() {
    // A canvas or a music video there is Spotify's own media: never listed.
    if (site() === "spotify") return [];
    // Reddit's player keeps its <video> in a shadow root: the post stands
    // for it.
    if (site() === "reddit")
      return apply(arrayFilter, redditPosts(), [(p) => !!describeReddit(p)]);
    const out = visibleVideos();
    if (site() === "tiktok") {
      for (const card of all(document, TIKTOK_CARD)) {
        if (out.length >= MAX_MEDIA) break;
        if (!onScreen(apply(getRect, card, []))) continue;
        const img = tiktokPhoto(card);
        if (img) apply(arrayPush, out, [img]);
      }
    }
    if (site() === "instagram") {
      for (const article of all(document, "article")) {
        if (out.length >= MAX_MEDIA) break;
        if (first(article, "video")) continue;
        const r = apply(getRect, article, []);
        if (!onScreen(r)) continue;
        const img = instagramPhoto(article);
        if (img) apply(arrayPush, out, [img]);
      }
    }
    return out;
  }

  function describe(el) {
    if (!el || !el.isConnected) return null;
    const s = site();
    if (s === "reddit") return describeReddit(within(el, REDDIT_POST));
    if (el instanceof HTMLImageElement && s === "tiktok") {
      const card = within(el, TIKTOK_CARD) || document.body;
      const url = tiktokUrl(el);
      const images = postImages(card, TIKTOK_CDN);
      if (!url || !images.length) return null;
      return {
        url,
        site: s,
        title: tiktokTitle(card) || pageTitle(),
        thumbnail: images[0],
        images,
      };
    }
    if (el instanceof HTMLImageElement) {
      const url = instagramUrl(el);
      const image = bestImageUrl(el);
      if (!url || !image) return null;
      const article = within(el, "article");
      const images = article ? postImages(article, IG_CDN) : [image];
      return {
        url,
        site: s,
        title:
          (article && instagramTitle(article)) || text(attr(el, "alt"), 300),
        thumbnail: image,
        images: images.length ? images : [image],
      };
    }
    const url = pageUrlFor(el);
    if (!url) return null;
    let title = null;
    let images = [];
    if (s === "youtube") title = youtubeTitle();
    else if (s === "tiktok")
      title = tiktokTitle(within(el, TIKTOK_CARD) || document.body);
    else if (s === "instagram") {
      const article = within(el, "article");
      if (article) {
        title = instagramTitle(article);
        // A carousel mixing videos and photos: the photos it has loaded.
        images = postImages(article, IG_CDN);
      }
    }
    return {
      url,
      site: s,
      title: title || pageTitle(),
      thumbnail: absolute(
        attr(el, "poster") || (s === "youtube" ? "" : meta("og:image")) || "",
      ),
      images,
    };
  }

  // A feed (known site) keeps the button on the media in view even when the
  // pointer is elsewhere; other pages show it on hover or while one plays.
  function feedSite() {
    return site() !== "video";
  }

  function under(x, y, list) {
    for (const el of list) {
      const r = apply(getRect, el, []);
      if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) return el;
    }
    return null;
  }

  // The media in use: under the pointer, else the one playing, else on a
  // feed the one that fills most of the viewport (at least 35% of itself).
  function pickActive() {
    const list = apply(arrayFilter, candidates(), [
      (el) => describe(el) && !hasAnchored(el),
    ]);
    const now = Date.now();
    if (pointer) {
      const el = under(pointer.x, pointer.y, list);
      if (el) return el;
    }
    if (playing && now < playingUntil && apply(arrayIncludes, list, [playing]))
      return playing;
    if (!feedSite()) return null;
    let best = null;
    let bestArea = 0;
    for (const el of list) {
      const r = apply(getRect, el, []);
      const area = visibleArea(r);
      if (area >= r.width * r.height * 0.35 && area > bestArea) {
        best = el;
        bestArea = area;
      }
    }
    return best;
  }

  // ── Buttons ───────────────────────────────────────────────────────────
  // Styled through the CSSOM only: a page's strict style-src blocks <style>
  // elements, even in a shadow root, but never element.style. Every button
  // is one icon: a left click downloads with the Space's default; Shift+click
  // or a right click opens the Quality Picker.

  const REDUCED = globalThis.matchMedia
    ? globalThis.matchMedia("(prefers-reduced-motion: reduce)")
    : null;

  function styled(style, styles) {
    for (const name in styles)
      if (apply(hasOwn, styles, [name]))
        apply(setProperty, style, [name, styles[name], "important"]);
  }

  function css(el, styles) {
    styled(apply(styleOf, el, []), styles);
  }

  // `names` is attribute, value, attribute, value.
  function attributes(el, names) {
    for (let i = 0; i < names.length; i += 2)
      apply(setAttribute, el, [names[i], names[i + 1]]);
  }

  const DOWNLOAD_ICON = "M12 4v11m0 0 4.5-4.5M12 15l-4.5-4.5M5 19.5h14";
  const DONE_ICON = "m5.5 12.5 4.2 4.2L18.5 8";
  const BUSY_ICON = "M6 12h.01M12 12h.01M18 12h.01";
  const QUICK_TITLE = "Download (Shift+click or right-click for quality)";
  const PICKER_TITLE = "Choose video or audio quality";
  const FOCUS_RING = "0 0 0 2px #8ab4ff";

  // The glyph, and what draws another one in its place.
  function icon(path, size) {
    const ns = "http://www.w3.org/2000/svg";
    const svg = apply(createElementNS, document, [ns, "svg"]);
    attributes(svg, ["viewBox", "0 0 24 24", "aria-hidden", "true"]);
    styled(apply(svgStyleOf, svg, []), {
      width: `${size}px`,
      height: `${size}px`,
      flex: "none",
    });
    const line = apply(createElementNS, document, [ns, "path"]);
    attributes(line, [
      "d",
      path,
      "fill",
      "none",
      "stroke",
      "currentColor",
      "stroke-width",
      "2",
      "stroke-linecap",
      "round",
      "stroke-linejoin",
      "round",
    ]);
    apply(appendChild, svg, [line]);
    return { svg, draw: (next) => apply(setAttribute, line, ["d", next]) };
  }

  // Whether the button is where it was put, about its own size, and seen.
  function asDrawn(own, root, b, size) {
    if (apply(rootOf, b, []) !== root) return false;
    const r = apply(getRect, b, []);
    const most = size * MOST_GROWTH;
    if (apply(widthOf, r, []) > most || apply(heightOf, r, []) > most)
      return false;
    let seen = 1;
    let node = own;
    while (node && node !== document) {
      const kind = apply(kindOf, node, []);
      if (kind === Node.ELEMENT_NODE)
        seen *= NativeNumber(
          apply(getProperty, computedStyle(node), ["opacity"]) || 1,
        );
      // A row can sit in the site's own shadow root.
      node =
        apply(parentOf, node, []) ||
        (kind === Node.DOCUMENT_FRAGMENT_NODE
          ? apply(shadowHostOf, node, [])
          : null);
    }
    return seen >= LEAST_OPACITY;
  }

  // A page colour worth borrowing: anything but fully transparent.
  function painted(value) {
    return value &&
      value !== "transparent" &&
      !/^rgba\([^)]*,\s*0\)$/.test(value)
      ? value
      : null;
  }

  const itemsOf = (m) =>
    (m.images ? m.images.length : 0) + (m.videos ? m.videos.length : 0);

  // One download button in a closed shadow root. `look` is the site's own
  // shape: size, radius, colours, and how the host element sits in its row.
  // `media()` names what a press saves, read at the moment of the press.
  function downloadButton(look, media) {
    // Made in a document of its own: a page can define this tag as an element
    // of its own, and one of its making would be handed what is inside.
    const apart = apply(createDocument, apply(implementationOf, document, []), [
      "",
    ]);
    const own = apply(createElement, apart, [look.tag]);
    displayOf.set(own, look.display);
    css(own, {
      all: "initial",
      display: show ? look.display : "none",
      "align-items": "center",
      "justify-content": "center",
      "vertical-align": "middle",
      "box-sizing": "border-box",
      color: look.color || "currentColor",
    });
    if (look.host) css(own, look.host);
    const root = apply(attachShadow, own, [{ mode: "closed" }]);
    const image = look.clickKind === "image";
    const defaultKind = look.clickKind === "picker" ? "picker" : "quick";
    const restTitle =
      look.title || (defaultKind === "picker" ? PICKER_TITLE : QUICK_TITLE);
    const b = apply(createElement, document, ["button"]);
    let title = restTitle;
    const entitle = (next) => {
      title = next;
      apply(setAttribute, b, ["title", next]);
    };
    entitle(restTitle);
    attributes(b, [
      "type",
      "button",
      "aria-label",
      look.ariaLabel || (defaultKind === "picker" ? PICKER_TITLE : "Download"),
    ]);
    const rest = look.background || "transparent";
    css(b, {
      all: "unset",
      display: "inline-flex",
      "align-items": "center",
      "justify-content": "center",
      width: `${look.size}px`,
      height: `${look.size}px`,
      "border-radius": look.radius || "50%",
      background: rest,
      border: look.border || "none",
      "box-shadow": look.shadow || "none",
      "backdrop-filter": look.blur || "none",
      "-webkit-backdrop-filter": look.blur || "none",
      cursor: "pointer",
      color: "inherit",
      "box-sizing": "border-box",
      transition: REDUCED && REDUCED.matches ? "none" : "background 120ms ease",
    });
    const { svg, draw } = icon(DOWNLOAD_ICON, look.icon);
    apply(appendChild, b, [svg]);
    // A post that shows only some of its items says so before the press.
    const idleTitle = () => {
      const found = image ? null : media();
      const have = found ? itemsOf(found) : 0;
      return found && !found.tracks && found.total > have && have
        ? `Download (${have} of ${found.total} loaded)`
        : restTitle;
    };
    apply(addListener, b, [
      "pointerenter",
      () => {
        css(b, { background: look.hover, color: look.hoverColor || "inherit" });
        if (title === restTitle) entitle(idleTitle());
      },
    ]);
    apply(addListener, b, [
      "pointerleave",
      () => css(b, { background: rest, color: "inherit" }),
    ]);
    apply(addListener, b, [
      "focus",
      () => css(b, { "box-shadow": FOCUS_RING }),
    ]);
    apply(addListener, b, [
      "blur",
      () => css(b, { "box-shadow": look.shadow || "none" }),
    ]);
    let busy = 0;
    let done = 0;
    const fire = (asked) => {
      if (presses >= MAX_INTENTS || !asDrawn(own, root, b, look.size)) return;
      const kind = image ? "image" : asked;
      const found = media();
      if (!found) return;
      pressed = { __proto__: null, kind, media: found, before: pressed };
      presses += 1;
      cancel(busy);
      cancel(done);
      if (kind === "picker") {
        draw(DOWNLOAD_ICON);
        entitle(restTitle);
        return;
      }
      if (found.blocked && !itemsOf(found)) {
        // The host says why; nothing starts, so nothing may look started.
        entitle("Can't be saved from here");
        done = later(() => entitle(restTitle), FEEDBACK_MS);
        return;
      }
      draw(BUSY_ICON);
      entitle("Starting\u2026");
      busy = later(() => {
        draw(DONE_ICON);
        entitle("Downloading");
      }, 450);
      done = later(() => {
        draw(DOWNLOAD_ICON);
        entitle(restTitle);
      }, FEEDBACK_MS);
    };
    const hush = (event) => apply(stopPropagation, event, []);
    apply(addListener, b, [
      "click",
      (event) => {
        hush(event);
        apply(preventDefault, event, []);
        if (!event.isTrusted) return;
        fire(apply(shiftKeyOf, event, []) ? "picker" : defaultKind);
      },
    ]);
    apply(addListener, b, [
      "contextmenu",
      (event) => {
        hush(event);
        apply(preventDefault, event, []);
        if (!event.isTrusted) return;
        fire("picker");
      },
    ]);
    for (const type of [
      "pointerdown",
      "mousedown",
      "mouseup",
      "dblclick",
      "touchstart",
    ]) {
      apply(addListener, b, [type, hush]);
    }
    apply(appendChild, root, [b]);
    return own;
  }

  // ── Anchored buttons: beside the site's own actions ───────────────────

  // The whole unit a control sits in within its action row: it climbs while
  // the parent holds nothing else of the row, so the unit keeps the
  // control's own count ("✈ 388") and the button goes after both. `null`
  // when no row is found within a few levels.
  function actionUnit(control, isAction) {
    let unit = control;
    for (let i = 0; i < 8 && unit.parentElement; i += 1) {
      const parent = unit.parentElement;
      for (const child of parent.children) {
        if (child !== unit && !owned.has(child) && isAction(child)) return unit;
      }
      unit = parent;
    }
    return null;
  }

  // Rows given their button in this pass.
  let placed = new Set();

  function discard(own) {
    apply(removeNode, own, []);
    owned.delete(own);
  }

  // Puts `make()`'s button right after `unit`, once: a known button that
  // still sits there is kept, one the page moved or dropped is replaced, and
  // one left elsewhere in the row (the site rebuilt it around ours) goes.
  function anchor(unit, make) {
    const known = ownFor.get(unit);
    const kept =
      known && known.isConnected && known.previousElementSibling === unit;
    const row = unit.parentElement;
    if (row) {
      if (placed.has(row)) return known || null;
      placed.add(row);
    }
    let child = row && row.firstElementChild;
    while (child) {
      const next = child.nextElementSibling;
      if (owned.has(child) && !(kept && child === known)) discard(child);
      child = next;
    }
    if (kept) return known;
    if (known) discard(known);
    const own = make();
    apply(insertAfter, unit, [own]);
    ownFor.set(unit, own);
    owned.add(own);
    return own;
  }

  // Instagram: after the Share control and its count, one per post.
  const SHARE_LABEL =
    /^(share|share post|bagikan|bagikan postingan|kirim|send)$/i;

  function shareControls() {
    const out = [];
    for (const svg of all(document, "svg[aria-label]")) {
      if (out.length >= MAX_MEDIA) break;
      if (!SHARE_LABEL.test((attr(svg, "aria-label") || "").trim())) continue;
      const control = within(svg, "[role='button'],button,a");
      if (control && onScreen(apply(getRect, control, [])))
        apply(arrayPush, out, [control]);
    }
    return out;
  }

  // The post a Share control belongs to: its <article>, else (Reels, a post
  // page) the nearest ancestor that holds a video or a photo.
  function postScope(control) {
    const article = within(control, "article");
    if (article) return article;
    let node = control.parentElement;
    for (let i = 0; node && i < 14; i += 1, node = node.parentElement) {
      if (first(node, "video") || instagramPhoto(node)) return node;
    }
    return null;
  }

  // The whole post: its address, caption and every photo it has loaded.
  function describePost(scope) {
    const media = first(scope, "video") || instagramPhoto(scope);
    const found = media ? describe(media) : null;
    const url =
      (found && found.url) || instagramUrl(first(scope, "a,div") || scope);
    if (!url) return null;
    const images = postImages(scope, IG_CDN);
    return {
      url,
      site: "instagram",
      title: instagramTitle(scope) || (found && found.title) || pageTitle(),
      thumbnail: (found && found.thumbnail) || images[0] || null,
      images: images.length ? images : (found && found.images) || [],
    };
  }

  const hasIcon = (child) =>
    child.matches("svg[aria-label]") || !!first(child, "svg[aria-label]");

  function syncInstagram() {
    for (const control of shareControls()) {
      const scope = postScope(control);
      if (!scope) continue;
      let unit = actionUnit(control, hasIcon);
      if (!unit) {
        // No row: after the control's own wrappers and its count.
        unit = control;
        while (unit.parentElement && unit.parentElement.childElementCount === 1)
          unit = unit.parentElement;
      }
      anchor(unit, () =>
        downloadButton(
          {
            tag: "zephium-post-download",
            display: "inline-flex",
            size: 40,
            icon: 24,
            color: computedStyle(control).color,
            hover: "rgba(127, 127, 127, 0.16)",
          },
          () => (scope.isConnected ? describePost(scope) : null),
        ),
      );
    }
  }

  // YouTube: beside Share on a watch page and in each Short's action bar.
  const YT_ACTIONS =
    "#top-level-buttons-computed,ytd-watch-metadata #actions,#actions.ytd-reel-player-overlay-renderer,reel-action-bar-view-model,ytd-reel-video-renderer #actions,ytd-shorts #actions";

  function youtubeShareButtons() {
    const out = [];
    for (const b of all(document, "button[aria-label],#share-button button")) {
      if (out.length >= MAX_MEDIA) break;
      const label = (attr(b, "aria-label") || "").trim();
      const share = within(b, "#share-button") || SHARE_LABEL.test(label);
      if (!share || !within(b, YT_ACTIONS)) continue;
      if (!onScreen(apply(getRect, b, []))) continue;
      apply(arrayPush, out, [b]);
    }
    return out;
  }

  function youtubeId(url) {
    const m = (url || "").match(/(?:[?&]v=|\/shorts\/)([\w-]{6,20})/);
    return m ? m[1] : null;
  }

  function describeYoutube() {
    const url = youtubeUrl(null);
    if (!url) return null;
    const id = youtubeId(url);
    return {
      url,
      site: "youtube",
      title: youtubeTitle() || pageTitle(),
      thumbnail: id ? `https://i.ytimg.com/vi/${id}/hqdefault.jpg` : null,
      images: [],
    };
  }

  const hasButton = (child) =>
    child.matches("button,[role='button']") ||
    !!first(child, "button,[role='button']");

  function syncYoutube() {
    for (const share of youtubeShareButtons()) {
      const unit = actionUnit(share, hasButton);
      if (!unit) continue;
      const shorts = !!within(
        share,
        "reel-action-bar-view-model,ytd-reel-video-renderer,ytd-reel-player-overlay-renderer,ytd-shorts",
      );
      const style = computedStyle(share);
      const background =
        painted(style.backgroundColor) || "rgba(127, 127, 127, 0.14)";
      anchor(unit, () =>
        downloadButton(
          shorts
            ? {
                tag: "zephium-post-download",
                display: "flex",
                host: { margin: "0 0 16px", "justify-content": "center" },
                size: 48,
                icon: 24,
                color: style.color,
                background,
                hover: "rgba(127, 127, 127, 0.3)",
                clickKind: "picker",
              }
            : {
                tag: "zephium-post-download",
                display: "inline-flex",
                host: { "margin-left": "8px", "flex-shrink": "0" },
                size: 36,
                icon: 20,
                color: style.color,
                background,
                hover: "rgba(127, 127, 127, 0.3)",
                clickKind: "picker",
              },
          describeYoutube,
        ),
      );
    }
  }

  // TikTok: right below Comment in the post's action bar, in every view
  // (For You, Following, a profile or Search modal, /video/ and /photo/).
  const TIKTOK_COMMENT =
    "[data-e2e='comment-icon'],[data-e2e='browse-comment-icon'],[data-e2e$='comment-icon']";

  // The post an action bar belongs to: its feed card, else the nearest
  // ancestor holding the post's video or photos.
  function tiktokScope(control) {
    const card = within(control, TIKTOK_CARD);
    if (card) return card;
    let node = control.parentElement;
    for (let i = 0; node && i < 16; i += 1, node = node.parentElement) {
      if (first(node, "video") || tiktokPhoto(node)) return node;
    }
    return null;
  }

  function describeTiktok(scope) {
    const video = first(scope, "video");
    const url = tiktokUrl(video || scope, scope);
    if (!url) return null;
    // A video's cover is no photo: only a slideshow names its photos.
    const images = video ? [] : postImages(scope, TIKTOK_CDN);
    return {
      url,
      site: "tiktok",
      title: tiktokTitle(scope) || pageTitle(),
      thumbnail: images[0] || absolute(attr(video, "poster") || "") || null,
      images,
    };
  }

  const hasTiktokAction = (child) =>
    hasButton(child) || !!first(child, "[data-e2e$='-icon']");

  function syncTiktok() {
    let n = 0;
    for (const control of all(document, TIKTOK_COMMENT)) {
      if (n >= MAX_MEDIA) break;
      if (!onScreen(apply(getRect, control, []))) continue;
      const scope = tiktokScope(control);
      const unit = scope && actionUnit(control, hasTiktokAction);
      if (!unit) continue;
      n += 1;
      const circle = apply(getRect, control, []);
      const size = Math.round(Math.min(56, Math.max(32, circle.width || 48)));
      const style = computedStyle(control);
      anchor(unit, () =>
        downloadButton(
          {
            tag: "zephium-post-download",
            display: "flex",
            host: { margin: "8px 0", "justify-content": "center" },
            size,
            icon: Math.round(size / 2),
            color: style.color,
            background:
              painted(style.backgroundColor) || "rgba(127, 127, 127, 0.16)",
            hover: "rgba(127, 127, 127, 0.3)",
          },
          () => (scope.isConnected ? describeTiktok(scope) : null),
        ),
      );
    }
  }

  // Spotify: one icon among the player bar's right-hand controls for the song
  // playing, one in a playlist's or album's action bar for its songs. Both
  // only read text the page shows and always open the picker.
  const SPOTIFY_LIST =
    /^\/(?:intl-[\w-]+\/)?(playlist|album)\/([A-Za-z0-9]{10,40})\/?$/;
  const SPOTIFY_BAR =
    "[data-testid='now-playing-bar'],footer[aria-label],footer";
  // In order of preference: the first one present carries the icon.
  const SPOTIFY_CONTROLS = [
    "[data-testid='control-button-queue']",
    "[data-testid='lyrics-button']",
    "[data-testid='control-button-npv']",
    "[data-testid='pip-toggle-button']",
    "[data-testid='fullscreen-mode-button']",
    "button[aria-label='Queue'],button[aria-label='Antrean']",
  ];
  const SPOTIFY_ACTIONS = "[data-testid='action-bar-row']";
  const SPOTIFY_ROWS = "[data-testid='tracklist-row']";
  // Where the two icons sit now, so each exists once however the page
  // rebuilds what is around it.
  const spotifyOwn = { bar: null, list: null };
  // The rows of the open list seen so far, by their place in it: Spotify
  // keeps only the rows near the viewport in the page.
  let spotifyList = "";
  const spotifyRows = new Map();

  function spotifyListId() {
    const m = here().pathname.match(SPOTIFY_LIST);
    return m ? `${m[1]}/${m[2]}` : null;
  }

  // The names a scope's links give, each once.
  function spotifyNames(scope, links) {
    const names = [];
    for (const a of all(scope, links)) {
      const name = text(a.textContent, 300);
      if (name && !apply(arrayIncludes, names, [name]))
        apply(arrayPush, names, [name]);
    }
    return names.length ? names.join(", ").slice(0, 300) : null;
  }

  const spotifyArtists = (scope) =>
    spotifyNames(scope, 'a[href*="/artist/"]');

  // Who an album's header credits; a playlist's names only its curator.
  const spotifyAlbumArtist = (id) =>
    id.startsWith("album/")
      ? spotifyNames(document.documentElement, "[data-testid='creator-link']")
      : null;

  // `collection` is what the songs are listed in: `{ name, artist, type }`.
  function describeSpotify(name, collection, tracks, total) {
    const page = here();
    return {
      url: `https://open.spotify.com${page.pathname}`,
      site: "spotify",
      title: name,
      thumbnail: null,
      images: [],
      collection: collection && collection.name,
      collectionArtist: collection && collection.artist,
      collectionType: collection && collection.type,
      tracks,
      total,
    };
  }

  function describeSpotifyNow() {
    const bar = first(document.documentElement, SPOTIFY_BAR);
    const scope =
      first(bar, "[data-testid='now-playing-widget']") || bar || null;
    if (!scope) return null;
    const heading =
      first(scope, "[data-testid='context-item-info-title']") ||
      first(scope, "[data-testid='context-item-link']") ||
      first(scope, 'a[href*="/track/"]');
    const title = heading && text(heading.textContent, 300);
    const under = first(
      scope,
      "[data-testid='context-item-info-subtitles'],[data-testid='context-item-info-artist']",
    );
    const artist =
      spotifyArtists(scope) || (under && text(under.textContent, 300));
    if (!title || !artist) return null;
    return describeSpotify(
      `${artist} - ${title}`,
      null,
      [{ artist, title }],
      1,
    );
  }

  // The list's own rows, never the recommendations under it.
  function spotifyTracklist() {
    return (
      first(
        document.documentElement,
        "[data-testid='playlist-tracklist'],[data-testid='track-list'],[data-testid='album-tracklist']",
      ) || first(document.documentElement, "main")
    );
  }

  function collectSpotifyRows() {
    const id = spotifyListId();
    if (id !== spotifyList) {
      spotifyList = id;
      spotifyRows.clear();
    }
    const list = id && spotifyTracklist();
    if (!list) return;
    // An album row may leave its artist to the header.
    const albumArtist = spotifyAlbumArtist(id);
    const seen = [];
    let place = 0;
    for (const row of all(list, SPOTIFY_ROWS)) {
      place += 1;
      const holder = within(row, "[aria-rowindex]");
      const at = parseInt(attr(holder, "aria-rowindex") || "", 10) || place;
      const link =
        first(row, "[data-testid='internal-track-link']") ||
        first(row, 'a[href*="/track/"]');
      const title = link && text(link.textContent, 300);
      const artist = spotifyArtists(row) || albumArtist;
      if (title && artist)
        apply(arrayPush, seen, [{ at, track: { artist, title } }]);
    }
    // Sorted or filtered: a known place now holds another song, so what was
    // remembered is no longer this list's order.
    for (const { at, track } of seen) {
      const known = spotifyRows.get(at);
      if (
        known &&
        (known.title !== track.title || known.artist !== track.artist)
      ) {
        spotifyRows.clear();
        break;
      }
    }
    for (const { at, track } of seen)
      if (spotifyRows.size < 1000) spotifyRows.set(at, track);
  }

  function describeSpotifyList() {
    collectSpotifyRows();
    if (!spotifyRows.size) return null;
    const places = [...spotifyRows.keys()].sort((a, b) => a - b);
    const tracks = [];
    for (const at of places) {
      if (tracks.length >= MAX_TRACKS) break;
      apply(arrayPush, tracks, [spotifyRows.get(at)]);
    }
    const heading =
      first(document.documentElement, "[data-testid='entityTitle']") ||
      first(document.documentElement, "main h1");
    const name =
      (heading && text(heading.textContent, 300)) ||
      text(document.title, 300) ||
      "Spotify";
    // The grid counts its header as a row.
    const list = spotifyTracklist();
    const grid =
      list &&
      (list.matches("[aria-rowcount]") ? list : first(list, "[aria-rowcount]"));
    const rows = parseInt(attr(grid, "aria-rowcount") || "", 10) || 0;
    const id = spotifyListId();
    return describeSpotify(
      name,
      {
        name,
        artist: spotifyAlbumArtist(id),
        type: id.startsWith("album/") ? "album" : "playlist",
      },
      tracks,
      Math.max(rows - 1, spotifyRows.size),
    );
  }

  // Puts the icon of `slot` after `unit`, and takes it from anywhere else.
  function placeSpotify(slot, unit, look, media) {
    const known = spotifyOwn[slot];
    const own = unit
      ? anchor(unit, () =>
          downloadButton(
            {
              tag: "zephium-post-download",
              display: "inline-flex",
              host: { "flex-shrink": "0" },
              color: "rgb(179, 179, 179)",
              hoverColor: "#fff",
              hover: "transparent",
              clickKind: "picker",
              ...look,
            },
            media,
          ),
        )
      : null;
    if (known && known !== own) {
      apply(removeNode, known, []);
      owned.delete(known);
    }
    spotifyOwn[slot] = own;
  }

  function syncSpotify() {
    const bar = first(document.documentElement, SPOTIFY_BAR);
    let control = null;
    for (const selector of SPOTIFY_CONTROLS) {
      control = first(bar, selector);
      if (control) break;
    }
    placeSpotify(
      "bar",
      control && describeSpotifyNow() ? actionUnit(control, hasButton) : null,
      {
        size: 32,
        icon: 16,
        title: "Download audio",
        ariaLabel: "Download audio",
      },
      describeSpotifyNow,
    );
    collectSpotifyRows();
    const row = spotifyList && first(document.documentElement, SPOTIFY_ACTIONS);
    let last = first(row, "[data-testid='more-button']");
    if (row && !last) for (const b of all(row, "button")) last = b;
    placeSpotify(
      "list",
      last ? actionUnit(last, hasButton) : null,
      {
        size: 40,
        icon: 24,
        title: "Download songs",
        ariaLabel: "Download songs",
      },
      describeSpotifyList,
    );
  }

  // ── Posts of X, Reddit, Facebook and Threads ──────────────────────────
  // Each names only what its own post shows: its photos, its clips (a page
  // yt-dlp reads, or the file itself on Threads) and how many items it has.

  // An item's own post is the nearest one: a post quoted inside another
  // never lends it its media.
  const ownItem = (el, scope, selector) => within(el, selector) === scope;

  // `https` address of the file a <video> plays, itself or by its <source>.
  function fileOf(video) {
    const named = [video.currentSrc, video.src];
    for (const source of all(video, "source"))
      apply(arrayPush, named, [attr(source, "src")]);
    for (const raw of named) {
      const url = raw && !raw.startsWith("blob:") ? absolute(raw) : null;
      if (url && url.startsWith("https:")) return url;
    }
    return null;
  }

  // The last thing in an action row that is not ours.
  function rowEnd(row) {
    let last = row ? row.lastElementChild : null;
    while (last && owned.has(last)) last = last.previousElementSibling;
    return last;
  }

  // One button after `unit` while the post has something to save.
  function syncPost(unit, describeOwn, size, styled) {
    if (!unit) return false;
    if (!describeOwn()) {
      const known = ownFor.get(unit);
      if (known) {
        apply(removeNode, known, []);
        owned.delete(known);
        ownFor.delete(unit);
      }
      return false;
    }
    anchor(unit, () =>
      downloadButton(
        {
          tag: "zephium-post-download",
          display: "inline-flex",
          host: { "flex-shrink": "0", "align-self": "center" },
          size,
          icon: Math.round(size * 0.56),
          color: computedStyle(styled).color,
          hover: "rgba(127, 127, 127, 0.16)",
        },
        describeOwn,
      ),
    );
    return true;
  }

  // X. Signed out, its page carries no data-testid: only roles and labels.
  const X_POST = "article";
  const X_STATUS = /^\/(\w{1,20})\/status\/(\d{5,25})(?:\/|$)/;
  const X_QUOTE = "div[role='link']";

  function xPost(article) {
    if (!article) return null;
    const time = first(article, "a[href*='/status/'] time");
    const links = time ? [within(time, "a")] : [];
    for (const a of all(article, "a[href*='/status/']"))
      apply(arrayPush, links, [a]);
    for (const a of links) {
      if (within(a, X_QUOTE)) continue;
      const url = absolute(attr(a, "href") || "");
      const m = url && new NativeURL(url).pathname.match(X_STATUS);
      if (m)
        return {
          user: m[1],
          id: m[2],
          url: `${here().origin}/${m[1]}/status/${m[2]}`,
        };
    }
    const m = here().pathname.match(X_STATUS);
    return m
      ? {
          user: m[1],
          id: m[2],
          url: `${here().origin}/${m[1]}/status/${m[2]}`,
        }
      : null;
  }

  const xMedia = (raw) => {
    const url = raw && absolute(raw);
    if (!url) return null;
    const u = new NativeURL(url);
    return u.hostname === "pbs.twimg.com" && u.pathname.startsWith("/media/")
      ? url
      : null;
  };

  function describeX(article) {
    if (!article.isConnected) return null;
    const videos = [];
    const covers = new Set();
    let gifs = 0;
    for (const v of all(article, "video")) {
      if (within(v, X_QUOTE)) continue;
      const poster = attr(v, "poster") || "";
      const src = v.currentSrc || v.src || "";
      // A GIF is a short looping file; its status has no /video/ page.
      if (/\/tweet_video(_thumb)?\//.test(poster + " " + src)) gifs += 1;
      const cover = absolute(poster);
      if (cover) covers.add(new NativeURL(cover).pathname);
      apply(arrayPush, videos, [v]);
    }
    const images = [];
    const places = new Set();
    const seen = new Set();
    for (const img of all(article, "img")) {
      if (images.length >= MAX_IMAGES) break;
      if (within(img, X_QUOTE)) continue;
      const url = xMedia(img.currentSrc || img.src);
      const path = url && new NativeURL(url).pathname;
      // A video's cover lives under /media/ too.
      if (!url || covers.has(path) || seen.has(path)) continue;
      seen.add(path);
      const link = attr(within(img, "a[href*='/photo/']"), "href") || "";
      const m = link.match(/\/photo\/(\d{1,2})/);
      if (m) places.add(parseInt(m[1], 10));
      apply(arrayPush, images, [url]);
    }
    const total = images.length + videos.length;
    if (!total) return null;
    const post = xPost(article);
    if (!post) return null;
    let clips = [];
    if (videos.length === 1 && (gifs || !images.length)) {
      // The post's own page: alone it is one video, and a GIF has no other.
      clips = [post.url];
    } else if (videos.length > gifs) {
      // /video/N counts the photos too: the places no photo takes.
      for (let n = 1; n <= total && clips.length < videos.length; n += 1)
        if (places.size !== images.length || !places.has(n))
          apply(arrayPush, clips, [`${post.url}/video/${n}`]);
      // Without the photos' places the clips cannot be told apart.
      if (places.size !== images.length) clips = [post.url];
    }
    const caption = first(article, "[data-testid='tweetText'],div[lang]");
    return {
      url: post.url,
      site: "x",
      title:
        (caption && !within(caption, X_QUOTE) && text(caption.textContent, 300)) ||
        `@${post.user} on X`,
      thumbnail:
        images[0] || absolute(attr(videos[0], "poster") || "") || null,
      images,
      videos: images.length || clips.length > 1 ? clips : [],
      total,
    };
  }

  function syncX() {
    let n = 0;
    for (const article of all(document, X_POST)) {
      if (n >= MAX_MEDIA) break;
      if (!onScreen(apply(getRect, article, []))) continue;
      // The player's own controls are a group as well.
      const reply = first(
        article,
        "[role='group'] [data-testid='reply'],[role='group'] button[aria-label*='Reply'],[role='group'] button[aria-label*='Balas']",
      );
      const row = reply && within(reply, "[role='group']");
      if (!row) continue;
      if (syncPost(rowEnd(row), () => describeX(article), 34, reply)) n += 1;
    }
  }

  // Reddit: the post element states its address, title and kind.
  const REDDIT_POST = "shreddit-post";

  function redditPosts() {
    const out = [];
    for (const post of all(document, REDDIT_POST)) {
      if (out.length >= MAX_MEDIA) break;
      if (onScreen(apply(getRect, post, []))) apply(arrayPush, out, [post]);
    }
    return out;
  }

  function redditUrl(post) {
    const url = absolute(attr(post, "permalink") || "");
    if (!url) return null;
    const u = new NativeURL(url);
    return /^\/(r|user)\/[\w-]+\/comments\/\w+/.test(u.pathname)
      ? here().origin + u.pathname
      : null;
  }

  const redditImage = (raw) => {
    const url = raw && absolute(raw);
    if (!url) return null;
    const host = new NativeURL(url).hostname;
    return host === "i.redd.it" || host === "preview.redd.it" ? url : null;
  };

  // The widest address an <img> names, also while it waits to be loaded.
  function lazyImageUrl(img, admit) {
    let best = null;
    let bestWidth = -1;
    for (const name of ["src", "data-lazy-src", "data-src"]) {
      const url = admit(attr(img, name));
      if (url && bestWidth < 0) {
        best = url;
        bestWidth = 0;
      }
    }
    for (const name of ["srcset", "data-lazy-srcset", "data-srcset"]) {
      // Split between candidates only: an address may hold a comma.
      for (const part of (attr(img, name) || "").split(/,\s+/)) {
        const [src, size] = part.trim().split(/\s+/);
        const width = parseInt(size || "", 10) || 0;
        const url = src && width > bestWidth ? admit(src) : null;
        if (url) {
          best = url;
          bestWidth = width;
        }
      }
    }
    return best;
  }

  // `preview.redd.it/a-title-v0-<id>.jpg` and `i.redd.it/<id>.jpg` are one.
  const redditId = (url) =>
    new NativeURL(url).pathname.replace(/^\/(?:.*-v0-)?/, "").split(".")[0];

  function describeReddit(post) {
    if (!post || !post.isConnected) return null;
    const url = redditUrl(post);
    if (!url) return null;
    const kind = attr(post, "post-type") || "";
    const images = [];
    const seen = new Set();
    const add = (found) => {
      if (!found || images.length >= MAX_IMAGES || seen.has(redditId(found)))
        return;
      seen.add(redditId(found));
      apply(arrayPush, images, [found]);
    };
    const carousel = first(post, "gallery-carousel");
    const player = !!first(post, "shreddit-player,shreddit-player-2,video");
    const video = kind === "video" || (player && !carousel);
    let slides = 0;
    if (!video) {
      const linked = redditImage(attr(post, "content-href"));
      if (!carousel && linked) add(linked);
      if (carousel) {
        for (const li of all(carousel, "li")) if (first(li, "img")) slides += 1;
        for (const img of all(carousel, "img"))
          add(lazyImageUrl(img, redditImage));
      } else if (!images.length && kind !== "text" && kind !== "link") {
        for (const img of all(post, "img")) {
          if (within(img, "[slot='credit-bar'],a[href^='/user/']")) continue;
          add(lazyImageUrl(img, redditImage));
          if (images.length) break;
        }
      }
      if (!images.length) return null;
    }
    return {
      url,
      site: "reddit",
      title: text(attr(post, "post-title"), 300) || pageTitle(),
      thumbnail: images[0] || null,
      images,
      videos: [],
      total: Math.max(slides, images.length),
    };
  }

  function syncReddit() {
    for (const post of redditPosts()) {
      // The row is in the post's own (open) shadow root.
      const row =
        post.shadowRoot &&
        post.shadowRoot.querySelector(
          "[data-testid='action-row'],.shreddit-post-container",
        );
      syncPost(rowEnd(row), () => describeReddit(post), 32, post);
    }
  }

  // Facebook: a feed post is a numbered or labelled article; a comment is an
  // article inside one. Reels and Watch have none: the nearest ancestor that
  // holds the video.
  const FB_POST =
    "[aria-posinset],[data-pagelet^='FeedUnit'],[role='article'],[role='dialog']";
  const FB_ACTION =
    /^(share|bagikan|comment|leave a comment|komentar|komentari|beri komentar|tulis komentar|send this to friends.*|kirim ini ke teman.*)$/i;
  const FB_CDN = /(^|\.)fbcdn\.net$/;

  function facebookScope(control) {
    let post = within(control, FB_POST);
    if (post && within(post.parentElement, "[aria-posinset]"))
      post = within(post.parentElement, "[aria-posinset]");
    if (post) return post;
    let node = control.parentElement;
    for (let i = 0; node && i < 16; i += 1, node = node.parentElement)
      if (first(node, "video")) return node;
    return null;
  }

  const facebookPhotoLink = "a[href*='/photo'],a[href*='fbid=']";

  function describeFacebook(scope) {
    if (!scope.isConnected) return null;
    const video = first(scope, "video");
    const images = [];
    const seen = new Set();
    let more = 0;
    for (const link of all(scope, facebookPhotoLink)) {
      // A comment's own picture is not the post's.
      const holder = within(link, "[role='article']");
      if (holder && holder !== scope && !holder.matches("[aria-posinset]"))
        continue;
      // The last photo of a long post is covered by "+7".
      const plus = (link.textContent || "").trim().match(/^\+\s?(\d{1,3})$/);
      if (plus) more = parseInt(plus[1], 10);
      const img = first(link, "img");
      if (!img || images.length >= MAX_IMAGES) continue;
      const r = apply(getRect, img, []);
      if (Math.max(r.width, img.naturalWidth || 0) < 120) continue;
      const url = cdnImage(img, FB_CDN);
      const path = url && new NativeURL(url).pathname;
      if (!url || seen.has(path)) continue;
      seen.add(path);
      apply(arrayPush, images, [url]);
    }
    if (!images.length && !video) return null;
    let clip = video && facebookUrl(video);
    let own = clip;
    for (const a of own ? [] : all(scope, "a[href]")) {
      const href = attr(a, "href") || "";
      if (/\/posts\/|\/permalink|story_fbid=|\/photo|fbid=/.test(href)) {
        const url = absolute(href);
        if (url && new NativeURL(url).hostname.endsWith("facebook.com")) {
          own = url;
          // A post's page is read for its video too; a photo's is not.
          if (video && /\/posts\/|\/permalink|story_fbid=/.test(href))
            clip = url;
          break;
        }
      }
    }
    own = own || absolute(here().href);
    if (!own) return null;
    const message = first(
      scope,
      "[data-ad-preview='message'],[data-ad-comet-preview='message']",
    );
    return {
      url: own,
      site: "facebook",
      title: (message && text(message.textContent, 300)) || pageTitle(),
      thumbnail: images[0] || null,
      images,
      videos: images.length && clip ? [clip] : [],
      total: images.length + more + (video ? 1 : 0),
      blocked: video && !clip ? "blob_video" : null,
    };
  }

  // Posts whose row carries our button now: their media never floats too.
  let anchoredPosts = new Set();

  function syncFacebook() {
    anchoredPosts = new Set();
    let n = 0;
    const rows = new Set();
    for (const control of all(document, "[role='button']")) {
      if (n >= MAX_MEDIA) break;
      const label = (attr(control, "aria-label") || "").trim();
      const own = label || (control.textContent || "").trim();
      if (own.length > 60 || !FB_ACTION.test(own)) continue;
      if (!onScreen(apply(getRect, control, []))) continue;
      const scope = facebookScope(control);
      // Comment and Share sit in one row: the button goes once, at its end.
      if (!scope || anchoredPosts.has(scope)) continue;
      const unit = actionUnit(control, hasButton);
      const row = unit && unit.parentElement;
      if (!row || rows.has(row)) continue;
      rows.add(row);
      if (syncPost(rowEnd(row), () => describeFacebook(scope), 36, control)) {
        anchoredPosts.add(scope);
        n += 1;
      }
    }
  }

  // Threads: every post is one pressable container; its icons are named by
  // their <title>, or a label.
  const THREADS_POST = "[data-pressable-container='true']";
  const THREADS_LINK = /^\/(@[\w.]{1,40})\/post\/([\w-]{5,40})/;

  function describeThreads(scope) {
    if (!scope.isConnected) return null;
    let post = null;
    for (const a of all(scope, "a[href*='/post/']")) {
      if (!ownItem(a, scope, THREADS_POST)) continue;
      const url = absolute(attr(a, "href") || "");
      post = url && new NativeURL(url).pathname.match(THREADS_LINK);
      if (post) break;
    }
    post = post || here().pathname.match(THREADS_LINK);
    if (!post) return null;
    const images = [];
    const seen = new Set();
    for (const img of all(scope, "img")) {
      if (images.length >= MAX_IMAGES) break;
      if (!ownItem(img, scope, THREADS_POST)) continue;
      // An avatar is a big file shown small.
      if (apply(getRect, img, []).width < 100) continue;
      if (/profile picture|foto profil/i.test(attr(img, "alt") || "")) continue;
      const url = bestImageUrl(img);
      const path = url && new NativeURL(url).pathname;
      if (!url || seen.has(path)) continue;
      seen.add(path);
      apply(arrayPush, images, [url]);
    }
    const videos = [];
    let count = 0;
    for (const v of all(scope, "video")) {
      if (!ownItem(v, scope, THREADS_POST)) continue;
      count += 1;
      const file = fileOf(v);
      if (file) apply(arrayPush, videos, [file]);
    }
    if (!images.length && !count) return null;
    return {
      url: `${here().origin}/${post[1]}/post/${post[2]}`,
      site: "threads",
      title: `${post[1]} on Threads`,
      thumbnail: images[0] || null,
      images,
      videos,
      total: images.length + count,
      blocked: count > videos.length ? "blob_video" : null,
    };
  }

  function syncThreads() {
    let n = 0;
    for (const svg of all(document, `${THREADS_POST} svg`)) {
      if (n >= MAX_MEDIA) break;
      const title = first(svg, "title");
      const label = attr(svg, "aria-label") || (title && title.textContent);
      if (!SHARE_LABEL.test((label || "").trim())) continue;
      const control = within(svg, "[role='button'],button");
      const scope = control && within(control, THREADS_POST);
      if (!scope || !onScreen(apply(getRect, control, []))) continue;
      const unit = actionUnit(control, hasButton);
      if (syncPost(unit, () => describeThreads(scope), 36, svg)) n += 1;
    }
  }

  // Whether the buttons now in the page's rows are shown.
  let revealed = false;

  function syncAnchored() {
    for (const own of owned) {
      if (!own.isConnected) owned.delete(own);
      else if (show !== revealed)
        css(own, { display: show ? displayOf.get(own) : "none" });
    }
    revealed = show;
    if (!show) return;
    placed = new Set();
    const s = site();
    if (s === "instagram") syncInstagram();
    else if (s === "youtube") syncYoutube();
    else if (s === "tiktok") syncTiktok();
    else if (s === "spotify") syncSpotify();
    else if (s === "x") syncX();
    else if (s === "reddit") syncReddit();
    else if (s === "facebook") syncFacebook();
    else if (s === "threads") syncThreads();
  }

  // ── The floating button: plain <video> pages ──────────────────────────
  // Sites with an action bar get their button there and never this one. On
  // Facebook and Reddit a post whose row was not found (a layout without
  // one) still gets it, so its video is never left without a button.

  function floats() {
    const s = site();
    return s === "facebook" || s === "reddit" || s === "video";
  }

  function hasAnchored(el) {
    if (site() === "reddit") {
      const root = el.shadowRoot;
      return !!root && !!root.querySelector("zephium-post-download");
    }
    if (site() !== "facebook") return false;
    for (const scope of anchoredPosts)
      if (scope.isConnected && scope.contains(el)) return true;
    return false;
  }

  function floatingButton(tag, clickKind, media) {
    const own = downloadButton(
      {
        tag,
        clickKind,
        ...(clickKind === "image"
          ? { title: "Download image", ariaLabel: "Download image" }
          : {}),
        display: "block",
        size: 36,
        icon: 18,
        color: "#fff",
        background: "rgba(18, 18, 22, 0.72)",
        border: "1px solid rgba(255, 255, 255, 0.22)",
        shadow: "0 4px 16px rgba(0, 0, 0, 0.32)",
        blur: "blur(12px) saturate(1.4)",
        hover: "rgba(18, 18, 22, 0.9)",
      },
      media,
    );
    css(own, {
      position: "fixed",
      "z-index": "2147483646",
      top: "0",
      left: "0",
      opacity: "0",
      "pointer-events": "none",
      transition: REDUCED && REDUCED.matches ? "none" : "opacity 140ms ease",
    });
    return own;
  }

  function ensureFloat() {
    if (host) return;
    host = floatingButton("zephium-media-grabber", "quick", () =>
      current ? describe(current) : null,
    );
    apply(addListener, host, [
      "pointerenter",
      () => {
        hovered = true;
      },
    ]);
    apply(addListener, host, [
      "pointerleave",
      () => {
        hovered = false;
        schedule(PICK);
      },
    ]);
    (document.fullscreenElement || document.documentElement).append(host);
  }

  // Portrait players keep their own actions on the right edge: the button
  // sits top-left there, top-right elsewhere, inset from the media's corner.
  function vertical(rect) {
    return (
      site() === "facebook" &&
      (rect.height > rect.width * 1.15 || /\/reels?\//.test(here().pathname))
    );
  }

  const FLOAT_SIZE = 36;
  const CONTROL =
    "a[href],button,input,select,textarea,summary,[role='button'],[role='link'],[role='slider'],[role='menuitem']";

  // The site's own control lying over `el` where the button would go. One that
  // takes up most of `el` is a layer over it, not a control in a corner.
  function controlAt(own, el, r, left, top) {
    const far = FLOAT_SIZE - 2;
    const spots = [2, 2, far, 2, 2, far, far, far, far / 2, far / 2];
    for (let i = 0; i < spots.length; i += 2) {
      const over = apply(elementsAt, document, [
        left + spots[i],
        top + spots[i + 1],
      ]);
      for (let j = 0; j < over.length; j += 1) {
        const hit = over[j];
        if (hit === el) break;
        if (hit === own || hit === host || hit === imageHost) continue;
        const control = within(hit, CONTROL);
        if (!control || control.contains(el)) continue;
        const c = apply(getRect, control, []);
        if (c.width < r.width * 0.6 && c.height < r.height * 0.6) return c;
      }
    }
    return null;
  }

  // Where in `el` a button goes: its own upper corner, else the other one,
  // else below the controls that hold both.
  function cornerOf(own, el, leftSide) {
    const r = apply(getRect, el, []);
    const above = r.top > 0 ? r.top : 0;
    const start = above + INSET;
    const lowest = above + (r.bottom - above) / 2 - FLOAT_SIZE;
    const at = (onLeft) =>
      onLeft ? r.left + INSET : r.right - FLOAT_SIZE - INSET;
    for (const onLeft of [leftSide, !leftSide])
      if (!controlAt(own, el, r, at(onLeft), start))
        return { onLeft, down: start - r.top };
    let top = start;
    for (let i = 0; i < 4; i += 1) {
      const blocking = controlAt(own, el, r, at(leftSide), top);
      if (!blocking) return { onLeft: leftSide, down: top - r.top };
      top = blocking.bottom + 8;
      if (top > lowest) break;
    }
    return { onLeft: leftSide, down: start - r.top };
  }

  // Puts a floating button at `corner` of `el`, wherever `el` is now.
  function float(own, el, corner) {
    const parent = document.fullscreenElement || document.documentElement;
    if (own.parentNode !== parent) parent.append(own);
    const r = apply(getRect, el, []);
    const left = corner.onLeft
      ? r.left + INSET
      : r.right - FLOAT_SIZE - INSET;
    const wanted = r.top + corner.down;
    const top = wanted > INSET ? wanted : INSET;
    css(own, {
      transform: `translate(${Math.max(4, Math.round(left))}px, ${Math.max(4, Math.round(top))}px)`,
      opacity: "1",
      display: "block",
      "pointer-events": "auto",
    });
  }

  let corner = null;
  let imageCorner = null;

  function place(el) {
    ensureFloat();
    corner = cornerOf(host, el, vertical(apply(getRect, el, [])));
    float(host, el, corner);
    host.setAttribute("data-on", "");
  }

  function hide() {
    if (current && host) {
      host.removeAttribute("data-on");
      css(host, { opacity: "0", "pointer-events": "none" });
    }
    current = null;
  }

  // Keeps what floats on its media while the page moves under it.
  function follow() {
    if (current && corner && current.isConnected) float(host, current, corner);
    if (currentImage && imageCorner && currentImage.isConnected)
      float(imageHost, currentImage, imageCorner);
  }

  // ── One image: searches, and any other page ───────────────────────────

  const IMAGE_FILE = /\.(jpe?g|png|webp|gif|avif|bmp)$/i;

  function imageSearch() {
    const page = here();
    const h = page.hostname.toLowerCase().replace(/^www\./, "");
    const q = page.searchParams;
    if (/^google\.(com|[a-z]{2}|com?\.[a-z]{2})$/.test(h))
      return page.pathname === "/imgres" ||
        (page.pathname === "/search" &&
          (q.get("udm") === "2" || q.get("tbm") === "isch"))
        ? "google"
        : null;
    if (h === "bing.com" || h === "cn.bing.com")
      return page.pathname.startsWith("/images/") ? "bing" : null;
    if (h === "duckduckgo.com")
      return q.get("ia") === "images" || q.get("iax") === "images"
        ? "duckduckgo"
        : null;
    return null;
  }

  function httpsUrl(raw) {
    const url = raw ? absolute(raw) : null;
    return url && url.startsWith("https:") ? url : null;
  }

  function param(link, name) {
    const url = link && absolute(attr(link, "href") || "");
    return url ? new NativeURL(url).searchParams.get(name) : null;
  }

  const inlineSource = (raw) => /^(data|blob):/i.test(raw || "");

  // Google writes a result's address into its link only under the pointer,
  // and swaps the open preview from a thumbnail to the image itself: read
  // now, every time, never kept.
  function googleImage(img) {
    const link = within(img, "a[href*='imgurl=']");
    const named = httpsUrl(param(link, "imgurl"));
    if (named) return { url: named };
    const src = img.currentSrc || img.src;
    const url = httpsUrl(src);
    const own =
      url &&
      /(^|\.)(gstatic\.com|google\.[a-z.]+|googleusercontent\.com)$/.test(
        new NativeURL(url).hostname,
      );
    if (url && !own) return { url };
    // Only a result may be refused aloud; a logo is not one.
    return within(img, "[data-lpage],[data-docid]") ? { inline: true } : null;
  }

  function bingImage(img) {
    const tile = within(img, "a[m],a[href*='mediaurl=']");
    const raw = attr(tile, "m");
    if (raw) {
      try {
        const url = httpsUrl(JSON.parse(raw).murl);
        if (url) return { url };
      } catch (_) {
        // Not the tile's data: its link names the image as well.
      }
    }
    const url =
      httpsUrl(param(tile, "mediaurl")) || httpsUrl(img.currentSrc || img.src);
    if (url) return { url };
    return tile ? { inline: true } : null;
  }

  function duckImage(img) {
    // The open result links the file; a tile only has DuckDuckGo's copy.
    const panel = within(img, "aside,[role='dialog']");
    for (const a of panel ? all(panel, "a[href]") : []) {
      const url = httpsUrl(attr(a, "href"));
      if (url && IMAGE_FILE.test(new NativeURL(url).pathname)) return { url };
    }
    const src = httpsUrl(img.currentSrc || img.src);
    if (!src) return null;
    const u = new NativeURL(src);
    if (u.hostname !== "external-content.duckduckgo.com") return { url: src };
    if (u.pathname.startsWith("/ip")) return null;
    return { url: httpsUrl(u.searchParams.get("u")) || src };
  }

  function resolveImage(img) {
    const search = imageSearch();
    if (search === "google") return googleImage(img);
    if (search === "bing") return bingImage(img);
    if (search === "duckduckgo") return duckImage(img);
    const url = lazyImageUrl(img, httpsUrl) || httpsUrl(img.currentSrc);
    if (url) return { url };
    return inlineSource(img.currentSrc || img.src) ? { inline: true } : null;
  }

  function describeImage(img) {
    if (!img || !img.isConnected) return null;
    const found = resolveImage(img);
    if (!found) return null;
    return {
      // Only says which site: the browser knows the page itself, and a
      // search's address can be longer than one may be.
      url: `${here().origin}/`,
      site: "video",
      title: text(attr(img, "alt"), 300),
      thumbnail: null,
      images: found.url ? [found.url] : [],
      videos: [],
      total: 0,
      blocked: found.inline ? "inline_image" : null,
    };
  }

  // Images get the button where their setting says so, and never on a site
  // that has its own.
  const imagesOn = () =>
    site() === "video" && (imageSearch() ? searchImages : webImages);

  // The image under the pointer, whatever the page lays over it.
  function pickImage() {
    if (!pointer) return null;
    const least = imageSearch() ? 80 : 160;
    for (const el of apply(elementsAt, document, [pointer.x, pointer.y])) {
      if (el instanceof HTMLVideoElement) return null;
      if (!(el instanceof HTMLImageElement)) continue;
      const r = apply(getRect, el, []);
      if (r.width < least || r.height < least) continue;
      // A tiny file stretched wide is a backdrop or a tracker.
      if (el.naturalWidth && el.naturalWidth < least / 2) continue;
      return describeImage(el) ? el : null;
    }
    return null;
  }

  function hideImage() {
    if (currentImage && imageHost) {
      imageHost.removeAttribute("data-image-on");
      css(imageHost, { opacity: "0", "pointer-events": "none" });
    }
    currentImage = null;
  }

  function updateImage() {
    if (!imagesOn()) {
      hideImage();
      return;
    }
    const held = imageHovered && currentImage && currentImage.isConnected;
    if (held) {
      follow();
      return;
    }
    const next = pickImage();
    if (!next || (host && host.hasAttribute("data-on"))) {
      hideImage();
      return;
    }
    currentImage = next;
    if (!imageHost) {
      imageHost = floatingButton("zephium-image-grabber", "image", () =>
        describeImage(currentImage),
      );
      apply(addListener, imageHost, [
        "pointerenter",
        () => {
          imageHovered = true;
        },
      ]);
      apply(addListener, imageHost, [
        "pointerleave",
        () => {
          imageHovered = false;
          schedule(PICK);
        },
      ]);
    }
    imageCorner = cornerOf(imageHost, next, false);
    float(imageHost, next, imageCorner);
    imageHost.setAttribute("data-image-on", "");
  }

  function updateVideo() {
    if (!show || !floats()) {
      hide();
      return;
    }
    // The button stays put while the pointer is on it.
    if (hovered && current && current.isConnected) {
      follow();
      return;
    }
    const next = pickActive();
    if (!next) {
      hide();
      return;
    }
    current = next;
    place(next);
  }

  const active = () => show || searchImages || webImages;
  // Whether a button can float here at all, and so follows the pointer.
  const floating = () => (show && floats()) || imagesOn();

  // Work waits here for its turn: a feed changes on every frame, and reading
  // it that often is what made long scrolling slow.
  const FOLLOW = 1;
  const PICK = 2;
  const ROWS = 4;
  let due = 0;
  let frame = 0;
  let timer = 0;
  let wakesAt = 0;
  let pickedAt = -PICK_MS;
  let rowsAt = -ROWS_MS;

  function schedule(work) {
    due |= work;
    if (!due || frame) return;
    const now = clock();
    const picks = due & PICK ? pickedAt + PICK_MS - now : ROWS_MS;
    const rows = due & ROWS ? rowsAt + ROWS_MS - now : ROWS_MS;
    const wait = due & FOLLOW ? 0 : picks < rows ? picks : rows;
    if (wait <= 0) {
      frame = raf(run);
      return;
    }
    if (timer && wakesAt <= now + wait) return;
    cancel(timer);
    wakesAt = now + wait;
    timer = later(() => {
      timer = 0;
      schedule(0);
    }, wait);
  }

  function run() {
    frame = 0;
    if (!watching) return;
    const now = clock();
    const follows = due & FOLLOW;
    due &= ~FOLLOW;
    if (due & ROWS && now - rowsAt >= ROWS_MS) {
      due &= ~ROWS;
      rowsAt = now;
      syncAnchored();
    }
    if (due & PICK && now - pickedAt >= PICK_MS) {
      due &= ~PICK;
      pickedAt = now;
      updateVideo();
      updateImage();
    } else if (follows) follow();
    // What was just placed is no news.
    if (observer) apply(takeRecords, observer, []);
    schedule(0);
  }

  // Feeds swap their items in place, so any change to the tree is a reason to
  // look again, in its turn. Nothing is watched while no button is on or the
  // page is hidden.
  const observer = NativeMutationObserver
    ? new NativeMutationObserver(() => schedule(ROWS | (floating() ? PICK : 0)))
    : null;
  const observe = NativeMutationObserver && NativeMutationObserver.prototype.observe;
  const disconnect =
    NativeMutationObserver && NativeMutationObserver.prototype.disconnect;
  const takeRecords =
    NativeMutationObserver && NativeMutationObserver.prototype.takeRecords;
  let watching = false;

  function watch() {
    const root = document.documentElement;
    const wanted = !!root && active() && !apply(hiddenOf, document, []);
    if (wanted === watching) return;
    watching = wanted;
    if (wanted) {
      if (observer)
        apply(observe, observer, [root, { childList: true, subtree: true }]);
      schedule(ROWS | PICK);
      return;
    }
    if (observer) apply(disconnect, observer, []);
    cancel(timer);
    timer = 0;
    due = 0;
  }

  // Something of the page's moved or changed, not its tree alone.
  function stirred() {
    if (watching) schedule(ROWS | (floating() ? FOLLOW | PICK : 0));
  }

  apply(addListener, document, ["visibilitychange", watch]);
  apply(addListener, document, [
    "pointermove",
    (event) => {
      if (!event.isTrusted) return;
      pointer = { x: event.clientX, y: event.clientY };
      if (watching && floating()) schedule(PICK);
    },
    { passive: true, capture: true },
  ]);
  apply(addListener, document, [
    "mouseout",
    (event) => {
      // Left the window: nothing is under the pointer any more.
      if (!event.relatedTarget) {
        pointer = null;
        if (watching && floating()) schedule(PICK);
      }
    },
    { passive: true, capture: true },
  ]);
  apply(addListener, document, [
    "play",
    (event) => {
      const v = event.target;
      if (!(v instanceof HTMLVideoElement)) return;
      playing = v;
      playingUntil = Date.now() + 4000;
      if (watching && floating()) schedule(PICK);
    },
    true,
  ]);
  for (const type of [
    "scroll",
    "resize",
    "fullscreenchange",
    "yt-navigate-finish",
    "popstate",
    "load",
  ]) {
    apply(
      addListener,
      type === "scroll" || type === "resize" || type === "load"
        ? globalThis
        : document,
      [type, stirred, { passive: true, capture: true }],
    );
  }

  function drain(token, enabled, onSearches, onPages) {
    if (token !== TOKEN) return "{}";
    show = enabled === true;
    searchImages = onSearches === true;
    webImages = onPages === true;
    watch();
    syncAnchored();
    updateVideo();
    updateImage();
    if (observer && watching) apply(takeRecords, observer, []);
    const media = [];
    const seen = new Set();
    for (const el of candidates()) {
      const m = describe(el);
      if (m && !seen.has(m.url)) {
        seen.add(m.url);
        apply(arrayPush, media, [m]);
      }
    }
    // Built from primitive strings only: JSON.stringify of a string never
    // consults toJSON, so the page cannot rewrite the result.
    const str = (v) => (typeof v === "string" ? stringify(v) : "null");
    // A press names the post's photos; the media list needs none.
    const list = (items) => {
      let out = "[";
      const n = Math.min(items ? items.length : 0, MAX_IMAGES);
      for (let i = 0; i < n; i += 1) out += (i ? "," : "") + str(items[i]);
      return out + "]";
    };
    // A press on Spotify names songs instead.
    const named = (m) => {
      let out = "";
      const n = Math.min(m.tracks.length, MAX_TRACKS);
      for (let i = 0; i < n; i += 1)
        out += `${i ? "," : ""}{"artist":${str(m.tracks[i].artist)},"title":${str(m.tracks[i].title)}}`;
      return `,"collection":${str(m.collection)},"collectionArtist":${str(m.collectionArtist)},"collectionType":${str(m.collectionType)},"total":${m.total >>> 0},"tracks":[${out}]`;
    };
    const one = (m, withImages) =>
      `{"url":${str(m.url)},"site":${str(m.site)},"title":${str(m.title)},"thumbnail":${str(m.thumbnail)}` +
      (withImages ? `,"images":${list(m.images)}` : "") +
      (withImages && !m.tracks
        ? `,"videos":${list(m.videos)},"total":${m.total >>> 0},"blocked":${str(m.blocked)}`
        : "") +
      (withImages && m.tracks ? named(m) : "") +
      "}";
    let out = '{"media":[';
    for (let i = 0; i < media.length; i += 1)
      out += (i ? "," : "") + one(media[i], false);
    // Oldest first.
    let waiting = "";
    for (let press = pressed; press; press = press.before) {
      const kind =
        press.kind === "picker" || press.kind === "image"
          ? press.kind
          : "quick";
      waiting = `{"kind":"${kind}","media":${one(press.media, true)}}${waiting ? "," : ""}${waiting}`;
    }
    pressed = null;
    presses = 0;
    return `${out}],"intents":[${waiting}]}`;
  }

  defineProperty(globalThis, KEY, {
    value: Object.freeze({ drain }),
    writable: false,
    configurable: false,
    enumerable: false,
  });
})();
