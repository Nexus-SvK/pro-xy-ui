<script lang="ts">
  import type {Controller} from "$lib/controller.svelte";
  import {backend, inTauri} from "$lib/backend";
  import {saveSettings, settings} from "$lib/settings.svelte";

  let {controller, onopenmenu}: {controller: Controller; onopenmenu?: (e: MouseEvent) => void} = $props();
  const connection = $derived(controller.connection);

  let showSettings = $state(false);
  let remoteUrl = $state(settings.remoteUrl);
  let remoteToken = $state("");

  const statusText = $derived.by(() => {
    const where = connection.url.replace(/^https?:\/\//, "");
    switch (connection.status) {
      case "connected":
        return `Connected to ${where}` + (connection.hello ? ` · ${connection.hello.plugin} ${connection.hello.version}` : "");
      case "connecting":
        return `Connecting to ${where}…`;
      case "disconnected":
        return `Disconnected from ${where}, retrying…`;
      case "refused":
        return `Refused by ${where}`;
      default:
        return "Not connected";
    }
  });

  // Which pro-xy Start would run (configured path, the bundled copy, or PATH).
  let which: string | null = $state(null);
  $effect(() => {
    if (!showSettings || !inTauri()) return;
    const path = settings.proxyPath;
    backend.whichProxy(path || null).then(
      (w) => (which = `Start runs ${w}.`),
      (e) => (which = String(e)),
    );
  });

  const confirmCreate = (path: string) => confirm(`Config file ${path} does not exist. Create the default config?`);
</script>

<header class="bar">
  <span class="status" data-status={connection.status}>
    <span class="dot" aria-hidden="true"></span>
    <span>{statusText}</span>
  </span>

  <span class="actions">
    {#if inTauri()}
      <button onclick={() => controller.start(confirmCreate)} disabled={!!controller.busy || connection.connected}>Start</button>
      <button onclick={() => controller.restart(confirmCreate)} disabled={!!controller.busy || controller.remote}>Restart</button>
    {/if}
    <button onclick={() => controller.kill()} disabled={!!controller.busy || !connection.connected}>Kill</button>
    <button class="ghost" aria-expanded={showSettings} onclick={() => (showSettings = !showSettings)}>Connection…</button>
    {#if onopenmenu}
      <button class="ghost" aria-haspopup="menu" onclick={(e) => onopenmenu(e)} title="Open the config file, the log or the response files">Open ▾</button>
    {/if}
  </span>
</header>

{#if showSettings}
  <section class="settings" aria-label="Connection settings">
    {#if inTauri()}
      <label>
        pro-xy executable
        <input
          placeholder="Empty: the bundled pro-xy, else the one on PATH"
          bind:value={settings.proxyPath}
          onchange={saveSettings}
          spellcheck="false"
        />
      </label>
      {#if which}<p class="hint">{which}</p>{/if}
      <p class="hint">
        Config: <code>{controller.summary?.path ?? "~/.pro-xyrc.json"}</code>, port {controller.summary?.port ?? 8000}{controller
          .summary?.token
          ? ", token set"
          : ""}
      </p>
    {/if}
    <form
      class="remote"
      onsubmit={(e) => {
        e.preventDefault();
        controller.connectRemote(remoteUrl, remoteToken);
      }}
    >
      <label>
        Remote proxy
        <input placeholder="http://server:8000" bind:value={remoteUrl} spellcheck="false" />
      </label>
      <label>
        Token
        <input type="password" placeholder="if the proxy requires one" bind:value={remoteToken} autocomplete="off" />
      </label>
      <button type="submit" disabled={!remoteUrl.trim()}>Connect</button>
      {#if controller.remote && inTauri()}
        <button type="button" class="ghost" onclick={() => controller.connectLocal()}>Back to local</button>
      {/if}
    </form>
    {#if inTauri()}
      <label class="check">
        <input type="checkbox" bind:checked={settings.checkUpdates} onchange={saveSettings} />
        Check GitHub for new versions of pro-xy-ui (once a day)
      </label>
    {/if}
  </section>
{/if}

{#if controller.busy}
  <p class="banner info" role="status">{controller.busy}</p>
{/if}
{#if controller.error}
  <div class="banner error" role="alert">
    <pre>{controller.error}</pre>
    <button class="ghost" onclick={() => (controller.error = null)} aria-label="Dismiss">✕</button>
  </div>
{/if}
{#if connection.problem && !connection.connected}
  <p class="banner warn">{connection.problem}</p>
{/if}
{#if connection.warning && connection.connected}
  <p class="banner warn">{connection.warning}</p>
{/if}

<style>
  .bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    padding: 0.5rem 0.75rem;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }
  .status {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .dot {
    width: 0.6rem;
    height: 0.6rem;
    border-radius: 50%;
    background: var(--muted);
    flex: none;
  }
  [data-status="connected"] .dot {
    background: var(--ok);
  }
  [data-status="connecting"] .dot,
  [data-status="disconnected"] .dot {
    background: var(--warn);
  }
  [data-status="refused"] .dot {
    background: var(--bad);
  }
  .actions {
    display: flex;
    gap: 0.4rem;
    flex: none;
  }
  .settings {
    display: grid;
    gap: 0.5rem;
    padding: 0.75rem;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }
  .settings label {
    display: grid;
    gap: 0.2rem;
    font-size: 0.85rem;
  }
  .remote {
    display: flex;
    gap: 0.5rem;
    align-items: end;
    flex-wrap: wrap;
  }
  .remote label {
    flex: 1 1 12rem;
  }
  .check {
    display: flex;
    gap: 0.35rem;
    align-items: center;
    font-size: 13px;
  }
  .hint {
    margin: 0;
    font-size: 0.8rem;
    color: var(--muted);
  }
  .banner {
    margin: 0;
    padding: 0.5rem 0.75rem;
    border-bottom: 1px solid var(--border);
    font-size: 0.9rem;
  }
  .banner pre {
    margin: 0;
    white-space: pre-wrap;
    font: inherit;
  }
  .error {
    display: flex;
    justify-content: space-between;
    gap: 1rem;
    background: var(--bad-bg);
  }
  .warn {
    background: var(--warn-bg);
  }
  .info {
    background: var(--info-bg);
  }
</style>
