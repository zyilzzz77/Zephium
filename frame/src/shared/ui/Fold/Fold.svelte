<script lang="ts">
  import type { Snippet } from "svelte";
  import type { TransitionConfig } from "svelte/transition";
  import { curve, duration, reducedMotion } from "$shared/lib/motion";

  let { children }: { children: Snippet } = $props();

  // One transition both ways, so a block turned round midway goes back from where
  // it is. It answers with a function because each way has its own pace.
  function fold(_node: Element) {
    return (way?: { direction: "in" | "out" }): TransitionConfig => {
      if (reducedMotion() || document.hidden) return { duration: 0 };
      const entering = way?.direction === "in";
      return {
        duration: duration(entering ? "base" : "fast"),
        easing: curve(entering ? "emphasized" : "exit"),
        // Cut only while it moves: at rest a focus ring or a menu may reach out.
        // Clip, unlike hidden, cannot be scrolled by a field taking the focus.
        css: (t) => `grid-template-rows: ${t}fr; overflow-y: clip`,
      };
    };
  }

  // A field focused as the block opened had no height to be scrolled to yet.
  function reveal(event: Event) {
    const focused = document.activeElement;
    if (focused && event.currentTarget instanceof Element && event.currentTarget.contains(focused))
      focused.scrollIntoView({ block: "nearest", behavior: reducedMotion() ? "auto" : "smooth" });
  }
</script>

<!--
  A block that is in the document only while it is open: `{#if open}<Fold>`.
  It unfolds and folds up where it stands, is inert as it leaves, and then
  unmounts. Space around the content belongs inside, on the content's own
  margin or padding: a parent's gap would jump when the block goes. Content
  that is opened again before it has gone is the same content.
-->
<div class="ui-fold" transition:fold onintroend={reveal}>
  <div class="content">{@render children()}</div>
</div>

<style>
  .ui-fold {
    display: grid;
    grid-template: 1fr / minmax(0, 1fr);
  }

  .content {
    min-block-size: 0;
  }
</style>
