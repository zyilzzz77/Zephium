// Runs the scriptlet library in a sandbox with stand-ins for the page APIs it
// wraps, on synthetic YouTube-shaped payloads.
import { readFileSync } from 'node:fs';
import { strict as assert } from 'node:assert';
import vm from 'node:vm';

const library = new URL('../../crates/zephium-blocker/src/scriptlets/', import.meta.url);
const source = (name) => readFileSync(new URL(name, library), 'utf8')
  .split('\n').filter((line) => !line.startsWith('//')).join('\n');
const files = ['pattern.js', 'json-pruner.js', 'request-matcher.js', 'timer-booster.js', 'text-replacer.js',
  'json-prune.js', 'json-prune-fetch-response.js', 'json-prune-xhr-response.js', 'nano-settimeout-booster.js',
  'nano-setinterval-booster.js', 'trusted-replace-fetch-response.js', 'trusted-replace-xhr-response.js',
  'trusted-prevent-dom-bypass.js', 'no-xhr-if.js', 'object-editor.js', 'trusted-edit-inbound-object.js',
  'zephium-player-marker.js'];

const page = (fetchBody) => {
  class FakeXhr extends EventTarget {
    open(method, url) { this.method = method; this.url = url; }
    send() {}
    abort() {}
  }
  for (const name of ['responseText', 'response']) {
    Object.defineProperty(FakeXhr.prototype, name, {
      configurable: true,
      enumerable: true,
      get() {
        const textual = this.responseType === undefined || this.responseType === '' || this.responseType === 'text';
        if (name === 'responseText' && !textual) {
          throw new DOMException('not text', 'InvalidStateError');
        }
        return name === 'response' && this.responseType === 'json' ? JSON.parse(this.body) : this.body;
      },
    });
  }
  // Each page wraps its own Response, as each document does.
  const PageResponse = class Response extends globalThis.Response {};
  const timers = [];
  const context = {
    Response: PageResponse, Request, Headers, XMLHttpRequest: FakeXhr, Event, DOMException, URL, TextEncoder, Blob, console, timers,
    setTimeout: (handler, delay) => timers.push(['timeout', delay]),
    setInterval: (handler, delay) => timers.push(['interval', delay]),
  };
  context.window = context;
  context.self = context;
  context.fetch = async (resource) => {
    const response = new PageResponse(fetchBody, { status: 200, headers: { 'content-type': 'application/json' } });
    Object.defineProperty(response, 'url', { value: String(resource) });
    return response;
  };
  vm.createContext(context);
  vm.runInContext(files.map(source).join('\n'), context);
  return context;
};

const player = () => ({
  playabilityStatus: { status: 'OK' },
  adPlacements: [{ adPlacementRenderer: { config: { kind: 'AD_PLACEMENT_KIND_START' } } }],
  adSlots: [{ adSlotRenderer: {} }],
  playerAds: [{ playerLegacyDesktopWatchAdsRenderer: {} }],
  streamingData: { formats: [1, 2] },
});

// The pruner: chains, wildcards, removal tokens and required props.
{
  const context = page('{}');
  const prune = (remove, require, value) => context.zephiumJsonPruner(remove, require)(value);
  assert.deepEqual(prune('a.b', '', { a: { b: 1, c: 2 } }).value, { a: { c: 2 } });
  assert.deepEqual(prune('[].ad', '', [{ ad: 1, x: 1 }, { ad: 2 }]).value, [{ x: 1 }, {}]);
  assert.deepEqual(prune('*.ad', '', { one: { ad: 1 }, two: { ad: 2, y: 3 } }).value, { one: {}, two: { y: 3 } });
  assert.deepEqual(
    prune('entries.[-].command.isAd', '', { entries: [{ command: { isAd: true } }, { id: 2 }, { command: { isAd: 1 } }] }).value,
    { entries: [{ id: 2 }] },
  );
  assert.deepEqual(prune('slots.{-}.promoted', '', { slots: { a: { promoted: 1 }, b: {} } }).value, { slots: { b: {} } });
  const kept = prune('adPlacements', 'playabilityStatus missing', player());
  assert.equal(kept.changed, false);
  assert.ok(kept.value.adPlacements);
  assert.equal(prune('nothing.here', '', player()).changed, false);
}

// The pattern argument.
{
  const context = page('{}');
  assert.ok(context.zephiumPattern('/\\/player(\\?|$)/')('https://www.youtube.com/youtubei/v1/player?key=1'));
  assert.ok(!context.zephiumPattern('/\\/player(\\?|$)/')('https://www.youtube.com/youtubei/v1/player_ads'));
  assert.ok(context.zephiumPattern('player')('/v1/player'));
  assert.ok(context.zephiumPattern('')('anything'));
  assert.ok(!context.zephiumPattern('/(/')('anything'));
}

// json-prune: JSON.parse and Response.json.
{
  const context = page('{}');
  context.zephiumJsonPrune('adPlacements adSlots playerAds');
  const parsed = vm.runInContext(`JSON.parse(${JSON.stringify(JSON.stringify(player()))})`, context);
  assert.deepEqual(Object.keys(parsed), ['playabilityStatus', 'streamingData']);
  const viaResponse = await vm.runInContext(`new Response(${JSON.stringify(JSON.stringify(player()))}).json()`, context);
  assert.deepEqual(Object.keys(viaResponse), ['playabilityStatus', 'streamingData']);
  assert.match(vm.runInContext('String(JSON.parse)', context), /native code/);
}

// json-prune-fetch-response: only matching requests, and the response keeps its address.
{
  const context = page(JSON.stringify(player()));
  context.zephiumJsonPruneFetchResponse('adPlacements adSlots playerAds', '', 'propsToMatch', '/\\/player(\\?|$)/');
  const edited = await context.fetch('https://www.youtube.com/youtubei/v1/player?prettyPrint=false', { method: 'POST' });
  assert.equal(edited.url, 'https://www.youtube.com/youtubei/v1/player?prettyPrint=false');
  assert.equal(edited.status, 200);
  assert.deepEqual(Object.keys(await edited.json()), ['playabilityStatus', 'streamingData']);
  const other = await context.fetch('https://www.youtube.com/youtubei/v1/next');
  assert.ok((await other.json()).adPlacements);
  const named = page(JSON.stringify(player()));
  named.zephiumJsonPruneFetchResponse('adSlots', '', 'propsToMatch', 'method:POST');
  assert.ok((await (await named.fetch('/x', { method: 'GET' })).json()).adSlots);
  assert.equal((await (await named.fetch('/x', { method: 'POST' })).json()).adSlots, undefined);
  const text = page('not json');
  text.zephiumJsonPruneFetchResponse('adSlots', '', 'propsToMatch', 'player');
  assert.equal(await (await text.fetch('/player')).text(), 'not json');
}

// json-prune-xhr-response: text and json response types.
{
  const context = page('{}');
  context.zephiumJsonPruneXhrResponse('adPlacements adSlots', '', 'propsToMatch', '/\\/player(?:\\?.+)?$/');
  const request = (url, responseType) => {
    const xhr = new context.XMLHttpRequest();
    xhr.open('POST', url);
    xhr.responseType = responseType;
    xhr.readyState = 4;
    xhr.body = JSON.stringify(player());
    return xhr;
  };
  const textual = request('https://www.youtube.com/youtubei/v1/player?key=1', '');
  assert.deepEqual(Object.keys(JSON.parse(textual.responseText)), ['playabilityStatus', 'playerAds', 'streamingData']);
  assert.equal(textual.response, textual.responseText);
  const json = request('https://www.youtube.com/youtubei/v1/player', 'json');
  assert.deepEqual(Object.keys(json.response), ['playabilityStatus', 'playerAds', 'streamingData']);
  const untouched = request('https://www.youtube.com/youtubei/v1/next', '');
  assert.ok(JSON.parse(untouched.responseText).adPlacements);
  const early = request('https://www.youtube.com/youtubei/v1/player', '');
  early.readyState = 3;
  assert.ok(JSON.parse(early.responseText).adPlacements);
}

// The text replacer: `*`, strings and regular expressions as String.prototype.replace, and `includes`.
{
  const context = page('{}');
  const edit = (pattern, replacement, text, ...options) => context.zephiumTextReplacer(pattern, replacement, options)(text);
  assert.equal(edit('*', '', 'anything'), '');
  assert.equal(edit('*', '{}', 'anything'), '{}');
  assert.equal(edit('"adSlots"', '"no_ads"', '{"adSlots":[],"x":{"adSlots":1}}'), '{"no_ads":[],"x":{"adSlots":1}}');
  assert.equal(edit('/"ad\\w+"/g', '"no_ads"', '{"adSlots":1,"adPlacements":2}'), '{"no_ads":1,"no_ads":2}');
  assert.equal(edit('/A(b)/i', '$1$1', 'xaby'), 'xbby');
  assert.equal(edit('absent', 'x', 'text'), null);
  assert.equal(edit('a', 'b', 'a', 'includes', 'zzz'), null);
  assert.equal(edit('a', 'b', 'a z', 'includes', '/z$/'), 'b z');
  assert.equal(context.zephiumTextReplacer('', 'x', []), null);
  assert.equal(context.zephiumTextReplacer('/(/', 'x', []), null);
  // One expression serves every response: a sticky or global one starts each from the beginning.
  for (const pattern of ['/a/y', '/a/g']) {
    const reused = context.zephiumTextReplacer(pattern, 'b', []);
    assert.equal(reused('ab'), 'bb', pattern);
    assert.equal(reused('ab'), 'bb', pattern);
  }
}

