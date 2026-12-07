<script lang="ts">
  // Filters and limits above the request list (#3).
  import {saveSettings, settings} from "$lib/settings.svelte";
  import type {Filter} from "$lib/traffic/filter";
  import type {TrafficStore} from "$lib/traffic/store.svelte";

  let {traffic, filter, shown}: {traffic: TrafficStore; filter: Filter; shown: number} = $props();

  const clamp = (v: number, lo: number, hi: number, fallback: number) =>
    Number.isFinite(v) ? Math.min(hi, Math.max(lo, Math.round(v))) : fallback;

  function applyLimits() {
    settings.maxRows = clamp(settings.maxRows, 10, 100_000, 1000);
    settings.bodyLimitKb = clamp(settings.bodyLimitKb, 16, 100 * 1024, 1024);
    saveSettings();
  }
</script>

<div class="toolbar">
  <label title="The list keeps this many requests; older ones are dropped.">
    Max rows
    <input type="number" min="10" max="100000" step="100" bind:value={settings.maxRows} onchange={applyLimits} class="num" />
  </label>
  <label class="pattern" title={filter.error ?? "Regular expression; shows requests whose URL (or original URL) matches."}>
    URL pattern
    <input
      bind:value={settings.urlPattern}
      oninput={saveSettings}
      class:invalid={!!filter.error}
      aria-invalid={!!filter.error}
      placeholder="regular expression"
      spellcheck="false"
    />
  </label>
  <label>
    <input type="checkbox" bind:checked={settings.replacedOnly} onchange={saveSettings} />
    Replaced only
  </label>
  <label title="Bytes kept per body. Bigger bodies show their start, with a note.">
    Body limit
    <input type="number" min="16" step="256" bind:value={settings.bodyLimitKb} onchange={applyLimits} class="num" /> KB
  </label>
  <button onclick={() => traffic.clear()}>Clear</button>
  <span class="count" title="shown / kept (received since clear)">
    {shown.toLocaleString("en")}{shown !== traffic.rows.length ? ` of ${traffic.rows.length.toLocaleString("en")}` : ""}
    {#if traffic.received > traffic.rows.length}
      <span class="muted">({traffic.received.toLocaleString("en")} received)</span>
    {/if}
  </span>
</div>

<style>
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.4rem 0.8rem;
    padding: 0.4rem 0.6rem;
    border-bottom: 1px solid var(--border);
    font-size: 13px;
  }
  label {
    display: flex;
    align-items: center;
    gap: 0.3rem;
    white-space: nowrap;
  }
  .num {
    width: 5.5rem;
  }
  .pattern {
    flex: 1;
    min-width: 12rem;
  }
  .pattern input {
    flex: 1;
    min-width: 0;
    font-family: var(--mono);
  }
  input.invalid {
    border-color: var(--bad);
    background: var(--bad-bg);
  }
  button {
    padding: 0.15rem 0.7rem;
  }
  .count {
    margin-left: auto;
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }
  .muted {
    color: var(--muted);
  }
</style>
