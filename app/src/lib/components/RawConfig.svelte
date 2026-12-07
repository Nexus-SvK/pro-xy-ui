<script lang="ts">
  // The whole config as JSON, with a diff to confirm before saving, and the plugins check (#10).
  import {backend, inTauri} from "$lib/backend";
  import {changesBetween, diffConfigs, foldDiff, formatConfig, parseConfig, type ConfigChanges} from "$lib/config/raw";
  import type {ConfigSaver} from "$lib/config/saver.svelte";
  import {RECOMMENDED_PLUGINS, pluginsMatch} from "$lib/config/sections";
  import type {ProxyConfig} from "$lib/protocol";
  import {saveSettings, settings} from "$lib/settings.svelte";
  import Modal from "./Modal.svelte";

  let {
    config,
    saver,
    canRestart,
    onsaved,
  }: {
    config: ProxyConfig | null;
    saver: ConfigSaver;
    /** The app started this pro-xy and can restart it. */
    canRestart: boolean;
    /** After a save; `restart` when the user asked to restart pro-xy (plugins changed). */
    onsaved: (changes: ConfigChanges, restart: boolean) => void;
  } = $props();

  let text = $state("");
  /** The config text the editor started from; edits are compared with it. */
  let base = $state("");
  let confirming: {next: ProxyConfig; changes: ConfigChanges} | null = $state(null);
  let restartAfter = $state(true);
  let showPlugins = $state(false);
  let notice: string | null = $state(null);

  const latest = $derived(config ? formatConfig($state.snapshot(config)) : "");
  const dirty = $derived(text !== base);
  /** The config changed in pro-xy (another window, a list view, the file) while editing. */
  const outside = $derived(dirty && latest !== base);
  const parsed = $derived(parseConfig(text));
  const pluginsOff = $derived(
    !!config && !pluginsMatch(config) && settings.keptPlugins !== JSON.stringify(config.plugins ?? null),
  );

  // Follow pro-xy's config while there are no edits.
  $effect(() => {
    if (latest && !dirty) {
      text = latest;
      base = latest;
    }
  });

  function flash(message: string) {
    notice = message;
    setTimeout(() => notice === message && (notice = null), 2500);
  }

  function reset() {
    text = latest;
    base = latest;
  }

  function trySave() {
    if (!config) return;
    if (!parsed.ok) {
      flash("Fix the JSON first.");
      return;
    }
    const current = $state.snapshot(config) as ProxyConfig;
    const changes = changesBetween(current, parsed.config);
    if (!changes.any) {
      flash("No changes to save.");
      reset();
      return;
    }
    restartAfter = true;
    confirming = {next: parsed.config, changes};
  }

  function save() {
    if (!confirming) return;
    const {next, changes} = confirming;
    confirming = null;
    if (saver.send(next)) {
      // Take pro-xy's echo as the new base once it arrives.
      base = formatConfig(next);
      text = base;
      onsaved(changes, changes.plugins && restartAfter && canRestart);
    }
  }

  async function loadDefault() {
    try {
      text = formatConfig(await backend.defaultConfig());
    } catch (e) {
      flash(String(e));
    }
  }

  function onKey(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
      e.preventDefault();
      trySave();
    } else if (e.key === "Tab" && !e.shiftKey && !e.ctrlKey && !e.altKey) {
      // Indent instead of leaving the editor (Ctrl+Tab or Esc then Tab leaves it).
      e.preventDefault();
      const area = e.currentTarget as HTMLTextAreaElement;
      area.setRangeText("  ", area.selectionStart, area.selectionEnd, "end");
      text = area.value;
    }
  }

  function usePlugins(recommended: boolean) {
    showPlugins = false;
    if (!config) return;
    if (!recommended) {
      settings.keptPlugins = JSON.stringify(config.plugins ?? null);
      saveSettings();
      return;
    }
    const current = $state.snapshot(config) as ProxyConfig;
    const next = {...current, plugins: [...RECOMMENDED_PLUGINS]};
    if (saver.send(next)) {
      onsaved(changesBetween(current, next), canRestart);
    }
  }
</script>