// A player response shaped like YouTube's, as text, for the replace scriptlets.
const playerText = () => JSON.stringify({
  responseContext: { serviceTrackingParams: [] },
  playabilityStatus: { status: 'OK' },
  streamingData: { formats: [{ itag: 18 }] },
  adPlacements: [{ adPlacementRenderer: { config: { adPlacementConfig: { kind: 'AD_PLACEMENT_KIND_START' } }, adSlotLoggingData: { serializedSlotAdServingDataEntry: 'EAE' } } }],
  adSlots: [{ adSlotRenderer: { adSlotMetadata: { slotType: 'SLOT_TYPE_PLAYER_BYTES' } } }],
  adBreakHeartbeatParams: 'Q0FB',
  videoDetails: { videoId: 'dQw0000000A', title: 'A' },
});

// trusted-replace-fetch-response: the rules' own patterns, only on matching requests, keeping the address.
{
  const context = page(playerText());
  context.zephiumTrustedReplaceFetchResponse('"adPlacements"', '"no_ads"', 'player?');
  const edited = await context.fetch('https://www.youtube.com/youtubei/v1/player?prettyPrint=false', { method: 'POST' });
  assert.equal(edited.url, 'https://www.youtube.com/youtubei/v1/player?prettyPrint=false');
  assert.equal(edited.status, 200);
  const body = await edited.json();
  assert.equal(body.adPlacements, undefined);
  assert.ok(body.no_ads && body.adSlots && body.streamingData);
  assert.ok((await (await context.fetch('https://www.youtube.com/youtubei/v1/next')).json()).adPlacements);
  const both = page(playerText());
  both.zephiumTrustedReplaceFetchResponse('"adPlacements"', '"no_ads"', 'player?');
  both.zephiumTrustedReplaceFetchResponse('"adSlots"', '"no_ads"', 'player?');
  const keys = Object.keys(await (await both.fetch('/youtubei/v1/player?key=1')).json());
  assert.ok(!keys.includes('adPlacements') && !keys.includes('adSlots') && keys.includes('videoDetails'));
  const named = page(playerText());
  named.zephiumTrustedReplaceFetchResponse('*', '', 'method:/GET|HEAD/');
  assert.equal(await (await named.fetch('/x', { method: 'GET' })).text(), '');
  assert.ok((await (await named.fetch('/x', { method: 'POST' })).json()).adSlots);
  const gated = page(playerText());
  gated.zephiumTrustedReplaceFetchResponse('"adSlots"', '"no_ads"', '', 'includes', 'notInThisBody');
  assert.ok((await (await gated.fetch('/player')).json()).adSlots);
  const untouched = page(playerText());
  untouched.zephiumTrustedReplaceFetchResponse('', 'x', 'player');
  assert.ok((await (await untouched.fetch('/player')).json()).adSlots);
  // A URL-only call is a GET, and a method fetch() normalizes matches in upper case.
  const methods = page(playerText());
  methods.zephiumTrustedReplaceFetchResponse('"adSlots"', '"no_ads"', 'method:GET');
  assert.equal((await (await methods.fetch('/x')).json()).adSlots, undefined);
  const posted = page(playerText());
  posted.zephiumTrustedReplaceFetchResponse('"adSlots"', '"no_ads"', 'method:POST');
  assert.equal((await (await posted.fetch('/x', { method: 'post' })).json()).adSlots, undefined);
  assert.ok((await (await posted.fetch('/x', { method: 'patch' })).json()).adSlots);
  // A request from another realm is known by its tag, not its prototype.
  const foreign = page(playerText());
  foreign.zephiumTrustedReplaceFetchResponse('"adSlots"', '"no_ads"', 'player?');
  const request = { url: 'https://www.youtube.com/youtubei/v1/player?key=1', method: 'POST', [Symbol.toStringTag]: 'Request' };
  assert.equal((await (await foreign.fetch(request)).json()).adSlots, undefined);
  // Copies of the edited response, and copies of those, keep its address.
  const copied = await foreign.fetch('https://www.youtube.com/youtubei/v1/player?key=2');
  assert.equal(copied.clone().url, 'https://www.youtube.com/youtubei/v1/player?key=2');
  assert.equal(copied.clone().clone().url, 'https://www.youtube.com/youtubei/v1/player?key=2');
  assert.equal((await copied.clone().json()).adSlots, undefined);
}

// trusted-replace-xhr-response: the rules' regular expressions on text and json responses.
{
  const request = (context, url, responseType) => {
    const xhr = new context.XMLHttpRequest();
    xhr.open('POST', url);
    xhr.responseType = responseType;
    xhr.readyState = 4;
    xhr.body = playerText();
    return xhr;
  };
  const cut = page('{}');
  cut.zephiumTrustedReplaceXhrResponse('/"adPlacements.*?("adSlots"|"adBreakHeartbeatParams")/gms', '$1', '/\\/player(?:\\?.+)?$/');
  const textual = request(cut, 'https://www.youtube.com/youtubei/v1/player?key=1', '');
  assert.deepEqual(Object.keys(JSON.parse(textual.responseText)),
    ['responseContext', 'playabilityStatus', 'streamingData', 'adSlots', 'adBreakHeartbeatParams', 'videoDetails']);
  assert.equal(textual.response, textual.responseText);
  const json = request(cut, 'https://www.youtube.com/youtubei/v1/player', 'json');
  assert.equal(json.response.adPlacements, undefined);
  assert.equal(json.response.videoDetails.videoId, 'dQw0000000A');
  assert.ok(JSON.parse(request(cut, 'https://www.youtube.com/youtubei/v1/next', '').responseText).adPlacements);
  const early = request(cut, 'https://www.youtube.com/youtubei/v1/player', '');
  early.readyState = 3;
  assert.ok(JSON.parse(early.responseText).adPlacements);
  // The other rule takes the placements out with what follows them, up to the closing bracket.
  const whole = page('{}');
  whole.zephiumTrustedReplaceXhrResponse('/"adPlacements.*?([A-Z]"\\}|"\\}{2,4})\\}\\],/', '', '/playlist\\?list=|\\/player(?:\\?.+)?$|watch\\?[tv]=/');
  const pruned = JSON.parse(request(whole, 'https://www.youtube.com/youtubei/v1/player', '').responseText);
  assert.equal(pruned.adPlacements, undefined);
  assert.ok(pruned.adSlots && pruned.videoDetails);
  // An edit that leaves a json response unparsable keeps the original.
  const broken = page('{}');
  broken.zephiumTrustedReplaceXhrResponse('*', '{', '');
  assert.ok(request(broken, '/player', 'json').response.adSlots);
  // A lower-case method open() normalizes still matches, and responseText of json still throws.
  const typed = page('{}');
  typed.zephiumTrustedReplaceXhrResponse('"adSlots"', '"no_ads"', 'method:POST');
  const lower = new typed.XMLHttpRequest();
  lower.open('post', '/player');
  lower.responseType = '';
  lower.readyState = 4;
  lower.body = playerText();
  assert.equal(JSON.parse(lower.responseText).adSlots, undefined);
  const asJson = request(typed, '/player', 'json');
  assert.throws(() => asJson.responseText, { name: 'InvalidStateError' });
  assert.equal(asJson.response.adSlots, undefined);
}

