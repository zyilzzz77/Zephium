export { default as ClipboardTrayRow } from "./components/ClipboardTrayRow.svelte";
export const loadClipboardPanel = () => import("./components/ClipboardPanel.svelte");
export const loadClipboardList = () => import("./components/ClipboardList.svelte");
export * as clipboardPanel from "./lib/panel.svelte";
