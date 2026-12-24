<script lang="ts">
  import * as m from "$shared/i18n/messages";
  import { preferences } from "$domain/preferences";
  import Button from "$shared/ui/Button";
  import SettingsGroup from "$shared/ui/SettingsGroup";
  import PreferenceRow from "./PreferenceRow.svelte";
  import PreferenceSelect from "./PreferenceSelect.svelte";
  import PreferenceSwitch from "./PreferenceSwitch.svelte";

  let mode = $derived(preferences.value("peek.trigger"));
  let automatic = $derived(mode === "smart" || mode === "external");
</script>

<SettingsGroup title={m.peek_title()}
  ><PreferenceSelect id="peek.trigger" preference="peek.trigger" /><PreferenceSwitch
    id="peek.skip-search"
    preference="peek.skip-search"
    disabled={mode !== "external"}
  /><PreferenceSwitch
    id="peek.messages"
    preference="peek.messages"
    disabled={!automatic}
  /><PreferenceSwitch
    id="peek.logins"
    preference="peek.logins"
    disabled={!automatic}
  /><PreferenceSwitch
    id="peek.external"
    preference="peek.external"
    disabled={!automatic}
  /><PreferenceSwitch id="peek.remember" preference="peek.remember" /><PreferenceRow
    id="peek.frame"
    preference="peek.frame"
    ><Button
      disabled={preferences.saving() || preferences.value("peek.frame") === ""}
      onclick={() => void preferences.set("peek.frame", "")}>{m.peek_reset_action()}</Button
    ></PreferenceRow
  ></SettingsGroup
>