// no-xhr-if: matching requests never leave and complete with the directive's body.
{
  const task = () => new Promise((resolve) => setTimeout(resolve, 0));
  const later = (handler, delay) => setTimeout(handler, delay);
  const context = page('{}');
  context.setTimeout = later;
  context.zephiumNoXhrIf('/\\/api\\/stats\\/atr\\?.+&docid=/ method:POST');
  const sent = [];
  context.XMLHttpRequest.prototype.send = new Proxy(context.XMLHttpRequest.prototype.send, {});
  const open = (method, url, responseType = '') => {
    const xhr = new context.XMLHttpRequest();
    xhr.responseType = responseType;
    xhr.addEventListener('load', () => sent.push(['load', url]));
    xhr.open(method, url);
    return xhr;
  };
  const atr = open('POST', 'https://www.youtube.com/api/stats/atr?ns=yt&rt=1.0&docid=abc');
  const events = [];
  for (const type of ['readystatechange', 'load', 'loadend']) {
    atr.addEventListener(type, () => events.push(type));
  }
  atr.send('body');
  assert.deepEqual(events, []);
  // Like a native request, it completes from a later task, not a microtask.
  await Promise.resolve();
  assert.deepEqual(events, []);
  await task();
  assert.deepEqual(events, ['readystatechange', 'load', 'loadend']);
  assert.throws(() => atr.send(), { name: 'InvalidStateError' });
  assert.equal(atr.readyState, 4);
  assert.equal(atr.status, 200);
  assert.equal(atr.responseText, '');
  assert.equal(atr.responseURL, 'https://www.youtube.com/api/stats/atr?ns=yt&rt=1.0&docid=abc');
  // A relative address is matched as written and reported resolved, without its fragment.
  const relative = page('{}');
  relative.setTimeout = later;
  relative.document = { baseURI: 'https://www.youtube.com/watch?v=1' };
  relative.zephiumNoXhrIf('/^\\/api\\/stats\\/qoe/');
  const qoe = new relative.XMLHttpRequest();
  qoe.open('GET', '/api/stats/qoe?x=1#frag', false);
  qoe.send();
  assert.equal(qoe.responseURL, 'https://www.youtube.com/api/stats/qoe?x=1');
  const get = open('GET', 'https://www.youtube.com/api/stats/atr?ns=yt&docid=abc');
  get.send();
  await task();
  assert.equal(get.readyState, undefined);
  // open() sends a lower-case POST as POST.
  const lower = open('post', 'https://www.youtube.com/api/stats/atr?ns=yt&docid=abc');
  lower.send();
  await task();
  assert.equal(lower.status, 200);
  // An abort before completion ends it; so does a listener that opens the request again.
  const aborted = open('POST', 'https://www.youtube.com/api/stats/atr?ns=yt&docid=abc');
  const abortedEvents = [];
  aborted.addEventListener('load', () => abortedEvents.push('load'));
  aborted.send();
  aborted.abort();
  await task();
  assert.deepEqual(abortedEvents, []);
  assert.equal(aborted.status, undefined);
  const reopened = open('POST', 'https://www.youtube.com/api/stats/atr?ns=yt&docid=abc');
  const reopenedEvents = [];
  reopened.addEventListener('readystatechange', () => {
    reopenedEvents.push('readystatechange');
    reopened.open('GET', 'https://www.youtube.com/next');
  });
  reopened.addEventListener('load', () => reopenedEvents.push('load'));
  reopened.send();
  await task();
  assert.deepEqual(reopenedEvents, ['readystatechange']);
  // One response object per type, and responseText only for text.
  const objects = page('{}');
  objects.setTimeout = later;
  objects.zephiumNoXhrIf('ads.js', 'emptyObj');
  const typed = new objects.XMLHttpRequest();
  typed.responseType = 'json';
  typed.open('GET', 'https://cdn.test/ads.js');
  typed.send();
  await task();
  assert.equal(typeof typed.response, 'object');
  assert.equal(typed.response, typed.response);
  assert.throws(() => typed.responseText, { name: 'InvalidStateError' });
  typed.responseType = 'text';
  assert.equal(typed.response, '{}');
  assert.equal(typed.responseText, '{}');
  const directive = (value, responseType = '') => {
    const other = page('{}');
    other.zephiumNoXhrIf('ads.js !example.com', value);
    const xhr = new other.XMLHttpRequest();
    xhr.responseType = responseType;
    xhr.open('GET', 'https://cdn.test/ads.js', false);
    xhr.send();
    return xhr.response;
  };
  assert.equal(directive(''), '');
  assert.equal(directive('true').length, 10);
  assert.equal(directive('emptyObj'), '{}');
  assert.equal(JSON.stringify(directive('emptyArr', 'json')), '[]');
  assert.equal(directive('length:5-7').length >= 5, true);
  assert.equal(directive('war:noop-vast3.xml'), '');
  const negated = page('{}');
  negated.zephiumNoXhrIf('ads.js !example.com');
  const kept = new negated.XMLHttpRequest();
  kept.open('GET', 'https://example.com/ads.js', false);
  kept.send();
  assert.equal(kept.readyState, undefined);
  const silent = page('{}');
  silent.zephiumNoXhrIf();
  assert.equal(Object.getOwnPropertyDescriptor(silent.XMLHttpRequest.prototype, 'status'), undefined);
}

// trusted-prevent-dom-bypass: a frame inserted by the named method uses the parent's patched function.
{
  const parent = page('{}');
  const frameWindow = vm.createContext({ fetch: async () => 'frame', JSON });
  vm.runInContext('this.fetch = fetch; this.JSON = JSON;', frameWindow);
  // Each querySelectorAll accepts only its own kind of receiver, as the DOM's do.
  class FakeElement {
    constructor(children = []) { this.children = children; }
    querySelectorAll() {
      if (!(this instanceof FakeElement)) { throw new TypeError('Illegal invocation'); }
      return this.children;
    }
  }
  class FakeFrame extends FakeElement {
    constructor(view) { super(); this.contentWindow = null; this.view = view; }
  }
  class FakeFragment {
    constructor(children) { this.children = children; }
    querySelectorAll() {
      if (!(this instanceof FakeFragment)) { throw new TypeError('Illegal invocation'); }
      return this.children;
    }
  }
  // Inserting a fragment moves its children out of it, as the DOM does.
  const makeNode = () => {
    const Node = function Node(connected = true) { this.connected = connected; };
    Object.defineProperty(Node.prototype, 'isConnected', { get() { return this.connected; } });
    Node.prototype.appendChild = function appendChild(child) {
      const inner = child instanceof FakeFragment ? FakeFragment : FakeElement;
      for (const frame of this.connected ? [child, ...inner.prototype.querySelectorAll.call(child)] : []) {
        if (frame instanceof FakeFrame) { frame.contentWindow = frame.view; }
      }
      if (child instanceof FakeFragment) { child.children = []; }
      return child;
    };
    return Node;
  };
  const dom = { HTMLElement: FakeElement, Element: FakeElement, DocumentFragment: FakeFragment };
  const Node = makeNode();
  Object.assign(parent, { Node, ...dom });
  parent.fetch = new Proxy(parent.fetch, { apply: () => Promise.resolve('patched') });
  parent.zephiumTrustedPreventDomBypass('Node.prototype.appendChild', 'fetch');
  const frame = new FakeFrame(frameWindow);
  new Node().appendChild(frame);
  assert.equal(await frameWindow.fetch('/youtubei/v1/player'), 'patched');
  // A dotted target, on a frame inside the inserted element.
  const parsing = page('{}');
  const ParsingNode = makeNode();
  Object.assign(parsing, { Node: ParsingNode, ...dom });
  vm.runInContext('JSON.parse = new Proxy(JSON.parse, { apply: () => "parent" });', parsing);
  parsing.zephiumTrustedPreventDomBypass('Node.prototype.appendChild', 'JSON.parse');
  const nestedWindow = vm.createContext({});
  const nested = new FakeFrame(vm.runInContext('globalThis', nestedWindow));
  new ParsingNode().appendChild(new FakeElement([nested]));
  assert.equal(vm.runInContext('JSON.parse("1")', nestedWindow), 'parent');
  // A frame inside a fragment, which the insertion empties.
  const fragmentWindow = vm.createContext({});
  const inFragment = new FakeFrame(vm.runInContext('globalThis', fragmentWindow));
  new ParsingNode().appendChild(new FakeFragment([inFragment]));
  assert.equal(vm.runInContext('JSON.parse("1")', fragmentWindow), 'parent');
  // A named control shadowing querySelectorAll on the inserted node changes nothing.
  const shadowedWindow = vm.createContext({});
  const shadowed = new FakeElement([new FakeFrame(vm.runInContext('globalThis', shadowedWindow))]);
  shadowed.querySelectorAll = () => { throw new Error('a form control'); };
  new ParsingNode().appendChild(shadowed);
  assert.equal(vm.runInContext('JSON.parse("1")', shadowedWindow), 'parent');
  // A detached receiver gives its frames no window, so nothing is scanned.
  const detached = new FakeElement([new FakeFrame(vm.createContext({}))]);
  let scanned = 0;
  const counted = detached.children[0];
  Object.defineProperty(counted, 'contentWindow', { get() { scanned++; return null; }, configurable: true });
  new ParsingNode(false).appendChild(detached);
  assert.equal(scanned, 0);
  const whole = page('{}');
  const WholeNode = makeNode();
  Object.assign(whole, { Node: WholeNode, ...dom, document: {} });
  whole.zephiumTrustedPreventDomBypass('Node.prototype.appendChild');
  const replaced = new FakeFrame(vm.createContext({}));
  new WholeNode().appendChild(replaced);
  assert.equal(replaced.contentWindow, vm.runInContext('globalThis', whole));
  assert.equal(replaced.contentDocument, whole.document);
  const missing = page('{}');
  missing.zephiumTrustedPreventDomBypass('No.such.method', 'fetch');
}

// Timer boosters: the needle, the exact delay or `*`, and the 50x bound.
{
  const context = page('{}');
  context.zephiumSetTimeoutBooster('[native code]', '17000', '0.001');
  vm.runInContext(`setTimeout(Function.prototype.bind.call(() => {}, null), 17000);
    setTimeout(() => {}, 17000);
    setTimeout(Function.prototype.bind.call(() => {}, null), 16000);`, context);
  assert.deepEqual(context.timers, [['timeout', 340], ['timeout', 17000], ['timeout', 16000]]);
  const any = page('{}');
  any.zephiumSetIntervalBooster('', '*', '');
  vm.runInContext('setInterval(() => {}, 4000)', any);
  assert.deepEqual(any.timers, [['interval', 200]]);
  const defaults = page('{}');
  defaults.zephiumSetTimeoutBooster();
  vm.runInContext('setTimeout(() => {}, 1000); setTimeout(() => {}, 999)', defaults);
  assert.deepEqual(defaults.timers, [['timeout', 50], ['timeout', 999]]);
  const slower = page('{}');
  slower.zephiumSetTimeoutBooster('', '*', '200');
  vm.runInContext('setTimeout(() => {}, 10)', slower);
  assert.deepEqual(slower.timers, [['timeout', 500]]);
}

