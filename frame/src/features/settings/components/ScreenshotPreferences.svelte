<script lang="ts">
  import { keymap } from "$domain/keymap";
  import { displayDirectory } from "$domain/downloads";
  import { tabs } from "$domain/tabs";
  import { commands } from "$shared/ipc/bindings";
  import * as m from "$shared/i18n/messages";
  import { acceleratorKeys } from "$shared/lib/accelerator";
  import { IS_MAC } from "$shared/platform";
  import Button from "$shared/ui/Button";
  import KeyHint from "$shared/ui/KeyHint";
  import SettingsGroup from "$shared/ui/SettingsGroup";
  import SettingsRow from "$shared/ui/SettingsRow";
  import * as settings from "../lib/settings-state.svelte";
  import PreferenceSwitch from "./PreferenceSwitch.svelte";

  let keys = $derived.by(() => {
    const bound = keymap.all().find((entry) => entry.id === "screenshot.show")?.accelerator;
    return bound ? acceleratorKeys(bound, IS_MAC) : [];
  });

  let folder = $state<string | null>(null);
  let choosing = $state(false);
  // The usual folder is inside the downloads folder of the Space shown.
  $effect(() => {
    void tabs.activeSpaceId();
    let live = true;
    void commands
      .screenshotFolder()
      .catch(() => null)
      .then((found) => {
        if (live) folder = found;
      });
    return () => {
      live = false;
    };
  });

  async function choose(usual: boolean) {
    if (choosing) return;
    choosing = true;
    folder = (await commands.screenshotChooseFolder(usual).catch(() => null)) ?? folder;
    choosing = false;
  }
</script>

<SettingsGroup title={m.screenshot_settings_group()}>
  <PreferenceSwitch id="screenshot.auto-save" preference="screenshot.auto-save" />
  <PreferenceSwitch id="screenshot.auto-copy" preference="screenshot.auto-copy" />
  <PreferenceSwitch id="screenshot.windows" preference="screenshot.windows" />
  <SettingsRow
    settingId="screenshot.folder"
    title={m.screenshot_folder()}
    description={folder ? displayDirectory(folder) : m.screenshot_folder_help()}
  >
    <div class="controls">
      <Button size="compact" variant="ghost" disabled={choosing} onclick={() => void choose(true)}
        >{m.screenshot_folder_default()}</Button
      >
      <Button disabled={choosing} onclick={() => void choose(false)}
        >{m.settings_choose_folder()}</Button
      >
    </div>
  </SettingsRow>
  <SettingsRow
    settingId="screenshot.shortcut"
    title={m.screenshot_shortcut()}
    description={m.screenshot_shortcut_help()}
  >
    <div class="controls">
      {#if keys.length}<KeyHint {keys} />{:else}<span class="none">{m.keymap_unbound()}</span>{/if}
      <Button
        size="compact"
        variant="secondary"
        onclick={() => settings.select("shortcuts", "keymap.screenshot.show")}
        >{m.clipboard_shortcut_change()}</Button
      >
    </div>
  </SettingsRow>
</SettingsGroup>

<style>
  .controls {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .none {
    color: var(--color-muted);
    font-size: var(--text-body);
  }
</style>
