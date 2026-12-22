<script lang="ts">
  import type { AudioTrackView } from "$shared/ipc/bindings";
  import Button from "$shared/ui/Button";
  import Checkbox from "$shared/ui/Checkbox";
  import * as m from "$shared/i18n/messages";

  /** The songs of a playlist or album, all chosen at first. `left` holds the
   *  places of the ones taken out. */
  let {
    tracks,
    total,
    left,
    onchange,
  }: {
    tracks: readonly AudioTrackView[];
    /** Songs in the whole list, which may be more than the page had loaded. */
    total: number;
    left: ReadonlySet<number>;
    onchange: (left: ReadonlySet<number>) => void;
  } = $props();

  function toggle(at: number, chosen: boolean) {
    const others = [...left].filter((place) => place !== at);
    onchange(new Set(chosen ? others : [...others, at]));
  }
</script>

<div class="bar">
  <Button size="compact" disabled={left.size === 0} onclick={() => onchange(new Set())}
    >{m.prism_lookup_select_all()}</Button
  >
  <Button
    size="compact"
    disabled={left.size === tracks.length}
    onclick={() => onchange(new Set(tracks.keys()))}>{m.prism_lookup_select_none()}</Button
  >
</div>
<ul class="tracks" aria-label={m.prism_lookup_songs()}>
  {#each tracks as track, at (at)}
    <li>
      <Checkbox
        label={`${track.artist} - ${track.title}`}
        checked={!left.has(at)}
        onchange={(value) => toggle(at, value)}
      />
    </li>
  {/each}
</ul>
{#if total > tracks.length}
  <p class="partial" role="status">
    {m.prism_lookup_partial({ count: String(tracks.length), total: String(total) })}
  </p>
{/if}

<style>
  .bar {
    display: flex;
    gap: 6px;
  }

  .tracks {
    display: grid;
    gap: 6px;
    max-height: 200px;
    margin: 0;
    padding: 2px;
    overflow: auto;
    overflow-wrap: anywhere;
    list-style: none;
  }

  .partial {
    margin: 0;
    color: var(--color-muted);
    font-size: var(--text-caption);
  }
</style>
