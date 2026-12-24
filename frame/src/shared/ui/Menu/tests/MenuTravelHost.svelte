<script lang="ts">
  import Menu, { type MenuEntry } from "../Menu.svelte";
  let {
    side,
    low = false,
    entries = [{ kind: "item", id: "one", label: "One" }],
  }: {
    side: "top" | "bottom" | "left" | "right";
    /** At the window's foot, where nothing fits below. */
    low?: boolean;
    entries?: MenuEntry[];
  } = $props();
</script>

<div class="stage" class:low>
  <Menu label="Actions" {side} {entries} onselect={() => {}}>
    {#snippet trigger()}Actions{/snippet}
  </Menu>
</div>

<style>
  .stage {
    position: fixed;
    inset-block-start: 280px;
    inset-inline-start: 360px;
  }

  .low {
    inset-block: auto 0;
  }
</style>
