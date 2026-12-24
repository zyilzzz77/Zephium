<script lang="ts">
  import { tabs } from "$domain/tabs";
  import LinkPeek from "../components/LinkPeek.svelte";

  /** As the shell mounts it: told of the tab in front. */
  let { onfail }: { onfail: () => void } = $props();
</script>

<LinkPeek front={tabs.shownActiveId()} {onfail} />
