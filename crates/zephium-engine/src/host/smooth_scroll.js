// Host-owned smooth wheel scrolling for page views. A mouse-wheel notch moves
// a little less than Chromium's default step on a spring, as Firefox and Zen
// do: it sets off gently, and the next notch carries on at the speed it finds.
// The person's settings replace the marked null and may change while the page
// is open. Everything uncertain stays native: trackpads, high-resolution
// wheels, horizontal and zoom gestures, snapping scrollers, and pages that
// handle the wheel themselves (they call preventDefault first).
(function () {
  'use strict';
  var key = '__zephium_smooth_scroll_v1__';
  if (Object.prototype.hasOwnProperty.call(globalThis, key)) return;

  var WHEEL_SPEED = 0.55;
  // One detent of a wheel in the legacy delta, before display scale and zoom.
  var NOTCH = 120;
  // Events closer together than this belong to one gesture.
  var GESTURE_MS = 200;
  var MAX_FRAME_MS = 33;
  var STOP_PX = 0.4;
  // A critically damped spring is halfway after 1.68 of its time constants and
  // plain easing after 0.69 of its own: this keeps that moment where the
  // setting puts it. At the default it is Zen's spring, a constant of 600.
  var SPRING = 2.4;

  var apply = Reflect.apply;
  var getOwnPropertyDescriptor = Object.getOwnPropertyDescriptor;
  var getComputedStyle = window.getComputedStyle;
  var requestFrame = window.requestAnimationFrame;
  var cancelFrame = window.cancelAnimationFrame;
  var elementProto = Element.prototype;
  var elementScrollTo = elementProto.scrollTo;
  var scrollTopGetter = getOwnPropertyDescriptor(elementProto, 'scrollTop').get;
  var scrollHeightGetter = getOwnPropertyDescriptor(elementProto, 'scrollHeight').get;
  var clientHeightGetter = getOwnPropertyDescriptor(elementProto, 'clientHeight').get;
  var scrollingElementGetter = getOwnPropertyDescriptor(Document.prototype, 'scrollingElement').get;
  var addEventListener = EventTarget.prototype.addEventListener;
  var systemReduces = window.matchMedia('(prefers-reduced-motion: reduce)');

  var enabled = true;
  var easeMs = 98;

  // `next` is { enabled, reduceMotion, intensity } with intensity 0 to 100.
  function configure(next) {
    if (!next || typeof next !== 'object') return;
    var intensity = Number(next.intensity);
    if (!(intensity >= 0 && intensity <= 100)) intensity = 85;
    easeMs = 30 + 80 * (intensity / 100);
    enabled = next.enabled === true && next.reduceMotion !== true;
    if (!enabled) stop();
    // Frames of the same site hear it now; others when they next load.
    for (var i = 0; i < window.length; i++) {
      try {
        window[i][key].configure(next);
      } catch (_) {}
    }
  }

  try {
    Object.defineProperty(globalThis, key, { value: Object.freeze({ configure: configure }) });
  } catch (_) {
    return;
  }

  function scrollingElement() {
    try {
      return apply(scrollingElementGetter, document, []) || document.documentElement;
    } catch (_) {
      return document.documentElement;
    }
  }

  function readTop(el) {
    try {
      return apply(scrollTopGetter, el, []);
    } catch (_) {
      return 0;
    }
  }

  function writeTop(el, top) {
    try {
      apply(elementScrollTo, el, [{ top: top, behavior: 'instant' }]);
    } catch (_) {
      try {
        el.scrollTop = top;
      } catch (_) {}
    }
  }

  function styleOf(el) {
    try {
      return getComputedStyle(el);
    } catch (_) {
      return null;
    }
  }

  function maxTop(el) {
    try {
      return Math.max(0, apply(scrollHeightGetter, el, []) - apply(clientHeightGetter, el, []));
    } catch (_) {
      return 0;
    }
  }

  // The document scrolls by what <html> says, or <body> when <html> says
  // nothing. Script can still move a page locked behind a dialog, so the lock
  // has to be read rather than discovered.
  function pageLocked() {
    var html = document.documentElement ? styleOf(document.documentElement) : null;
    var overflow = html ? html.overflowY : 'visible';
    if (overflow === 'visible' && document.body) {
      var body = styleOf(document.body);
      overflow = body ? body.overflowY : 'visible';
    }
    return overflow === 'hidden' || overflow === 'clip';
  }

  function elementOf(target) {
    if (!target) return null;
    if (target.nodeType === 1) return target;
    if (target.nodeType === 3) return target.parentElement;
    return null;
  }

  function parentOf(el) {
    if (el.parentElement) return el.parentElement;
    var root = el.getRootNode ? el.getRootNode() : null;
    return root && root.host ? root.host : null;
  }

  // The scrollers a notch over `start` may move, innermost first, ending where
  // the page asked for scrolling not to pass. Null leaves the notch native.
  function chainFrom(start, root) {
    var chain = [];
    var el = start;
    var guard = 0;
    while (el && el !== root && guard++ < 512) {
      var style = styleOf(el);
      var overflow = style ? style.overflowY : 'visible';
      var scrolls = overflow === 'auto' || overflow === 'scroll' || overflow === 'overlay';
      if (scrolls && maxTop(el) > 1) {
        if (snaps(style)) return null;
        chain.push(el);
      }
      // <body> gives its overflow to the page when <html> has none.
      if ((scrolls || overflow === 'hidden') && el !== document.body) {
        var past = style.overscrollBehaviorY;
        if (past === 'contain' || past === 'none') return chain;
      }
      el = parentOf(el);
    }
    if (pageLocked()) return chain;
    if (snaps(styleOf(root))) return null;
    chain.push(root);
    return chain;
  }

  function snaps(style) {
    return !!style && !!style.scrollSnapType && style.scrollSnapType !== 'none';
  }

  // The legacy delta of one detent is 120 divided by the display scale and the
  // page zoom, rounded; some versions leave it unscaled.
  function wholeNotches(legacy) {
    var size = Math.abs(legacy);
    if (!size) return false;
    if (size % NOTCH === 0) return true;
    var unit = NOTCH / (window.devicePixelRatio || 1);
    var count = Math.round(size / unit);
    return count >= 1 && Math.abs(size - count * unit) <= 1;
  }

  var lastWheel = -Infinity;
  var gestureNative = false;

  // Whether this is a whole notch of a mouse wheel. Trackpads report small
  // uneven steps; one that happens to land on a whole notch still belongs to
  // the native gesture it arrived in.
  function isNotch(event) {
    var now = event.timeStamp;
    var continued = now - lastWheel < GESTURE_MS;
    lastWheel = now;
    var whole = !event.deltaX && wholeNotches(event.wheelDeltaY || 0);
    gestureNative = !whole || (continued && gestureNative);
    return !gestureNative;
  }

  var states = new Map();
  var frame = 0;
  var lastTime = 0;
  // A display's frame length, learned from its frames, for the first of a run.
  var frameMs = 1000 / 60;

  function stop() {
    states.clear();
    if (frame) {
      cancelFrame(frame);
      frame = 0;
    }
  }

  function tick(time) {
    frame = 0;
    if (!states.size) return;
    if (systemReduces.matches) {
      stop();
      return;
    }
    if (lastTime && time > lastTime) frameMs = Math.min(MAX_FRAME_MS, time - lastTime);
    lastTime = time;
    var omega = SPRING / easeMs;
    var decay = Math.exp(-omega * frameMs);
    states.forEach(function (state, el) {
      if (Math.abs(readTop(el) - state.last) > 2) {
        // Something else moved it (scrollbar, keyboard, page or browser code).
        // Hand control back instead of fighting it.
        states.delete(el);
        return;
      }
      state.target = Math.min(maxTop(el), Math.max(0, state.target));
      // The exact position is kept here: the element rounds to whole device
      // pixels, which would swallow the last short steps. No faster than the
      // spring itself would go from here, or it would shoot past the target.
      var away = state.at - state.target;
      var most = omega * Math.abs(away);
      var pull = Math.min(most, Math.max(-most, state.speed)) + omega * away;
      state.at = state.target + (away + pull * frameMs) * decay;
      state.speed = (pull - omega * (away + pull * frameMs)) * decay;
      var done = Math.abs(state.target - state.at) <= STOP_PX;
      if (done) state.at = state.target;
      writeTop(el, state.at);
      state.last = readTop(el);
      if (done || Math.abs(state.last - state.at) > 2) states.delete(el);
    });
    if (states.size) frame = requestFrame(tick);
  }

  function onWheel(event) {
    try {
      var notch = isNotch(event);
      if (!enabled || systemReduces.matches || event.defaultPrevented) return;
      if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
      if (!notch) {
        // The native gesture takes over from any notch still easing out.
        stop();
        return;
      }
      var remaining = event.deltaY * WHEEL_SPEED;
      if (event.deltaMode === 1) remaining *= 16;
      else if (event.deltaMode === 2) remaining *= (window.innerHeight || 800) * 0.85;
      if (!isFinite(remaining) || remaining === 0) return;

      var path = event.composedPath ? event.composedPath() : null;
      var start = elementOf(path && path.length ? path[0] : event.target);
      if (!start || (start.closest && start.closest('select'))) return;
      var chain = chainFrom(start, scrollingElement());
      if (!chain) return;

      var consumed = false;
      for (var i = 0; i < chain.length && Math.abs(remaining) > 0.01; i++) {
        var el = chain[i];
        var state = states.get(el);
        var from = state ? state.target : readTop(el);
        var room = remaining > 0 ? maxTop(el) - from : from;
        if (room <= 0.5) continue;
        var step = Math.sign(remaining) * Math.min(Math.abs(remaining), room);
        if (state) state.target = from + step;
        else states.set(el, { target: from + step, at: from, last: from, speed: 0 });
        remaining -= step;
        consumed = true;
      }
      if (!consumed) return;
      event.preventDefault();
      if (!frame) {
        lastTime = 0;
        frame = requestFrame(tick);
      }
    } catch (_) {}
  }

  configure(/*__ZEPHIUM_SMOOTH_SCROLL__*/ null);

  apply(addEventListener, window, ['wheel', onWheel, { passive: false }]);
  // Any other way of acting on the page ends the easing at once.
  ['pointerdown', 'touchstart', 'keydown'].forEach(function (type) {
    apply(addEventListener, window, [type, stop, { capture: true, passive: true }]);
  });
  apply(addEventListener, document, [
    'visibilitychange',
    function () {
      if (document.hidden) stop();
    },
    true,
  ]);
})();
