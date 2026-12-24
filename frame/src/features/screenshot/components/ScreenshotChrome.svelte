<script lang="ts">
  import { onMount } from "svelte";
  import { events } from "$shared/ipc/native-events";
  import * as screenshot from "../lib/screenshot.svelte";
  import ScreenshotOverlay from "./ScreenshotOverlay.svelte";
  import ScreenshotToast from "./ScreenshotToast.svelte";

  onMount(() => {
    const listening = events.screenshotTaken.listen(({ payload }) => screenshot.announce(payload));
    return () => void listening.then((stop) => stop());
  });

  let ready = $derived(screenshot.choosing());
  let taken = $derived(screenshot.lastTaken());
</script>

{#if ready}{#key ready.token}<ScreenshotOverlay shot={ready} />{/key}{/if}
{#if taken}{#key taken.token}<ScreenshotToast
      shot={taken}
      onclose={() => screenshot.dismiss(taken.token)}
    />{/key}{/if}