<div class="raw">
  {#if !config}
    <p class="note">Connect to pro-xy to see its configuration.</p>
  {:else}
    {#if pluginsOff}
      <p class="banner warn">
        The plugins in this config differ from the recommended list, so some features may not work.
        <button class="ghost link" onclick={() => (showPlugins = true)}>Compare…</button>
      </p>
    {/if}
    {#if outside}
      <p class="banner warn" role="alert">
        The config changed outside this editor. <button class="ghost link" onclick={reset}>Load it</button> (drops your edits), or save to
        overwrite it.
      </p>
    {/if}
    {#if saver.error}<p class="banner bad" role="alert">{saver.error}</p>{/if}

    <textarea
      bind:value={text}
      onkeydown={onKey}
      spellcheck="false"
      autocomplete="off"
      aria-label="pro-xy config (JSON)"
      aria-invalid={!parsed.ok}
    ></textarea>

    <div class="bar">
      <button class="primary" onclick={trySave} disabled={!dirty || !parsed.ok || !saver.connected} title="Ctrl+S">Save…</button>
      <button onclick={reset} disabled={!dirty}>Reset</button>
      <button onclick={() => parsed.ok && (text = formatConfig(parsed.config))} disabled={!parsed.ok}>Format</button>
      <button onclick={loadDefault} disabled={!inTauri()} title={inTauri() ? "Replace the text with the default config (not saved until you save)" : "Needs the desktop app"}>Load default</button>
      <span class="status" role="status">
        {#if !parsed.ok}<span class="err">{parsed.error}</span>
        {:else if notice}{notice}
        {:else if saver.pending}Saving…
        {:else if dirty}Unsaved changes{/if}
      </span>
    </div>
  {/if}
</div>

{#if confirming}
  <Modal title="Save these changes?" wide onclose={() => (confirming = null)}>
    {#if confirming.changes.plugins}
      <p class="banner warn">
        Plugins changed. pro-xy loads plugins only when it starts.
        {#if canRestart}
          <label><input type="checkbox" bind:checked={restartAfter} /> Restart pro-xy after saving</label>
        {:else}
          Restart it after saving.
        {/if}
      </p>
    {/if}
    {#if confirming.changes.port}
      <p class="banner info">The port changed: pro-xy moves to the new port, and the app reconnects there.</p>
    {/if}
    <pre class="diff">{#each foldDiff(diffConfigs($state.snapshot(config), confirming.next)) as line, i (i)}{#if line.kind === "fold"}<span class="fold">⋯ {line.count} unchanged {line.count === 1 ? "line" : "lines"}</span>{"\n"}{:else}<span class={line.kind}>{line.kind === "added" ? "+ " : line.kind === "removed" ? "− " : "  "}{line.text}</span>{"\n"}{/if}{/each}</pre>
    {#snippet actions()}
      <button class="ghost" onclick={() => (confirming = null)}>Cancel</button>
      <button class="primary" onclick={save}>Save</button>
    {/snippet}
  </Modal>
{/if}

{#if showPlugins && config}
  <Modal title="Plugins" onclose={() => (showPlugins = false)}>
    <p>
      pro-xy-ui expects these plugins, in this order: <code>pro-xy-ws-api</code> after URL replace (so the list shows replaced URLs)
      and before delay and auto responder. A different list may come from an older version.
    </p>
    <div class="cols">
      <div>
        <h3>Recommended</h3>
        <ol>{#each RECOMMENDED_PLUGINS as p (p)}<li class:missing={!config.plugins?.includes(p)}>{p}</li>{/each}</ol>
      </div>
      <div>
        <h3>In your config</h3>
        <ol>{#each config.plugins ?? [] as p, i (i)}<li class:extra={!RECOMMENDED_PLUGINS.includes(p)}>{p}</li>{/each}</ol>
      </div>
    </div>
    {#snippet actions()}
      <button class="ghost" onclick={() => usePlugins(false)}>Keep mine</button>
      <button class="primary" onclick={() => usePlugins(true)}>Use recommended{canRestart ? " and restart pro-xy" : ""}</button>
    {/snippet}
  </Modal>
{/if}

<style>
  .raw {
    height: 100%;
    display: flex;
    flex-direction: column;
    padding: 0.5rem 0.75rem;
    box-sizing: border-box;
    gap: 0.5rem;
  }
  textarea {
    flex: 1;
    min-height: 0;
    width: 100%;
    box-sizing: border-box;
    font: 12.5px/1.45 var(--mono);
    padding: 0.5rem;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--panel);
    color: var(--text);
    resize: none;
    tab-size: 2;
  }
  textarea[aria-invalid="true"] {
    border-color: var(--bad);
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    flex-wrap: wrap;
  }
  .status {
    color: var(--muted);
    font-size: 12.5px;
  }
  .err {
    color: var(--bad);
  }
  .banner {
    margin: 0;
    padding: 0.35rem 0.6rem;
    border-radius: 4px;
    font-size: 13px;
  }
  .warn {
    background: var(--warn-bg);
  }
  .bad {
    background: var(--bad-bg);
  }
  .info {
    background: var(--info-bg);
  }
  .note {
    color: var(--muted);
  }
  .link {
    border: none;
    padding: 0;
    color: var(--accent);
    text-decoration: underline;
  }
  .diff {
    margin: 0.5rem 0 0;
    padding: 0.5rem;
    max-height: 55vh;
    overflow: auto;
    font: 12px/1.45 var(--mono);
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 4px;
  }
  .added {
    color: var(--ok);
    background: color-mix(in srgb, var(--ok) 12%, transparent);
  }
  .removed {
    color: var(--bad);
    background: color-mix(in srgb, var(--bad) 12%, transparent);
  }
  .fold {
    color: var(--muted);
    font-style: italic;
  }
  .cols {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 1rem;
    font-family: var(--mono);
    font-size: 12.5px;
  }
  h3 {
    margin: 0 0 0.3rem;
    font: 600 13px system-ui, sans-serif;
  }
  ol {
    margin: 0;
    padding-left: 1.4rem;
  }
  .missing {
    color: var(--bad);
  }
  .extra {
    color: var(--warn);
  }
</style>
