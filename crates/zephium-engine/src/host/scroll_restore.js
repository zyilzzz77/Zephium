// Puts a reloaded page back where its discarded view was scrolled to. The two
// numbers replace the marked nulls; nothing of the page is read or reported.
//
// Pages grow after their load event, so the position is retried for a short
// while. The person always wins: any input of theirs, or any scrolling this
// script did not do, ends it for good.
(function () {
  "use strict";
  const left = /*__ZEPHIUM_SCROLL_X__*/ null;
  const top = /*__ZEPHIUM_SCROLL_Y__*/ null;
  if (!Number.isInteger(left) || !Number.isInteger(top)) return;
  // Input from before this ran: the person is already using the page.
  if (navigator.userActivation && navigator.userActivation.hasBeenActive) return;
  const RETRY_MS = 100;
  const GIVE_UP_MS = 3000;
  const inputs = ["wheel", "touchstart", "pointerdown", "mousedown", "keydown"];
  const options = { capture: true, passive: true };
  const started = performance.now();
  const page = () => document.scrollingElement;
  const near = (a, b) => Math.abs(a - b) <= 2;
  let timer = 0;

  function stop() {
    clearTimeout(timer);
    for (const input of inputs) removeEventListener(input, personActed, options);
  }
  function personActed(event) {
    if (event.isTrusted) stop();
  }
  function attempt() {
    const scroller = page();
    // Still at the top is the only state this script did not cause itself.
    if (!scroller || !near(scroller.scrollLeft, 0) || !near(scroller.scrollTop, 0)) {
      stop();
      return;
    }
    const last = performance.now() - started >= GIVE_UP_MS;
    const reachable =
      Math.abs(top) <= scroller.scrollHeight - scroller.clientHeight + 2 &&
      Math.abs(left) <= scroller.scrollWidth - scroller.clientWidth + 2;
    if (reachable || last) {
      // One jump: a page still too short by the end gets as close as it can.
      stop();
      scroller.scrollTo({ left, top, behavior: "instant" });
      return;
    }
    timer = setTimeout(attempt, RETRY_MS);
  }

  for (const input of inputs) addEventListener(input, personActed, options);
  attempt();
})();
