<script lang="ts">
  import {onMount} from "svelte";

  import {setWindowTitle} from "$lib/backend";
  import {copyText} from "$lib/clipboard";
  import ConnectionBar from "$lib/components/ConnectionBar.svelte";
  import ContextMenu, {type MenuItem, type MenuState} from "$lib/components/ContextMenu.svelte";
  import FindBar from "$lib/components/FindBar.svelte";
  import Inspector from "$lib/components/Inspector.svelte";
  import LogsView from "$lib/components/LogsView.svelte";
  import RequestList from "$lib/components/RequestList.svelte";
  import TrafficToolbar from "$lib/components/TrafficToolbar.svelte";
  import {Controller} from "$lib/controller.svelte";
  import {saveSettings, settings} from "$lib/settings.svelte";
  import {titleFor} from "$lib/title";
  import {COLUMN_IDS, COLUMN_LABELS, DEFAULT_COLUMNS, DEFAULT_WIDTHS} from "$lib/traffic/columns";
  import {exchangeText} from "$lib/traffic/copy";
  import {applyFilter, compileFilter} from "$lib/traffic/filter";
  import {bodyText} from "$lib/traffic/http";
  import {TrafficStore, type Exchange} from "$lib/traffic/store.svelte";

  const controller = new Controller();
  const connection = controller.connection;
  const traffic = new TrafficStore({maxRows: settings.maxRows, bodyLimit: settings.bodyLimitKb * 1024});

  let selected: number | null = $state(null);
  let menu: MenuState | null = $state(null);
  let notice: string | null = $state(null);

  let findOpen = $state(false);
  let findTerm = $state("");
  let findCurrent = $state(0);
  let findCount = $state(0);
  let findMore = $state(false);
  let findBar: FindBar | undefined = $state();

  let split: HTMLDivElement | undefined = $state();
  let dragFraction: number | null = $state(null);

  const filter = $derived(compileFilter(settings.urlPattern, settings.replacedOnly));
  const shownRows = $derived(applyFilter(traffic.rows, filter));
  const columns = $derived(COLUMN_IDS.filter((id) => settings.columns[id]));
  // The inspector keeps showing a request after the row limit drops it from the list.
  let held: Exchange | undefined = $state.raw();
  const live = $derived(traffic.get(selected));
  $effect.pre(() => {
    if (live) {
      held = live;
    }
  });
  const current = $derived(live ?? (held && held.key === selected ? held : undefined));
  const dropped = $derived(!!current && !live);
  const fraction = $derived(dragFraction ?? settings.splitFraction);

  onMount(() => {
    if (import.meta.env.DEV) {
      // For performance checks in development: inject traffic from the devtools console.
      (globalThis as {__proxyUi?: unknown}).__proxyUi = {traffic};
    }
    const detach = traffic.attach(connection);
    void controller.init();
    return () => {
      detach();
      connection.disconnect();
    };
  });

  $effect(() => {
    traffic.maxRows = settings.maxRows;
  });
  $effect(() => {
    traffic.bodyLimit = settings.bodyLimitKb * 1024;
  });

  // Window title lists the active URL replaces (#12).
  $effect(() => {
    void setWindowTitle(titleFor(connection.config));
  });

  // Show the logs when the connection drops, as the legacy app did.
  $effect(() => {
    if (connection.status === "disconnected" && connection.wasConnected) {
      settings.rightView = "logs";
    }
  });

  function showView(view: "inspector" | "logs") {
    settings.rightView = view;
    saveSettings();
  }

  function flash(text: string) {
    notice = text;
    setTimeout(() => {
      if (notice === text) notice = null;
    }, 1800);
  }

  async function copy(label: string, text: string) {
    flash((await copyText(text)) ? `Copied ${label}` : `Could not copy ${label}`);
  }

  function copyItems(ex: Exchange): MenuItem[] {
    const finished = ex.res.state === "done";
    const later = "Comes with the composer and auto-responder views (Phases 4 and 5)";
    return [
      {label: "Copy URL", action: () => copy("URL", ex.url)},
      ...(ex.origUrl ? [{label: "Copy original URL", action: () => copy("original URL", ex.origUrl!)}] : []),
      {label: "Copy request & response", action: () => copy("request & response", exchangeText(ex)), disabled: !finished},
      {label: "Copy request body", action: () => copy("request body", bodyText(ex.req)), disabled: ex.req.state !== "done"},
      {label: "Copy response body", action: () => copy("response body", bodyText(ex.res)), disabled: !finished},
      "separator",
      {label: "Save as auto response", action: () => flash(later), disabled: true},
      {label: "Compose", action: () => flash(later), disabled: true},
      {label: "Replay", action: () => flash(later), disabled: true},
    ];
  }

  function headerMenu(e: MouseEvent) {
    menu = {
      x: e.clientX,
      y: e.clientY,
      items: [
        ...COLUMN_IDS.map((id) => ({
          label: COLUMN_LABELS[id],
          checked: settings.columns[id],
          // Keep at least one column.
          disabled: settings.columns[id] && columns.length === 1,
          action: () => {
            settings.columns[id] = !settings.columns[id];
            saveSettings();
          },
        })),
        "separator" as const,
        {
          label: "Reset columns",
          action: () => {
            settings.columns = {...DEFAULT_COLUMNS};
            settings.columnWidths = {...DEFAULT_WIDTHS};
            saveSettings();
          },
        },
      ],
    };
  }

  function openFind() {
    if (settings.rightView !== "inspector") {
      showView("inspector");
    }
    if (findOpen) {
      findBar?.focus();
    }
    findOpen = true;
  }

  function closeFind() {
    findOpen = false;
    findTerm = "";
  }

  function onWindowKey(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
      e.preventDefault();
      openFind();
    }
  }

  function startSplit(e: PointerEvent) {
    e.preventDefault();
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    const move = (ev: PointerEvent) => {
      if (!split) return;
      const r = split.getBoundingClientRect();
      dragFraction = Math.min(0.85, Math.max(0.15, (ev.clientX - r.left) / r.width));
    };
    const up = () => {
      target.removeEventListener("pointermove", move);
      if (dragFraction !== null) {
        settings.splitFraction = dragFraction;
        saveSettings();
      }
      dragFraction = null;
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", up, {once: true});
  }

  function splitKey(e: KeyboardEvent) {
    const step = e.key === "ArrowLeft" ? -0.02 : e.key === "ArrowRight" ? 0.02 : 0;
    if (step) {
      e.preventDefault();
      settings.splitFraction = Math.min(0.85, Math.max(0.15, settings.splitFraction + step));
      saveSettings();
    }
  }
</script>

<svelte:window onkeydown={onWindowKey} />

<div class="app">
  <ConnectionBar {controller} />

  <div class="split" bind:this={split}>
    <section class="left" style:flex-basis="{fraction * 100}%" aria-label="Traffic">
      <TrafficToolbar {traffic} {filter} shown={shownRows.length} />
      <RequestList
        rows={shownRows}
        bind:selected
        {columns}
        widths={settings.columnWidths}
        onrowmenu={(ex, e) => (menu = {x: e.clientX, y: e.clientY, items: copyItems(ex)})}
        onheadermenu={headerMenu}
        onresized={(id, w) => {
          settings.columnWidths[id] = w;
          saveSettings();
        }}
      />
    </section>

    <!-- A focusable separator is a widget (ARIA "window splitter"): arrow keys resize it. -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
    <div
      class="divider"
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize the request list"
      aria-valuenow={Math.round(fraction * 100)}
      tabindex="0"
      onpointerdown={startSplit}
      onkeydown={splitKey}
    ></div>

    <section class="right" aria-label="Details">
      <nav class="tabs" aria-label="Views">
        <button aria-pressed={settings.rightView === "inspector"} onclick={() => showView("inspector")}>Inspector</button>
        <button aria-pressed={settings.rightView === "logs"} onclick={() => showView("logs")}>Logs</button>
        <span class="spacer"></span>
        {#if notice}<span class="notice" role="status">{notice}</span>{/if}
      </nav>
      <div class="view">
        {#if settings.rightView === "inspector"}
          {#if findOpen}
            <FindBar bind:this={findBar} bind:term={findTerm} bind:current={findCurrent} count={findCount} more={findMore} onclose={closeFind} />
          {/if}
          <div class="inspector-wrap">
            <Inspector
              ex={current}
              {dropped}
              term={findOpen ? findTerm : ""}
              bind:current={findCurrent}
              bind:count={findCount}
              bind:more={findMore}
              oncontextmenu={(e) => current && (menu = {x: e.clientX, y: e.clientY, items: copyItems(current)})}
            />
          </div>
        {:else}
          <LogsView {connection} />
        {/if}
      </div>
    </section>
  </div>

  <ContextMenu bind:menu />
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
    flex: none;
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
  .split {
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .left {
    display: flex;
    flex-direction: column;
    flex-shrink: 0;
    flex-grow: 0;
    min-width: 0;
  }
  .divider {
    flex: none;
    width: 5px;
    cursor: col-resize;
    background: var(--border);
    background-clip: content-box;
    padding: 0 2px;
    margin: 0 -2px;
    z-index: 3;
    outline: none;
  }
  .divider:hover,
  .divider:focus-visible {
    background: var(--accent);
    padding: 0 1px;
  }
  .right {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .view {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .inspector-wrap {
    flex: 1;
    min-height: 0;
  }
  .spacer {
    flex: 1;
  }
  .notice {
    align-self: center;
    font-size: 12px;
    color: var(--muted);
    padding-right: 0.5rem;
  }
</style>
