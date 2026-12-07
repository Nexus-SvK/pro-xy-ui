<script lang="ts">
  import {onMount} from "svelte";

  import {backend, inTauri, openUrl, setWindowTitle} from "$lib/backend";
  import {cannotReplay, composerText, replayRequest} from "$lib/compose/request";
  import {autoResponseFor, cannotSave} from "$lib/config/autoResponse";
  import {CHECK_EVERY_MS, checkForUpdate, type Release} from "$lib/update";
  import {AUTO_RESPONDER_LIST, DELAY_LIST, URL_REPLACE_LIST} from "$lib/config/forms";
  import type {ConfigChanges} from "$lib/config/raw";
  import {ConfigSaver} from "$lib/config/saver.svelte";
  import {AUTO_RESPONDER, addItem, readSection, setSectionDisabled} from "$lib/config/sections";
  import {copyText} from "$lib/clipboard";
  import ConnectionBar from "$lib/components/ConnectionBar.svelte";
  import ContextMenu, {type MenuItem, type MenuState} from "$lib/components/ContextMenu.svelte";
  import FindBar from "$lib/components/FindBar.svelte";
  import Inspector from "$lib/components/Inspector.svelte";
  import Composer from "$lib/components/Composer.svelte";
  import ConfigList from "$lib/components/ConfigList.svelte";
  import LogsView from "$lib/components/LogsView.svelte";
  import RawConfig from "$lib/components/RawConfig.svelte";
  import RequestList from "$lib/components/RequestList.svelte";
  import TrafficToolbar from "$lib/components/TrafficToolbar.svelte";
  import {Controller} from "$lib/controller.svelte";
  import {saveSettings, settings, type RightView} from "$lib/settings.svelte";
  import {titleFor} from "$lib/title";
  import {COLUMN_IDS, COLUMN_LABELS, DEFAULT_COLUMNS, DEFAULT_WIDTHS} from "$lib/traffic/columns";
  import {exchangeText} from "$lib/traffic/copy";
  import {applyFilter, compileFilter} from "$lib/traffic/filter";
  import {bodyText} from "$lib/traffic/http";
  import {TrafficStore, type Exchange} from "$lib/traffic/store.svelte";

  const controller = new Controller();
  const connection = controller.connection;
  const traffic = new TrafficStore({maxRows: settings.maxRows, bodyLimit: settings.bodyLimitKb * 1024});
  const saver = new ConfigSaver(connection);

  const VIEWS: {id: RightView; label: string}[] = [
    {id: "inspector", label: "Inspector"},
    {id: "composer", label: "Composer"},
    {id: "urlReplace", label: "URL replace"},
    {id: "autoResponder", label: "Auto responder"},
    {id: "delay", label: "Delay"},
    {id: "config", label: "Config"},
    {id: "logs", label: "Logs"},
  ];

  let selected: number | null = $state(null);
  let menu: MenuState | null = $state(null);
  let update: Release | null = $state(null);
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
    void checkUpdates();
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

  $effect(() => {
    saver.received(connection.configCount);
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

  function showView(view: RightView) {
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
    const why = cannotSave(ex);
    const noReplay = cannotReplay(ex);
    return [
      {label: "Copy URL", action: () => copy("URL", ex.url)},
      ...(ex.origUrl ? [{label: "Copy original URL", action: () => copy("original URL", ex.origUrl!)}] : []),
      {label: "Copy request & response", action: () => copy("request & response", exchangeText(ex)), disabled: !finished},
      {label: "Copy request body", action: () => copy("request body", bodyText(ex.req)), disabled: ex.req.state !== "done"},
      {label: "Copy response body", action: () => copy("response body", bodyText(ex.res)), disabled: !finished},
      "separator",
      {
        label: why ? `Save as auto response (${why.replace(/\.$/, "").toLowerCase()})` : "Save as auto response",
        action: () => void saveAutoResponse(ex),
        disabled: !!why || !inTauri() || !saver.connected,
      },
      {label: "Compose", action: () => compose(ex), disabled: ex.req.state !== "done"},
      {
        label: noReplay ? `Replay (${noReplay.replace(/\.$/, "").toLowerCase()})` : "Replay",
        action: () => void replay(ex),
        disabled: !!noReplay || !inTauri() || !connection.connected,
      },
    ];
  }

  function compose(ex: Exchange) {
    settings.composerText = composerText(ex);
    saveSettings();
    showView("composer");
  }

  /** Sends the captured request again through pro-xy; it shows up as a new row. */
  async function replay(ex: Exchange) {
    const proxy = controller.proxyUrl();
    if (!proxy) return;
    try {
      const answer = await backend.sendRequest(replayRequest(ex), proxy, settings.bodyLimitKb * 1024);
      flash(`Replayed: ${answer.status} in ${answer.millis} ms`);
    } catch (e) {
      flash(`Replay failed: ${e instanceof Error ? e.message : e}`);
    }
  }

  function openMenu(e: MouseEvent) {
    const open = (what: "config" | "log" | "autoRespond") => () => backend.openInSystem(what).catch((err) => flash(String(err)));
    const desktop = inTauri();
    showMenu(e, [
      {label: "Config file (in the system editor)", action: open("config"), disabled: !desktop},
      {label: "Log file (in the system editor)", action: open("log"), disabled: !desktop},
      {label: "Auto-response files folder", action: open("autoRespond"), disabled: !desktop},
    ]);
  }

  /** Once a day, if enabled: is there a newer release on GitHub? (#14) */
  async function checkUpdates() {
    if (!inTauri() || !settings.checkUpdates || Date.now() - settings.lastUpdateCheck < CHECK_EVERY_MS) {
      return;
    }
    try {
      const found = await checkForUpdate(await backend.appVersion());
      settings.lastUpdateCheck = Date.now();
      saveSettings();
      if (found && found.version !== settings.dismissedVersion) {
        update = found;
      }
    } catch {
      // Offline or rate-limited: try again next start.
    }
  }

  function dismissUpdate() {
    if (update) {
      settings.dismissedVersion = update.version;
      saveSettings();
    }
    update = null;
  }

  /** Writes the response body to ~/.auto-respond and adds a rule that answers this URL with it. */
  async function saveAutoResponse(ex: Exchange) {
    const {rule, fileName, body} = autoResponseFor(ex);
    try {
      const target = await backend.saveAutoResponse(fileName, body);
      const section = readSection(connection.config, AUTO_RESPONDER);
      const saved = saver.apply((c) => {
        const next = addItem(c, AUTO_RESPONDER, {...rule, target}, 0);
        // A new section starts switched on; an existing one keeps its switch.
        return section.missing ? setSectionDisabled(next, AUTO_RESPONDER, false) : next;
      });
      if (saved) {
        showView("autoResponder");
        flash(section.disabled ? `Saved ${target}; auto responder is switched off` : `Saved ${target}`);
      }
    } catch (e) {
      flash(`Could not save: ${e instanceof Error ? e.message : e}`);
    }
  }

  function openFile(target: string) {
    backend.openAutoResponse(target).catch((e) => flash(String(e)));
  }

  async function deleteFile(target: string): Promise<string | null> {
    try {
      return (await backend.deleteAutoResponse(target)) ? `Deleted the file ${target}.` : `There was no file ${target}.`;
    } catch (e) {
      return String(e);
    }
  }

  function showMenu(e: MouseEvent, items: MenuItem[]) {
    menu = {x: e.clientX, y: e.clientY, items};
  }

  function onConfigSaved(changes: ConfigChanges, restart: boolean) {
    if (restart) {
      void controller.restart(() => false);
    } else if (changes.port) {
      void controller.followPortChange();
    }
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
  <ConnectionBar {controller} onopenmenu={openMenu} />
  {#if update}
    <div class="update" role="status">
      pro-xy-ui {update.version} is available.
      <button class="ghost link" onclick={() => update && openUrl(update.url)}>Release notes</button>
      <button class="ghost link" onclick={dismissUpdate}>Dismiss</button>
    </div>
  {/if}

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
        {#each VIEWS as v (v.id)}
          <button aria-pressed={settings.rightView === v.id} onclick={() => showView(v.id)}>{v.label}</button>
        {/each}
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
        {:else if settings.rightView === "composer"}
          <Composer proxyUrl={controller.proxyUrl()} bodyLimit={settings.bodyLimitKb * 1024} />
        {:else if settings.rightView === "urlReplace"}
          <ConfigList schema={URL_REPLACE_LIST} config={connection.config} {saver} {showMenu} />
        {:else if settings.rightView === "autoResponder"}
          <ConfigList
            schema={AUTO_RESPONDER_LIST}
            config={connection.config}
            {saver}
            {showMenu}
            fileKey="target"
            onopenfile={inTauri() ? openFile : undefined}
            ondeletefile={inTauri() ? deleteFile : undefined}
          />
        {:else if settings.rightView === "delay"}
          <ConfigList schema={DELAY_LIST} config={connection.config} {saver} {showMenu} />
        {:else if settings.rightView === "logs"}
          <LogsView {connection} />
        {/if}
        <!-- Kept mounted while hidden, so unsaved edits survive switching tabs. -->
        <div class="keep" hidden={settings.rightView !== "config"}>
          <RawConfig config={connection.config} {saver} canRestart={inTauri() && !controller.remote} onsaved={onConfigSaved} />
        </div>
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
  :global(button.primary) {
    background: var(--accent);
    border-color: var(--accent);
    color: #fff;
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
    flex-wrap: wrap;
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
  .update {
    display: flex;
    gap: 0.6rem;
    align-items: center;
    padding: 0.3rem 0.75rem;
    background: var(--info-bg);
    font-size: 13px;
  }
  .update .link {
    border: none;
    padding: 0;
    color: var(--accent);
    text-decoration: underline;
  }
  .keep {
    flex: 1;
    min-height: 0;
  }
  .keep[hidden] {
    display: none;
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
