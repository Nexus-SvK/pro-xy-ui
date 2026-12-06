<script lang="ts">
  import {onMount} from "svelte";

  import {setWindowTitle} from "$lib/backend";
  import ConnectionBar from "$lib/components/ConnectionBar.svelte";
  import LogsView from "$lib/components/LogsView.svelte";
  import {Controller} from "$lib/controller.svelte";
  import {titleFor} from "$lib/title";

  const controller = new Controller();
  const connection = controller.connection;

  type View = "traffic" | "logs";
  let view: View = $state("traffic");

  onMount(() => {
    void controller.init();
    return () => connection.disconnect();
  });

  // Window title lists the active URL replaces (#12).
  $effect(() => {
    void setWindowTitle(titleFor(connection.config));
  });

  // Show the logs when the connection drops, as the legacy app did.
  $effect(() => {
    if (connection.status === "disconnected" && connection.wasConnected) {
      view = "logs";
    }
  });
</script>

<div class="app">
  <ConnectionBar {controller} />

  <nav class="tabs" aria-label="Views">
    <button aria-pressed={view === "traffic"} onclick={() => (view = "traffic")}>Traffic</button>
    <button aria-pressed={view === "logs"} onclick={() => (view = "logs")}>Logs</button>
  </nav>

  <main>
    {#if view === "traffic"}
      <div class="placeholder">
        <p>The traffic view comes in Phase 3 (issues #3–#6).</p>
        {#if connection.connected}
          <p>Connected: the proxy is sending traffic to this window.</p>
        {/if}
      </div>
    {:else}
      <LogsView {connection} />
    {/if}
  </main>
</div>

<style>
  :global(:root) {
    --bg: #ffffff;
    --panel: #f6f7f9;
    --border: #d9dde3;
    --text: #1d232b;
    --muted: #6b7380;
    --ok: #1f9d55;
    --warn: #d69e2e;
    --bad: #d64545;
    --bad-bg: #fde8e8;
    --warn-bg: #fdf3dc;
    --info-bg: #e6f0fb;
    --accent: #2b6cb0;
    --mono: ui-monospace, "SFMono-Regular", "DejaVu Sans Mono", monospace;
    color-scheme: light dark;
  }
  @media (prefers-color-scheme: dark) {
    :global(:root) {
      --bg: #16191d;
      --panel: #1e2227;
      --border: #333a42;
      --text: #e4e7eb;
      --muted: #8b939e;
      --bad-bg: #4a1f1f;
      --warn-bg: #43361a;
      --info-bg: #1b2f45;
      --accent: #63a4ff;
    }
  }
  :global(html, body) {
    height: 100%;
    margin: 0;
    background: var(--bg);
    color: var(--text);
    font: 14px/1.4 system-ui, sans-serif;
  }
  :global(button) {
    font: inherit;
    padding: 0.3rem 0.8rem;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg);
    color: var(--text);
    cursor: pointer;
  }
  :global(button:disabled) {
    opacity: 0.5;
    cursor: default;
  }
  :global(button.ghost) {
    background: transparent;
  }
  :global(input) {
    font: inherit;
    padding: 0.25rem 0.4rem;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg);
    color: var(--text);
  }
  :global(code) {
    font-family: var(--mono);
  }
  .app {
    display: flex;
    flex-direction: column;
    height: 100vh;
  }
  .tabs {
    display: flex;
    gap: 0.25rem;
    padding: 0.4rem 0.75rem 0;
    border-bottom: 1px solid var(--border);
  }
  .tabs button {
    border-bottom: none;
    border-radius: 4px 4px 0 0;
  }
  .tabs button[aria-pressed="true"] {
    background: var(--panel);
    font-weight: 600;
  }
  main {
    flex: 1;
    min-height: 0;
  }
  .placeholder {
    padding: 2rem;
    color: var(--muted);
  }
</style>
