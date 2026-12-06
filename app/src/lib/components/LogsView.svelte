<script lang="ts">
  import {backend, inTauri} from "$lib/backend";
  import type {Connection} from "$lib/connection.svelte";
  import {saveSettings, settings} from "$lib/settings.svelte";

  let {connection}: {connection: Connection} = $props();

  let lines: string[] | null = $state(null);
  let logPath = $state("");
  let readError: string | null = $state(null);
  let logBox: HTMLPreElement | undefined = $state();

  async function refresh() {
    if (!inTauri()) {
      return;
    }
    try {
      const tail = await backend.readLog(settings.logLines);
      lines = tail.lines;
      logPath = tail.path;
      readError = null;
    } catch (e) {
      readError = String(e);
    }
  }

  // Re-read on an interval; restarts when the interval or line count changes.
  $effect(() => {
    const seconds = Math.max(1, settings.logIntervalSeconds);
    void settings.logLines;
    void refresh();
    const timer = setInterval(refresh, seconds * 1000);
    return () => clearInterval(timer);
  });

  // Keep the newest lines in view.
  $effect(() => {
    void lines;
    if (logBox) {
      logBox.scrollTop = logBox.scrollHeight;
    }
  });

  const time = (d: Date) => d.toLocaleTimeString();
</script>

<div class="logs">
  <section class="pane">
    <header>
      <h2>pro-xy log</h2>
      {#if inTauri()}
        <label>
          Lines <input type="number" min="10" max="10000" step="10" bind:value={settings.logLines} onchange={saveSettings} />
        </label>
        <label>
          Every <input type="number" min="1" max="60" bind:value={settings.logIntervalSeconds} onchange={saveSettings} /> s
        </label>
        <button class="ghost" onclick={refresh}>Refresh</button>
      {/if}
    </header>
    {#if !inTauri()}
      <p class="empty">The pro-xy log is read by the desktop app.</p>
    {:else if readError}
      <p class="empty">{readError}</p>
    {:else if lines === null}
      <p class="empty">No logs{logPath ? ` (${logPath} does not exist yet)` : ""}</p>
    {:else}
      <pre bind:this={logBox} title={logPath}>{lines.join("\n")}</pre>
    {/if}
  </section>

  <section class="pane narrow">
    <header><h2>Connection</h2></header>
    <ol class="events">
      {#each connection.log as entry, i (i)}
        <li><time>{time(entry.time)}</time> {entry.text}</li>
      {/each}
    </ol>
  </section>
</div>

<style>
  .logs {
    display: grid;
    grid-template-columns: 2fr 1fr;
    gap: 1px;
    height: 100%;
    background: var(--border);
  }
  .pane {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg);
  }
  header {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    padding: 0.4rem 0.75rem;
    border-bottom: 1px solid var(--border);
    font-size: 0.85rem;
  }
  h2 {
    margin: 0 auto 0 0;
    font-size: 0.9rem;
  }
  input[type="number"] {
    width: 5rem;
  }
  pre,
  .events {
    flex: 1;
    margin: 0;
    padding: 0.5rem 0.75rem;
    overflow: auto;
    font: 0.8rem/1.4 var(--mono);
    white-space: pre-wrap;
    word-break: break-all;
  }
  .events {
    list-style: none;
  }
  time {
    color: var(--muted);
  }
  .empty {
    padding: 1rem;
    color: var(--muted);
  }
  @media (max-width: 800px) {
    .logs {
      grid-template-columns: 1fr;
      grid-template-rows: 2fr 1fr;
    }
  }
</style>
