<script lang="ts">
  import * as screenshot from "../lib/screenshot.svelte";
  import ScreenshotOverlay from "./ScreenshotOverlay.svelte";
  import ScreenshotToast from "./ScreenshotToast.svelte";

  let ready = $derived(screenshot.choosing());
  let taken = $derived(screenshot.lastTaken());
</script>

{#if ready}{#key ready.token}<ScreenshotOverlay shot={ready} />{/key}{/if}
{#if taken}{#key taken.token}<ScreenshotToast
      shot={taken}
      onclose={() => screenshot.dismiss(taken.token)}
    />{/key}{/if}