// Object edits: the queries the compiler admits, as edit-queries.json lists them for both readers.
{
  const context = page('{}');
  const queries = JSON.parse(readFileSync(new URL('edit-queries.json', import.meta.url), 'utf8'));
  for (const query of queries.accepted) {
    assert.notEqual(context.zephiumObjectEditor(query), undefined, query);
  }
  for (const query of queries.rejected) {
    assert.equal(context.zephiumObjectEditor(query), undefined, query);
  }
}

// trusted-edit-inbound-object: today's YouTube rules on the objects the player stringifies.
{
  const queries = JSON.parse(readFileSync(new URL('edit-queries.json', import.meta.url), 'utf8')).accepted.slice(0, 7);
  const context = page('{}');
  for (const query of queries) {
    context.zephiumTrustedEditInboundObject('JSON.stringify', '0', query);
  }
  const stringify = vm.runInContext('JSON.stringify', context);
  const agent = (marker) => `Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7${marker === '' ? '' : `; ${marker}`}) AppleWebKit/537.36`;
  const request = (marker) => ({
    context: { client: { clientName: 'WEB', clientScreen: 'WATCH', userAgent: agent(marker) } },
    playbackContext: { contentPlaybackContext: { lactMilliseconds: '-1', referer: 'https://www.youtube.com/' } },
    attestationRequest: { omitBotguardData: true },
    videoId: 'abc',
  });
  const edited = (marker) => {
    const body = request(marker);
    const before = Date.now();
    const text = stringify(body);
    assert.deepEqual(JSON.parse(text), body);
    const lact = body.playbackContext.contentPlaybackContext.lactMilliseconds;
    if (lact !== '-1') {
      assert.match(lact, /^[0-9]+$/);
      assert.ok(Number(lact) >= before && Number(lact) <= Date.now());
      body.playbackContext.contentPlaybackContext.lactMilliseconds = 'now';
    }
    return body;
  };
  const expected = (marker, change) => {
    const body = request(marker);
    change(body.context.client, body.playbackContext.contentPlaybackContext, body);
    return body;
  };
  const reload = 'https://www.youtube.com/#reloadxhr';
  assert.deepEqual(edited('channel'), expected('channel', (client, playback) => {
    client.clientScreen = 'CHANNEL';
    Object.assign(playback, { lactMilliseconds: 'now', referer: reload });
  }));
  assert.deepEqual(edited('lactmilli'), expected('lactmilli', (client, playback, body) => {
    body.params = '8AUB';
    Object.assign(playback, { lactMilliseconds: 'now', referer: reload });
  }));
  assert.deepEqual(edited('yahi'), expected('yahi', (client, playback, body) => {
    body.params = 'YAHI';
    playback.referer = reload;
  }));
  assert.deepEqual(edited('inline'), expected('inline', (client, playback) => {
    Object.assign(playback, { isInlinePlaybackNoAd: true, lactMilliseconds: 'now', referer: reload });
  }));
  assert.deepEqual(edited('eafg'), expected('eafg', (client, playback) => {
    playback.referer = reload;
  }));
  assert.deepEqual(edited(''), request(''));
  const next = request('channel');
  delete next.attestationRequest;
  stringify(next);
  assert.equal(next.context.client.clientScreen, 'WATCH');
  const twice = request('yahi');
  stringify(twice);
  stringify(twice);
  assert.equal(twice.playbackContext.contentPlaybackContext.referer, reload);
  const comment = { createCommentParams: 'x', context: { client: { userAgent: agent('channel') } } };
  stringify(comment);
  assert.equal(comment.context.client.userAgent, agent(''));
  assert.equal(stringify([1, 'a']), '[1,"a"]');
  assert.match(vm.runInContext('String(JSON.stringify)', context), /native code/);
}

// The v2 grammar: removal, filters, regular-expression keys, quantifiers and assignments.
{
  const context = page('{}');
  const edit = (query, value) => {
    const editor = context.zephiumObjectEditor(query);
    assert.notEqual(editor, undefined, query);
    editor(value);
    return value;
  };
  const store = () => ({ store: { bicycle: { price: 19 }, book: [{ price: 8, author: 'Rob' }, { price: 22, author: 'Evelyn' }, { price: 9, author: 'Herman' }] } });
  assert.deepEqual(edit('v2:$..book[?@.price<10]', store()).store.book, [{ price: 22, author: 'Evelyn' }]);
  assert.deepEqual(edit('v2:$..book[?@.price>20].price=0', store()).store.book.map((book) => book.price), [8, 0, 9]);
  assert.deepEqual(edit('v2:$..book[?@.author^="E"]', store()).store.book.length, 2);
  assert.deepEqual(edit('v2:$..book[?@.author=/R/]', store()).store.book.map((book) => book.author), ['Evelyn', 'Herman']);
  assert.deepEqual(edit('v2:$.store.bicycle{0};$..book[?@.price<10]', store()), store());
  assert.deepEqual(edit('v2:$.store.bicycle;$..book[?@.price<10]', store()).store.book.length, 1);
  assert.deepEqual(edit('v2:$../^b/..price', store()), { store: { bicycle: {}, book: [{ author: 'Rob' }, { author: 'Evelyn' }, { author: 'Herman' }] } });
  assert.deepEqual(edit('$..book[-1]', store()).store.book.length, 2);
  assert.deepEqual(edit('v2:$.store+={"open":true}', store()).store.open, true);
  assert.deepEqual(edit('v2:$.store.book[0].author=repl({"pattern":"o","replacement":"0"})', store()).store.book[0].author, 'R0b');
  assert.deepEqual(edit('v2:$.missing=1', store()), store());
  assert.equal(context.zephiumObjectEditor('v2:$.a=call([null,"alert","x"])'), undefined);
  // Every entry looked at counts against the budget: a selector over a huge
  // object gives up unedited, while an index or a name is read directly.
  const wide = Object.fromEntries(Array.from({ length: 20000 }, (_, at) => [`k${at}`, at]));
  assert.equal(context.zephiumObjectEditor('v2:$./^k1$/=0')(wide), false);
  assert.equal(wide.k1, 1);
  assert.equal(context.zephiumObjectEditor('v2:$./^k1$/=0')({ k1: 1, k2: 2 }), true);
  const long = { list: Array.from({ length: 20000 }, (_, at) => at), k: 1 };
  assert.equal(context.zephiumObjectEditor('v2:$.list[1]=0')(long), true);
  assert.equal(long.list[1], 0);
}

