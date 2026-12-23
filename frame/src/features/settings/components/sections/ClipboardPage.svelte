<script lang="ts">
  import { keymap } from "$domain/keymap";
  import { preferences } from "$domain/preferences";
  import { loadClipboardList } from "$features/clipboard";
  import { commands } from "$shared/ipc/bindings";
  import * as m from "$shared/i18n/messages";
  import { acceleratorKeys } from "$shared/lib/accelerator";
  import { IS_MAC } from "$shared/platform";
  import Button from "$shared/ui/Button";
  import KeyHint from "$shared/ui/KeyHint";
  import SettingsGroup from "$shared/ui/SettingsGroup";
  import SettingsRow from "$shared/ui/SettingsRow";
  import * as settings from "../../lib/settings-state.svelte";
  import PreferenceSelect from "../PreferenceSelect.svelte";
  import PreferenceSwitch from "../PreferenceSwitch.svelte";

  let enabled = $derived(preferences.value("clipboard.enabled") === "true");
  let keys = $derived.by(() => {
    const bound = keymap.all().find((entry) => entry.id === "clipboard.show")?.accelerator;
    return bound ? acceleratorKeys(bound, IS_MAC) : [];
  });

  /** What a second press will clear; the first only asks. */
  let asking = $state<"unpinned" | "all" | null>(null);
  let clearing = $state(false);
  let failed = $state(false);

  async function clear() {
    if (asking === null || clearing) return;
    clearing = true;
    failed = !(await commands.clipboardClear(asking === "all").catch(() => false));
    clearing = false;
    asking = null;
  }
</script>

<SettingsGroup title={m.clipboard_settings_group()}>
  <PreferenceSwitch id="clipboard.enabled" preference="clipboard.enabled" />
  <PreferenceSwitch
    id="clipboard.record-source"
    preference="clipboard.record-source"
    disabled={!enabled}
  />
  <PreferenceSelect id="clipboard.expire" preference="clipboard.expire" />
  <SettingsRow
    settingId="clipboard.shortcut"
    title={m.clipboard_shortcut()}
    description={m.clipboard_shortcut_help()}
  >
    <div class="shortcut">
      {#if keys.length}<KeyHint {keys} />{:else}<span class="none">{m.keymap_unbound()}</span>{/if}
      <Button
        size="compact"
        variant="secondary"
        onclick={() => settings.select("shortcuts", "keymap.clipboard.show")}
        >{m.clipboard_shortcut_change()}</Button
      >
    </div>
  </SettingsRow>
  <SettingsRow
    settingId="clipboard.clear"
    title={m.clipboard_clear()}
    description={asking === "all"
      ? m.clipboard_clear_all_confirm()
      : asking === "unpinned"
        ? m.clipboard_clear_unpinned_confirm()
        : failed
          ? m.clipboard_unavailable()
          : m.clipboard_clear_help()}
  >
    <div class="shortcut">
      {#if asking === null}
        <Button size="compact" variant="secondary" onclick={() => (asking = "unpinned")}
          >{m.clipboard_clear_unpinned()}</Button
        >
        <Button size="compact" variant="secondary" onclick={() => (asking = "all")}
          >{m.clipboard_clear_all()}</Button
        >
      {:else}
        <Button size="compact" variant="ghost" onclick={() => (asking = null)}
          >{m.action_cancel()}</Button
        >
        <Button size="compact" variant="danger" disabled={clearing} onclick={() => void clear()}
          >{m.clipboard_clear_now()}</Button
        >
      {/if}
    </div>
  </SettingsRow>
</SettingsGroup>

<section class="history" aria-labelledby="clipboard-history-title">
  <h2 id="clipboard-history-title">{m.clipboard_title()}</h2>
  {#await loadClipboardList() then { default: ClipboardList }}<ClipboardList />{/await}
</section>

<style>
  .shortcut {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .none {
    color: var(--color-muted);
    font-size: var(--text-body);
  }

  .history {
    display: grid;
    gap: 10px;
    margin-top: 24px;
  }

  h2 {
    margin: 0;
    font-size: var(--text-label);
    font-weight: 600;
  }
</style>
