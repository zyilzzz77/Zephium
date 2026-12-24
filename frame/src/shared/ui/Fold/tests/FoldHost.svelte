<script lang="ts">
  import { tick } from "svelte";
  import Fold from "../Fold.svelte";

  let { bottom = false }: { bottom?: boolean } = $props();
  let open = $state(false);
  let host = $state<HTMLElement>();

  async function show() {
    open = true;
    await tick();
    host?.querySelector("input")?.focus();
  }
</script>

<div class="scroller" bind:this={host}>
  {#if bottom}<div class="before"></div>{/if}
  <button type="button" onclick={() => void show()}>Open</button>
  <button type="button" onclick={() => (open = false)}>Close</button>
  {#if open}<Fold><div class="block"><input aria-label="Token" /></div></Fold>{/if}
  <p data-testid="after">After</p>
</div>

<style>
  .scroller {
    block-size: 300px;
    overflow: auto;
  }

  .before {
    block-size: 400px;
  }

  .block {
    display: grid;
    align-items: end;
    block-size: 160px;
    margin-block: 20px;
  }
</style>