// zephium-player-marker: marks the client after ytcfg.set, asks once with each marker and once with none, waits for every answer, and leaves ads, started videos, captchas and Premium alone.
{
  const AGENT = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36';
  const marked = (marker) => AGENT.replace(') AppleWebKit', `; ${marker}) AppleWebKit`);
  const MARKERS = ['channel', 'oaeb', 'eafg'];
  const HOLD = { buffer_health_seconds: '0.00 s', resolution: '0x0', debug_info: 'USDAI, SABR, s:49' };
  const PLAYING = { buffer_health_seconds: '4.20 s', resolution: '1280x720', debug_info: 'USDAI, SABR, s:49' };
  // Each answer is an object of its own, as the player's are. One to a
  // request the quick fixes edited carries their tag in its tracking URL.
  const ok = (tagged) => ({ playabilityStatus: { status: 'OK' }, playbackTracking: { videostatsPlaybackUrl: { baseUrl: `https://www.youtube.com/api/stats/playback?referrer=https%3A%2F%2Fwww.youtube.com%2F${tagged ? '%23reloadxhr' : ''}` } } });
  const unplayable = (more = {}) => ({ playabilityStatus: { status: 'UNPLAYABLE', reason: "This content isn't available, try again later.", errorScreen: { playerErrorMessageRenderer: { subreason: { runs: [{ url: 'https://support.google.com/youtube/answer/3037019' }] } } }, ...more } });
  const EVENT = 'onSnackbarMessage';
  const youtube = ({ premium = 'ytInitialData.logo=PREMIUM', readyState = 'complete', prelude = '', pathname = '/watch', markers = MARKERS } = {}) => {
    const listeners = {};
    const intervals = new Map();
    let intervalId = 0;
    const notes = [];
    const every = (delay) => [...intervals.values()].find((entry) => entry.delay === delay)?.handler;
    const makePlayer = () => ({
      id: 'v1', time: 0, state: 3, loads: [], response: ok(false), stats: { ...HOLD }, events: {},
      addEventListener(type, handler) { (this.events[type] ??= []).push(handler); },
      getVideoData() { return { video_id: this.id }; },
      getPlayerState() { return this.state; },
      getCurrentTime() { return this.time; },
      getStatsForNerds() { return this.stats; },
      getPlayerResponse() { return this.response; },
      // Answered at once, and held again, unless a test says otherwise.
      loadVideoById(id, start) { this.loads.push([id, start]); this.response = ok(true); },
    });
    const page = { player: makePlayer(), captcha: null };
    class CustomEvent { constructor(type, init) { this.type = type; this.detail = init.detail; } }
    const context = {
      console, URLSearchParams, CustomEvent,
      location: { pathname, search: '' },
      document: {
        readyState,
        visibilityState: 'visible',
        addEventListener: (type, handler) => { (listeners[type] ??= []).push(handler); },
        dispatchEvent: (event) => { assert.equal(event.type, 'player-marker'); notes.push(JSON.parse(event.detail)); },
        getElementById: (id) => (id === 'movie_player' ? page.player : null),
        querySelector: () => page.captcha,
      },
      setInterval: (handler, delay) => { assert.ok(delay === 250 || delay === 50, String(delay)); intervals.set(++intervalId, { handler, delay }); return intervalId; },
      clearInterval: (id) => { intervals.delete(id); },
      clock: 0,
    };
    vm.createContext(context);
    vm.runInContext(files.map(source).join('\n'), context);
    vm.runInContext('Date.now = () => clock;', context);
    vm.runInContext(prelude, context);
    context.zephiumPlayerMarker(JSON.stringify(markers), 'buffer_health_seconds=0.00 s|resolution=0x0', 'debug_info^=SSAP, AD', '1000', premium, 'answer/3037019', 'playbackTracking.videostatsPlaybackUrl.baseUrl*=reloadxhr', EVENT, 'try again later|coba lagi nanti');
    vm.runInContext(`var ytcfg = { data_: {}, get(key) { return this.data_[key]; }, set(values) { Object.assign(this.data_, values); } };
      ytcfg.set({ INNERTUBE_CONTEXT: { client: { clientName: 'WEB', userAgent: ${JSON.stringify(AGENT)} } } });`, context);
    const agent = () => vm.runInContext('ytcfg.get("INNERTUBE_CONTEXT").client.userAgent', context);
    const at = (ms) => { context.clock = ms; every(250)?.(); };
    const fire = (type) => listeners[type]?.forEach((handler) => handler());
    // The 50 ms look for the player, and the player's hold event.
    const find = () => every(50)?.();
    const signal = () => page.player.events[EVENT]?.forEach((handler) => handler(1));
    return {
      page, context, agent, at, fire, find, signal, makePlayer, notes,
      events: () => notes.map(({ event, marker }) => `${event} ${marker}`),
      get player() { return page.player; },
      set player(value) { page.player = value; },
      watching: () => every(250) !== undefined,
      finding: () => every(50) !== undefined,
    };
  };
  // A YouTube that answers a reload after `latency`, by the marker it was
  // asked with. `stale` leaves the last answer readable meanwhile; an answer
  // of null never comes.
  const served = ({ answer, latency = 100, stale = false, first = 'held', ...options }) => {
    const site = youtube(options);
    const asked = [];
    let due;
    const { player } = site;
    if (first === 'refused') {
      Object.assign(player, { response: unplayable(), state: -1, stats: {} });
    }
    player.loadVideoById = function (id, start) {
      this.loads.push([id, start]);
      const marker = /; ([A-Za-z0-9_-]+)\) /.exec(site.agent())?.[1];
      asked.push(MARKERS.includes(marker) ? marker : 'none');
      const said = answer(asked.at(-1), id);
      due = said === null ? undefined : { at: site.context.clock + latency, said, marker: asked.at(-1) };
      Object.assign(this, { state: 3, time: 0, stats: { ...HOLD } }, stale ? {} : { response: undefined });
    };
    const run = (until, from = site.context.clock + 250) => {
      for (let ms = from; ms <= until; ms += 250) {
        if (due !== undefined && ms >= due.at) {
          const { said, marker } = due;
          due = undefined;
          if (said === 'plays') {
            Object.assign(player, { response: ok(marker !== 'none'), state: 1, time: 1, stats: PLAYING });
          } else if (said === 'holds') {
            Object.assign(player, { response: ok(marker !== 'none'), state: 3, stats: { ...HOLD } });
          } else {
            Object.assign(player, { response: said(), state: -1, stats: {} });
          }
        }
        site.at(ms);
      }
    };
    return Object.assign(site, { asked, run });
  };
  const only = (accepted, otherwise = unplayable) => (marker) => (marker === accepted ? 'plays' : otherwise);

  // Slow lines, up to a second and a half, with the refusal still readable
  // the whole time: every marker is asked with once and waited for.
  for (const latency of [100, 400, 600, 1500, 5000]) {
    for (const stale of [true, false]) {
      const slow = served({ answer: only('oaeb'), latency, stale, first: 'refused' });
      slow.run(20000);
      assert.deepEqual(slow.asked, ['channel', 'oaeb'], `${latency} ms, stale ${stale}`);
      assert.equal(slow.agent(), marked('oaeb'));
      assert.ok(!slow.watching());
      const direct = served({ answer: only('oaeb'), latency, stale, first: 'refused', markers: ['oaeb', 'eafg'] });
      direct.run(20000);
      assert.deepEqual(direct.asked, ['oaeb'], `${latency} ms, stale ${stale}`);
      assert.deepEqual(direct.events(), ['marker_rejected oaeb', 'marker_try oaeb', 'marker_ok oaeb']);
    }
  }

  // An answer that never comes is given up on after seven seconds, no sooner.
  const hung = served({ answer: (marker) => (marker === 'channel' ? null : only('oaeb')(marker)), first: 'refused' });
  hung.run(7000);
  assert.deepEqual(hung.asked, ['channel']);
  hung.run(7250);
  assert.deepEqual(hung.asked, ['channel', 'oaeb']);
  hung.run(9000);
  assert.ok(!hung.watching());
  assert.deepEqual(hung.events(), ['marker_rejected channel', 'marker_try channel', 'marker_timeout channel', 'marker_try oaeb', 'marker_ok oaeb']);
  // None ever does: it ends all the same.
  const dead = served({ answer: () => null });
  dead.run(60000);
  assert.deepEqual(dead.asked, [...MARKERS, 'none']);
  assert.ok(!dead.watching());
  assert.equal(dead.notes.at(-1).event, 'gave_up');
  assert.equal(dead.notes.at(-1).status, 'TIMEOUT');

  // The quick fixes' newest marker is asked with too.
  const newest = served({ answer: only('eafg') });
  newest.run(20000);
  assert.deepEqual(newest.asked, MARKERS);
  assert.equal(newest.agent(), marked('eafg'));

  // Every marker refused: asked once with none, its agent YouTube's own, and
  // what strips ads runs on as it did before.
  {
    const plain = served({ answer: only('none') });
    const { context } = plain;
    vm.runInContext(`zephiumJsonPrune('adPlacements playerAds adSlots');
      zephiumTrustedEditInboundObject('JSON.stringify', 0, '[?.attestationRequest][?.context.client.userAgent*="oaeb"]+={"params":"oAEBogYBLg"}');
      var hooks = [JSON.parse, JSON.stringify];`, context);
    plain.run(20000);
    assert.deepEqual(plain.asked, [...MARKERS, 'none']);
    assert.equal(plain.agent(), AGENT);
    assert.ok(!plain.watching());
    assert.deepEqual(plain.events().slice(-2), ['fallback_markerless none', 'marker_ok none']);
    assert.equal(vm.runInContext('hooks[0] === JSON.parse && hooks[1] === JSON.stringify', context), true);
    const pruned = vm.runInContext(`JSON.parse('{"adPlacements":[1],"playerAds":[1],"adSlots":[1],"videoDetails":{}}')`, context);
    assert.equal(JSON.stringify(pruned), '{"videoDetails":{}}');
    // A plain request is held a while by YouTube, which is let be.
    const patient = served({ answer: (marker) => (marker === 'none' ? 'holds' : unplayable) });
    patient.run(30000);
    assert.equal(patient.asked.length, 4);
    Object.assign(patient.player, { state: 1, time: 1, stats: PLAYING });
    patient.run(30250);
    assert.equal(patient.notes.at(-1).event, 'marker_ok');
  }

  // Refused whatever is asked, as past YouTube's hourly allowance: each once,
  // half a second apart at least, then nothing more, however often the page
  // is looked at or played again.
  for (const markers of [MARKERS, ['channel'], ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j']]) {
    for (const first of ['held', 'refused']) {
      const refused = served({ answer: () => unplayable, first, markers });
      const times = [];
      const load = refused.player.loadVideoById;
      refused.player.loadVideoById = function (...args) { times.push(refused.context.clock); load.apply(this, args); };
      refused.run(20000);
      assert.equal(refused.player.loads.length, Math.min(markers.length + 1, 5));
      assert.ok(times.every((time, i) => i === 0 || time - times[i - 1] >= 500), times.join());
      assert.equal(refused.agent(), AGENT);
      assert.equal(refused.notes.at(-1).event, 'gave_up');
      for (const type of ['play', 'visibilitychange', 'yt-navigate-finish']) {
        refused.fire(type);
        refused.run(refused.context.clock + 5000);
      }
      assert.equal(refused.player.loads.length, Math.min(markers.length + 1, 5));
    }
  }

  // A captcha, or YouTube's check that a person asks, is the person's.
  const CAPTCHAS = {
    'a captcha in the answer': (site) => { site.player.response = unplayable({ errorScreen: { playerErrorMessageRenderer: { playerCaptchaViewModel: {}, link: 'answer/3037019' } } }); },
    'a check for a person': (site) => { site.player.response = { playabilityStatus: { status: 'LOGIN_REQUIRED', reason: 'Sign in', link: 'answer/3037019' } }; },
    'a captcha on the page of a refusal': (site) => { site.player.response = unplayable(); site.page.captcha = {}; },
    'a captcha on the page of a hold': (site) => { Object.assign(site.player, { response: ok(false), state: 3, stats: { ...HOLD } }); site.page.captcha = { getClientRects: () => [1] }; },
  };
  for (const [name, show] of Object.entries(CAPTCHAS)) {
    const asked = served({ answer: () => 'plays', first: 'refused' });
    show(asked);
    asked.run(10000);
    assert.deepEqual(asked.asked, [], name);
    assert.equal(asked.notes.length, name.endsWith('hold') ? 2 : 1, name);
    assert.equal(asked.notes.at(-1).event, 'captcha_excluded', name);
    asked.fire('play');
    asked.run(20000);
    assert.deepEqual(asked.asked, [], name);
  }
  // One that is on the page but not shown stops nothing.
  const unseen = served({ answer: () => 'plays', first: 'refused' });
  unseen.page.captcha = { getClientRects: () => [] };
  unseen.run(5000);
  assert.equal(unseen.asked.length, 1);
  // One that comes in answer to a marker ends it there.
  const provoked = served({ answer: () => () => unplayable({ captchaViewModel: {} }) });
  provoked.run(20000);
  assert.deepEqual(provoked.asked, ['channel']);

  // What no request changes is asked for once, by YouTube's own page.
  for (const status of [
    { status: 'LOGIN_REQUIRED', reason: 'This video may be inappropriate for some users.' },
    { status: 'LOGIN_REQUIRED', reason: 'This is a private video.' },
    { status: 'ERROR', reason: 'This video has been removed by the uploader' },
    { status: 'UNPLAYABLE', reason: 'The uploader has not made this video available in your country' },
    { status: 'LIVE_STREAM_OFFLINE', reason: 'Premieres in 2 hours' },
  ]) {
    const kept = served({ answer: () => 'plays', first: 'refused' });
    kept.player.response = { playabilityStatus: status };
    kept.run(10000);
    assert.deepEqual(kept.asked, [], status.reason);
    assert.ok(!kept.watching());
  }
  // The rate limit's message is no such thing, with its link or without, and
  // nor is any refusal of a video YouTube has just called playable.
  for (const status of ['UNPLAYABLE', 'ERROR']) {
    const limited = served({ answer: () => 'plays', first: 'refused' });
    limited.player.response = { playabilityStatus: { status, reason: "This content isn't available, try again later." } };
    limited.run(5000);
    assert.deepEqual(limited.asked, ['channel'], status);
  }
  const translated = served({ answer: () => 'plays', first: 'refused' });
  translated.player.response = { playabilityStatus: { status: 'UNPLAYABLE', reason: 'Konten ini tidak tersedia, coba lagi nanti.' } };
  translated.run(5000);
  assert.deepEqual(translated.asked, ['channel']);
  const turned = served({ answer: only('oaeb', () => ({ playabilityStatus: { status: 'ERROR', reason: 'Konten tidak tersedia' } })) });
  turned.run(20000);
  assert.deepEqual(turned.asked, ['channel', 'oaeb']);

  // Another video takes back what was asked for the last one, whether it was
  // still waiting or given up on, and has a whole budget of its own.
  for (const left of [1500, 20000]) {
    const site = served({ answer: (marker, id) => (id === 'v1' ? (left === 1500 ? null : unplayable) : only('oaeb')(marker)) });
    site.run(left);
    const before = site.asked.length;
    assert.equal(before, left === 1500 ? 1 : 4);
    site.fire('yt-navigate-start');
    assert.equal(site.agent(), marked('channel'));
    site.run(left + 2000);
    Object.assign(site.player, { id: 'v2', state: 3, time: 0, stats: { ...HOLD }, response: ok(false) });
    site.fire('yt-navigate-finish');
    // Long past the first video's wait: nothing of it is left to run out.
    site.run(left + 20000);
    assert.deepEqual(site.player.loads.slice(before), [['v2', 0], ['v2', 0]]);
    assert.deepEqual(site.asked.slice(before), ['channel', 'oaeb']);
    assert.ok(!site.watching());
    // Counted from this video on.
    assert.ok(site.notes.at(-1).elapsed_ms < 10000);
    assert.equal(site.notes.at(-1).attempt, 2);
  }

  // A marker that was asked with but never played is not kept for the next
  // video: the one that last played is, or the first where none did.
  const untried = served({ answer: (marker) => (marker === 'channel' ? unplayable : null) });
  untried.run(3000);
  assert.deepEqual(untried.asked, ['channel', 'oaeb']);
  untried.fire('yt-navigate-start');
  assert.equal(untried.agent(), marked('channel'));
  const proven = served({ answer: (marker, id) => (id === 'v1' ? only('oaeb')(marker) : null) });
  proven.run(5000);
  assert.ok(!proven.watching());
  proven.fire('yt-navigate-start');
  Object.assign(proven.player, { id: 'v2', state: 3, time: 0, stats: { ...HOLD }, response: ok(true) });
  proven.fire('yt-navigate-finish');
  proven.run(7000);
  assert.equal(proven.agent(), marked('eafg'));
  proven.fire('yt-navigate-start');
  assert.equal(proven.agent(), marked('oaeb'));

  // The same video opened again from another page is a new visit; the page's
  // own first navigation, which no start announced, is not.
  for (const again of ['held', 'refused']) {
    const site = served({ answer: only('none') });
    site.run(20000);
    assert.deepEqual(site.asked, ['channel', 'oaeb', 'eafg', 'none']);
    site.fire('yt-navigate-start');
    site.context.location.pathname = '/';
    site.fire('yt-navigate-finish');
    site.run(22000);
    site.fire('yt-navigate-start');
    site.context.location.pathname = '/watch';
    Object.assign(site.player, again === 'held'
      ? { state: 3, time: 0, stats: { ...HOLD }, response: ok(true) }
      : { state: -1, time: 0, stats: {}, response: unplayable() });
    site.fire('yt-navigate-finish');
    site.run(40000);
    assert.equal(site.asked.at(-1), 'none', again);
    assert.ok(site.asked.length > 4 && site.asked.length <= 8, again);
    assert.equal(site.events().at(-1), 'marker_ok none', again);
  }
  const opened = served({ answer: () => unplayable });
  opened.run(20000);
  opened.context.location.search = '?v=v1';
  opened.fire('yt-navigate-finish');
  opened.run(40000);
  assert.equal(opened.asked.length, 4);

  // A navigation back to the same video does not take back the wait for a
  // reload, which is still timed, with the marker it was asked with.
  const same = served({ answer: (marker) => (marker === 'oaeb' ? 'plays' : null), first: 'refused' });
  same.context.location.search = '?v=v1&list=x';
  same.run(500);
  assert.deepEqual(same.asked, ['channel']);
  same.fire('yt-navigate-start');
  same.run(750);
  same.fire('yt-navigate-finish');
  same.run(20000);
  assert.deepEqual(same.asked, ['channel', 'oaeb']);
  assert.ok(!same.watching());
  const plain = served({ answer: (marker) => (marker === 'none' ? null : unplayable) });
  plain.context.location.search = '?v=v1';
  plain.run(5000);
  assert.equal(plain.asked.at(-1), 'none');
  plain.fire('yt-navigate-start');
  plain.fire('yt-navigate-finish');
  assert.equal(plain.agent(), AGENT);
  plain.run(20000);
  assert.equal(plain.asked.length, 4);
  assert.deepEqual(plain.events().slice(-2), ['marker_timeout none', 'gave_up none']);

  // A page left open for long still tells of each video.
  const long = served({ answer: only('oaeb') });
  for (let video = 1; video <= 30; video += 1) {
    const heard = long.notes.length;
    long.fire('yt-navigate-start');
    Object.assign(long.player, { id: `n${video}`, state: -1, time: 0, stats: {}, response: unplayable() });
    long.fire('yt-navigate-finish');
    long.run(long.context.clock + 5000);
    assert.equal(long.notes.at(-1).event, 'marker_ok', `video ${video}`);
    assert.ok(long.notes.length > heard, `video ${video}`);
  }

  // What is told of it: names and numbers from a closed set, never the page's.
  const told = served({ answer: only('oaeb', () => unplayable({ videoId: 'dQw4w9WgXcQ' })) });
  told.player.id = 'dQw4w9WgXcQ';
  told.run(20000);
  assert.deepEqual(told.notes.map(({ event }) => event), ['marker_rejected', 'marker_try', 'marker_rejected', 'marker_try', 'marker_ok']);
  for (const note of told.notes) {
    assert.deepEqual(Object.keys(note), ['event', 'marker', 'attempt', 'of', 'status', 'elapsed_ms']);
    assert.ok(['none', ...MARKERS].includes(note.marker));
    assert.ok(note.of === 4 && note.attempt <= 4 && Number.isInteger(note.elapsed_ms));
    assert.ok(!/dQw4w9WgXcQ|http|Mozilla|available/.test(JSON.stringify(note)));
  }
  // A video that starts as it is, unmarked by any answer, is not worth telling.
  const quiet = youtube();
  Object.assign(quiet.player, { state: 1, stats: PLAYING });
  quiet.at(250);
  quiet.player.time = 1;
  quiet.at(500);
  assert.ok(!quiet.watching());
  assert.deepEqual(quiet.notes, []);

  // The page's own data was inlined, so no marker reached it: its hold asks
  // with the marker in use first, and a hold of the answer moves on.
  const page = youtube();
  assert.equal(page.agent(), marked('channel'));
  assert.ok(page.watching());
  page.at(0);
  page.at(999);
  assert.deepEqual(page.player.loads, []);
  page.at(1000);
  assert.equal(page.agent(), marked('channel'));
  assert.deepEqual(page.player.loads, [['v1', 0]]);
  page.at(1250);
  page.at(2250);
  assert.equal(page.agent(), marked('oaeb'));
  assert.equal(page.player.loads.length, 2);
  Object.assign(page.player, { time: 0.5, state: 1, stats: PLAYING });
  page.at(2500);
  assert.ok(!page.watching());
  // The marker that played is kept for the page's next video, and the old
  // player is not reloaded while the next one loads.
  page.fire('yt-navigate-start');
  assert.equal(page.agent(), marked('oaeb'));
  Object.assign(page.player, { time: 0, state: 3, stats: { ...HOLD } });
  page.at(3500);
  page.at(4600);
  assert.equal(page.player.loads.length, 2);
  // Data that marker's request brought is held: it is not asked with again.
  Object.assign(page.player, { id: 'v2', response: ok(true) });
  page.fire('yt-navigate-finish');
  page.at(4750);
  page.at(5750);
  assert.equal(page.agent(), marked('eafg'));
  assert.deepEqual(page.player.loads.at(-1), ['v2', 0]);

  // Where answers take long the video may too, so its hold is given twice that.
  const distant = served({ answer: () => 'holds', latency: 1500 });
  distant.run(1250);
  assert.equal(distant.asked.length, 1);
  distant.run(2750 + 2750);
  assert.equal(distant.asked.length, 1);
  distant.run(2750 + 3250);
  assert.equal(distant.asked.length, 2);

  // A video nobody asked to play, or one in a hidden page, is never reloaded:
  // only a page in view whose player is trying to play can be held.
  for (const state of [-1, 2, 5]) {
    const idle = youtube();
    idle.player.state = state;
    for (let ms = 0; ms <= 5000; ms += 250) { idle.at(ms); }
    assert.deepEqual(idle.player.loads, [], `state ${state}`);
    assert.equal(idle.agent(), marked('channel'));
  }
  // An unstarted player whose video was asked to play is held, as when a
  // consent dialog stopped it and playback was asked for again; one whose
  // video is paused is not.
  for (const paused of [true, false]) {
    const stopped = youtube();
    stopped.player.state = -1;
    stopped.player.querySelector = (selector) => (selector === 'video' ? { paused } : null);
    for (let ms = 0; ms <= 1000; ms += 250) { stopped.at(ms); }
    assert.deepEqual(stopped.player.loads, paused ? [] : [['v1', 0]], `paused ${paused}`);
  }

  // A seek during a hold moves the time but has not started the video.
  const sought = youtube();
  sought.at(0);
  sought.player.time = 30;
  sought.at(250);
  assert.ok(sought.watching());
  sought.at(1250);
  assert.deepEqual(sought.player.loads, [['v1', 0]]);

  // Playback asked for after watching ended is watched again, from where it is.
  const late = youtube();
  late.player.state = -1;
  for (let ms = 0; ms <= 61000; ms += 1000) { late.at(ms); }
  assert.ok(!late.watching());
  Object.assign(late.player, { state: 3, time: 50 });
  late.fire('play');
  assert.ok(late.watching());
  late.at(62000);
  late.at(63000);
  assert.deepEqual(late.player.loads, [['v1', 50]]);

  // A page finishing its first navigation takes nothing back: neither the
  // answer it waits for nor the time the video was to start at.
  const finishing = served({ answer: only('channel'), latency: 2000 });
  finishing.player.time = 42;
  finishing.run(1250);
  assert.deepEqual(finishing.player.loads, [['v1', 42]]);
  finishing.fire('yt-navigate-finish');
  finishing.run(3000);
  assert.equal(finishing.asked.length, 1);

  // A navigation that never finished guards the player only for a while,
  // and not past playback asked for again.
  const abandoned = youtube();
  abandoned.fire('yt-navigate-start');
  for (const ms of [0, 1000, 5000, 9750]) { abandoned.at(ms); }
  assert.deepEqual(abandoned.player.loads, []);
  abandoned.at(10000);
  abandoned.at(11000);
  assert.deepEqual(abandoned.player.loads, [['v1', 0]]);
  const replayed = youtube();
  replayed.fire('yt-navigate-start');
  replayed.at(0);
  replayed.fire('play');
  replayed.at(250);
  replayed.at(1250);
  assert.deepEqual(replayed.player.loads, [['v1', 0]]);

  // The player's hold event ends the wait at once when its stats show the
  // hold, under the same budget as the poll.
  const announced = youtube();
  announced.find();
  assert.ok(!announced.finding());
  assert.equal(announced.player.events[EVENT].length, 1);
  announced.at(0);
  announced.signal();
  assert.deepEqual(announced.player.loads, [['v1', 0]]);
  assert.equal(announced.agent(), marked('channel'));

  // Normal stats, or a player that is not trying to play, are no hold.
  const normal = youtube();
  normal.find();
  Object.assign(normal.player, { state: 1, stats: PLAYING });
  normal.signal();
  Object.assign(normal.player, { state: 2, stats: HOLD });
  normal.signal();
  assert.deepEqual(normal.player.loads, []);
  // An unstarted player asked to play is left to the poll.
  const unstarted = youtube();
  unstarted.find();
  Object.assign(unstarted.player, { state: -1, querySelector: () => ({ paused: false }) });
  unstarted.at(0);
  unstarted.signal();
  assert.deepEqual(unstarted.player.loads, []);
  unstarted.at(1000);
  assert.deepEqual(unstarted.player.loads, [['v1', 0]]);

  // Not while a reload is unanswered, and once per video: later holds of
  // that video wait for the poll.
  const pendingReload = served({ answer: () => 'holds', latency: 400 });
  pendingReload.find();
  pendingReload.run(1250);
  assert.equal(pendingReload.asked.length, 1);
  pendingReload.signal();
  assert.equal(pendingReload.asked.length, 1);
  pendingReload.run(1750);
  pendingReload.signal();
  assert.equal(pendingReload.asked.length, 2);
  pendingReload.run(2500);
  pendingReload.signal();
  assert.equal(pendingReload.asked.length, 2);
  pendingReload.run(3750);
  assert.equal(pendingReload.asked.length, 3);

  // A recreated player gets its own listener, from the look a navigation
  // starts or from the poll.
  const recreated = youtube();
  recreated.find();
  const first = recreated.player;
  recreated.player = recreated.makePlayer();
  recreated.fire('yt-navigate-finish');
  assert.ok(recreated.finding());
  recreated.find();
  assert.equal(recreated.player.events[EVENT].length, 1);
  assert.equal(first.events[EVENT].length, 1);
  recreated.signal();
  assert.deepEqual(recreated.player.loads, [['v1', 0]]);
  const polled = youtube();
  polled.player = polled.makePlayer();
  polled.at(0);
  assert.equal(polled.player.events[EVENT].length, 1);

  // A player whose API is not ready yet is looked for again.
  const unready = youtube();
  unready.player = { ...unready.makePlayer(), getPlayerState: undefined };
  unready.find();
  assert.ok(unready.finding());
  assert.equal(unready.player.events[EVENT], undefined);
  unready.player.getPlayerState = function () { return this.state; };
  unready.find();
  assert.ok(!unready.finding());
  assert.equal(unready.player.events[EVENT].length, 1);

  // A player found after its event was raised still has the poll.
  const missed = youtube();
  missed.player = { ...missed.makePlayer(), addEventListener: undefined };
  missed.find();
  assert.ok(missed.finding());
  missed.at(0);
  missed.at(999);
  assert.deepEqual(missed.player.loads, []);
  missed.at(1000);
  assert.deepEqual(missed.player.loads, [['v1', 0]]);

  // During a navigation the event acts for the next video, never the one left.
  const navigated = youtube();
  navigated.find();
  navigated.fire('yt-navigate-start');
  navigated.signal();
  assert.deepEqual(navigated.player.loads, []);
  navigated.player.id = 'v2';
  navigated.signal();
  assert.deepEqual(navigated.player.loads, [['v2', 0]]);

  // Leaving a video and coming back gives it its budget, and the event, again.
  const revisit = served({ answer: () => unplayable });
  revisit.find();
  revisit.run(20000);
  assert.equal(revisit.asked.length, 4);
  for (const id of ['v2', 'v1']) {
    revisit.fire('yt-navigate-start');
    Object.assign(revisit.player, { id, state: 3, stats: { ...HOLD }, response: ok(false) });
    revisit.fire('yt-navigate-finish');
    revisit.signal();
  }
  assert.deepEqual(revisit.player.loads.slice(4), [['v2', 0], ['v1', 0]]);

  // A page with no video looks for no player, unless a navigation may lead
  // to one; one that ends elsewhere stops the look.
  const home = youtube({ pathname: '/' });
  home.player = null;
  assert.ok(!home.finding());
  home.fire('yt-navigate-start');
  home.find();
  assert.ok(home.finding());
  home.fire('yt-navigate-finish');
  home.find();
  assert.ok(!home.finding());
  home.fire('yt-navigate-start');
  home.context.location.pathname = '/watch';
  home.fire('yt-navigate-finish');
  home.player = home.makePlayer();
  home.find();
  assert.ok(!home.finding());
  assert.equal(home.player.events[EVENT].length, 1);

  // An event before watching began starts it.
  const beforeWatch = youtube({ readyState: 'loading' });
  beforeWatch.find();
  assert.ok(!beforeWatch.watching());
  beforeWatch.signal();
  assert.ok(beforeWatch.watching());
  assert.deepEqual(beforeWatch.player.loads, [['v1', 0]]);

  const hidden = youtube();
  hidden.context.document.visibilityState = 'hidden';
  hidden.player.response = unplayable();
  for (let ms = 0; ms <= 61000; ms += 1000) { hidden.at(ms); }
  assert.deepEqual(hidden.player.loads, []);
  assert.ok(!hidden.watching());
  // Shown after the watch window: it is watched again from then on.
  hidden.player.response = ok(false);
  hidden.context.document.visibilityState = 'visible';
  hidden.fire('visibilitychange');
  assert.ok(hidden.watching());
  hidden.at(62000);
  hidden.at(63000);
  assert.deepEqual(hidden.player.loads, [['v1', 0]]);

  // A page that has played keeps playing hidden, so its next video's refusal
  // is real and moves on without the page being shown.
  const music = youtube();
  music.at(0);
  Object.assign(music.player, { state: 1, time: 0.5, stats: PLAYING });
  music.at(250);
  assert.ok(!music.watching());
  music.context.document.visibilityState = 'hidden';
  Object.assign(music.player, { id: 'v2', time: 0, state: -1, stats: HOLD, response: unplayable() });
  music.fire('yt-navigate-finish');
  music.at(1000);
  assert.deepEqual(music.player.loads, [['v2', 0]]);
  assert.equal(music.agent(), marked('channel'));
  // So does one hidden before its first video was seen to play.
  for (const next of [{ state: -1, stats: {}, response: unplayable() }, { state: 3, stats: { ...HOLD }, response: ok(false) }]) {
    const away = youtube();
    away.context.document.visibilityState = 'hidden';
    away.at(0);
    Object.assign(away.player, { state: 1, time: 0.5, stats: PLAYING });
    away.at(250);
    assert.ok(!away.watching());
    Object.assign(away.player, { id: 'v2', time: 0, ...next });
    away.fire('yt-navigate-finish');
    away.at(1000);
    away.at(2000);
    assert.deepEqual(away.player.loads, [['v2', 0]]);
  }
  // A hidden page's next video, fetched ahead, is asked for with the marker
  // that played.
  const ahead = served({ answer: only('oaeb') });
  ahead.run(5000);
  assert.ok(!ahead.watching());
  ahead.context.document.visibilityState = 'hidden';
  Object.assign(ahead.player, { id: 'v2', time: 0, state: 3, stats: { ...HOLD }, response: ok(false) });
  ahead.fire('yt-navigate-finish');
  ahead.run(8000);
  assert.deepEqual(ahead.asked, ['channel', 'oaeb', 'oaeb']);

  // A playlist's video is reloaded through the playlist, so the player keeps
  // its list and place; a mix, which the player holds no list for, a list
  // whose place is another video, and a player that cannot reload a playlist
  // reload the video alone.
  const inList = (list, index, items, loadPlaylist) => {
    const site = youtube();
    site.player.time = 7;
    Object.assign(site.player, {
      playlists: [],
      getPlaylistId() { return list; },
      getPlaylistIndex() { return index; },
      getPlaylist() { return items; },
      loadPlaylist: loadPlaylist ?? function (options) { this.playlists.push(options); this.response = ok(true); },
    });
    site.at(0);
    site.at(1000);
    return site.player;
  };
  const playlist = inList('PL1', 1, ['v0', 'v1', 'v2']);
  assert.equal(JSON.stringify(playlist.playlists), JSON.stringify([{ list: 'PL1', index: 1, startSeconds: 7 }]));
  assert.deepEqual(playlist.loads, []);
  for (const alone of [
    inList(null, 0, null),
    inList('PL1', 1, ['v0', 'v9']),
    inList('PL1', 1, ['v0', 'v1'], () => { throw new Error('no list'); }),
  ]) {
    assert.deepEqual(alone.loads, [['v1', 7]]);
    assert.deepEqual(alone.playlists, []);
  }

  // A server-inserted ad and a started video are never reloaded.
  const ad = youtube();
  ad.player.stats = { ...HOLD, debug_info: 'SSAP, AD, s:12' };
  for (let ms = 0; ms <= 5000; ms += 250) { ad.at(ms); }
  assert.deepEqual(ad.player.loads, []);
  ad.player.time = 0.5;
  ad.at(5250);
  assert.ok(!ad.watching());
  const started = youtube();
  started.player.stats = PLAYING;
  for (let ms = 0; ms <= 3000; ms += 250) { started.at(ms); }
  assert.deepEqual(started.player.loads, []);

  // A refusal moves on at once; the video's start time is kept.
  const refused = youtube();
  Object.assign(refused.player, { stats: {}, time: 42, response: unplayable() });
  refused.at(0);
  assert.deepEqual(refused.player.loads, [['v1', 42]]);

  // Premium is never marked, even before the first sample.
  const early = youtube({ prelude: 'var ytInitialData = { logo: "PREMIUM" };' });
  assert.equal(early.agent(), AGENT);
  // A fresh context from YouTube is marked again.
  const premium = youtube();
  vm.runInContext('var ytInitialData = { logo: "PREMIUM" };', premium.context);
  premium.at(0);
  assert.equal(premium.agent(), AGENT);
  assert.ok(!premium.watching());
  const fresh = youtube({ readyState: 'loading' });
  assert.ok(!fresh.watching());
  vm.runInContext(`ytcfg.set({ INNERTUBE_CONTEXT: { client: { userAgent: ${JSON.stringify(AGENT)} } } })`, fresh.context);
  assert.equal(fresh.agent(), marked('channel'));
  fresh.fire('DOMContentLoaded');
  assert.ok(fresh.watching());

  // Names are taken once each, in order; one that could be anything else is skipped.
  const names = youtube({ markers: ["oaeb';alert(1)//", 'a b', 'x\n', '', 'x'.repeat(33), 7, null, 'lact-milli_2', 'lact-milli_2', 'oaeb'] });
  assert.equal(names.agent(), marked('lact-milli_2'));

  // Arguments it cannot read leave the page untouched.
  const context = { console, URLSearchParams, document: { addEventListener() {} }, location: { pathname: '/watch', search: '' } };
  vm.createContext(context);
  vm.runInContext(files.map(source).join('\n'), context);
  for (const args of [
    ['', 'a=b', '', '1000', 'x=y', '', 'a*=t'],
    ['channel', 'a=b', '', '1000', 'x=y', '', 'a*=t'],
    ['[]', 'a=b', '', '1000', 'x=y', '', 'a*=t'],
    ['{"0":"channel"}', 'a=b', '', '1000', 'x=y', '', 'a*=t'],
    ['["channel"]', 'nonsense', '', '1000', 'x=y', '', 'a*=t'],
    ['["channel"]', 'a=b', '', 'soon', 'x=y', '', 'a*=t'],
    ['["channel"]', 'a=b', '', '1000', 'premium', '', 'a*=t'],
    ['["channel"]', 'a=b', '', '1000', 'x=y', '', 'a=t'],
    ['["channel"]', 'a=b', '', '1000', 'x=y', ''],
    ['["channel"]', 'a=b', '', '1000', 'x=y', '', 'a*=t', 'on-hold'],
  ]) {
    context.zephiumPlayerMarker(...args);
    assert.equal(Object.getOwnPropertyDescriptor(vm.runInContext('globalThis', context), 'ytcfg'), undefined, args.join(','));
  }
}

console.log('scriptlet library: all checks passed');
