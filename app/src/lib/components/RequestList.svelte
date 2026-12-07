<script lang="ts">
  // Virtualized request list: renders only the rows in view, so 10,000 rows scroll smoothly.
  import {COLUMN_LABELS, cellText, flagsOf, type ColumnId} from "$lib/traffic/columns";
  import {headerValue} from "$lib/traffic/http";
  import type {Exchange} from "$lib/traffic/store.svelte";

  let {
    rows,
    selected = $bindable(),
    columns,
    widths,
    onrowmenu,
    onheadermenu,
    onresized,
  }: {
    rows: Exchange[];
    selected: number | null;
    columns: ColumnId[];
    widths: Record<ColumnId, number>;
    onrowmenu: (ex: Exchange, e: MouseEvent) => void;
    onheadermenu: (e: MouseEvent) => void;
    /** A column was resized (once, when the drag ends). */
    onresized: (id: ColumnId, width: number) => void;
  } = $props();

  const ROW = 24;
  const OVERSCAN = 10;

  let scroller: HTMLDivElement | undefined = $state();
  let scrollTop = $state(0);
  let viewHeight = $state(400);
  /** Stick to the newest row while the list is scrolled to the bottom. */
  let follow = $state(true);
  /** Width overrides while a column is being dragged. */
  let dragWidths: Partial<Record<ColumnId, number>> = $state({});

  const width = (id: ColumnId) => dragWidths[id] ?? widths[id];
  // Path takes the remaining space, but never less than its width.
  const template = $derived(columns.map((id) => (id === "path" ? `minmax(${width(id)}px, 1fr)` : `${width(id)}px`)).join(" "));
  const minWidth = $derived(columns.reduce((sum, id) => sum + width(id), 0));

  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW) - OVERSCAN));
  const last = $derived(Math.min(rows.length, Math.ceil((scrollTop + viewHeight) / ROW) + OVERSCAN));
  const visible = $derived(rows.slice(first, last));

  $effect(() => {
    if (!scroller) {
      return;
    }
    const observer = new ResizeObserver(() => (viewHeight = scroller!.clientHeight));
    observer.observe(scroller);
    return () => observer.disconnect();
  });

  /** The row at the top of the view and how far it is scrolled, to keep it in place. */
  let anchor: {key: number; offset: number} | null = null;

  /** Index of the first row whose key is >= key (keys only grow, so rows are sorted by key). */
  function indexOfKey(key: number): number {
    let lo = 0;
    let hi = rows.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (rows[mid].key < key) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  // Rows changed: follow the newest, or keep the rows being read in place while old rows
  // drop off the top (row limit) or the filter changes.
  $effect(() => {
    void rows;
    if (!scroller) {
      return;
    }
    if (follow) {
      scroller.scrollTop = scroller.scrollHeight;
    } else if (anchor) {
      const top = indexOfKey(anchor.key) * ROW + anchor.offset;
      if (Math.abs(scroller.scrollTop - top) >= 1) {
        scroller.scrollTop = top;
      }
    }
    scrollTop = scroller.scrollTop;
  });

  function onScroll() {
    if (!scroller) {
      return;
    }
    scrollTop = scroller.scrollTop;
    follow = scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - ROW;
    const index = Math.floor(scroller.scrollTop / ROW);
    anchor = rows[index] ? {key: rows[index].key, offset: scroller.scrollTop - index * ROW} : null;
  }

  function reveal(index: number) {
    if (!scroller) {
      return;
    }
    const top = index * ROW;
    const header = ROW;
    if (top < scroller.scrollTop) {
      scroller.scrollTop = top;
    } else if (top + ROW > scroller.scrollTop + scroller.clientHeight - header) {
      scroller.scrollTop = top + ROW - scroller.clientHeight + header;
    }
  }

  function onKey(e: KeyboardEvent) {
    if (!rows.length) {
      return;
    }
    const at = rows.findIndex((r) => r.key === selected);
    const page = Math.max(1, Math.floor(viewHeight / ROW) - 1);
    const moves: Record<string, number> = {
      ArrowDown: at < 0 ? 0 : at + 1,
      ArrowUp: at < 0 ? rows.length - 1 : at - 1,
      PageDown: at + page,
      PageUp: at - page,
      Home: 0,
      End: rows.length - 1,
    };
    if (!(e.key in moves)) {
      return;
    }
    e.preventDefault();
    const next = Math.max(0, Math.min(rows.length - 1, moves[e.key]));
    selected = rows[next].key;
    reveal(next);
  }

  function startResize(id: ColumnId, e: PointerEvent) {
    e.preventDefault();
    e.stopPropagation();
    const startX = e.clientX;
    const startWidth = widths[id];
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    const move = (ev: PointerEvent) => {
      dragWidths = {[id]: Math.max(40, Math.min(1500, Math.round(startWidth + ev.clientX - startX)))};
    };
    const up = () => {
      target.removeEventListener("pointermove", move);
      const w = dragWidths[id];
      dragWidths = {};
      if (w !== undefined && w !== startWidth) {
        onresized(id, w);
      }
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", up, {once: true});
  }

  const isError = (ex: Exchange) => (ex.status ?? 0) >= 400;
  const rowTitle = (ex: Exchange) => {
    const orig = ex.origUrl ? `\nReplaced: ${ex.origUrl}` : "";
    const auto = headerValue(ex.resHeaders, "x-pro-xy-auto-response");
    return `${ex.method} ${ex.url}${orig}${auto ? `\nAuto responded: ${auto}` : ""}`;
  };
</script>

<div
  class="scroller"
  bind:this={scroller}
  onscroll={onScroll}
  onkeydown={onKey}
  tabindex="0"
  role="grid"
  aria-label="Requests"
  aria-rowcount={rows.length + 1}
  aria-activedescendant={selected != null && rows.some((r) => r.key === selected) ? `request-row-${selected}` : undefined}
>
  <!-- The header's context menu chooses columns; the same choice is in no other place, so it has no keyboard path yet. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="row head" role="row" tabindex="-1" style:grid-template-columns={template} style:min-width="{minWidth}px" oncontextmenu={(e) => { e.preventDefault(); onheadermenu(e); }}>
    {#each columns as id (id)}
      <div class="cell" role="columnheader">
        {COLUMN_LABELS[id]}
        <span class="grip" role="separator" aria-label="Resize {COLUMN_LABELS[id]}" onpointerdown={(e) => startResize(id, e)}></span>
      </div>
    {/each}
  </div>

  {#if !rows.length}
    <p class="empty">No requests yet. Point a browser or app at the proxy to see its traffic here.</p>
  {/if}

  <div class="body" style:height="{rows.length * ROW}px" style:min-width="{minWidth}px">
    <div class="window" style:transform="translateY({first * ROW}px)">
      {#each visible as ex, i (ex.key)}
        <!-- Keyboard selection is handled by the grid (arrows, Page Up/Down, Home/End). -->
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <div
          class="row"
          role="row"
          id="request-row-{ex.key}"
          tabindex="-1"
          aria-rowindex={first + i + 2}
          aria-selected={ex.key === selected}
          class:odd={(first + i) % 2 === 1}
          class:error={isError(ex)}
          class:pending={!ex.status}
          style:grid-template-columns={template}
          title={rowTitle(ex)}
          onmousedown={(e) => {
            // Keep focus on the grid: focusing the wide row would scroll the list sideways.
            e.preventDefault();
            scroller?.focus({preventScroll: true});
          }}
          onclick={() => (selected = ex.key)}
          oncontextmenu={(e) => {
            e.preventDefault();
            selected = ex.key;
            onrowmenu(ex, e);
          }}
        >
          {#each columns as id (id)}
            {#if id === "flags"}
              <div class="cell flags" role="gridcell">
                {#each flagsOf(ex) as flag (flag.icon)}<span title={flag.title}>{flag.icon}</span>{/each}
              </div>
            {:else}
              <div class="cell" class:num={id === "status" || id === "size" || id === "time"} role="gridcell">{cellText(ex, id)}</div>
            {/if}
          {/each}
        </div>
      {/each}
    </div>
  </div>
</div>

<style>
  .scroller {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: auto;
    outline: none;
    font-size: 13px;
  }
  .scroller:focus-visible {
    box-shadow: inset 0 0 0 2px var(--accent);
  }
  .row {
    display: grid;
    height: 24px;
    align-items: center;
  }
  .head {
    position: sticky;
    top: 0;
    z-index: 2;
    background: var(--panel);
    border-bottom: 1px solid var(--border);
    font-weight: 600;
    user-select: none;
  }
  .head .cell {
    position: relative;
  }
  .grip {
    position: absolute;
    top: 0;
    right: -3px;
    width: 7px;
    height: 100%;
    cursor: col-resize;
    z-index: 1;
  }
  .grip::after {
    content: "";
    position: absolute;
    left: 3px;
    top: 5px;
    bottom: 5px;
    border-left: 1px solid var(--border);
  }
  .body {
    position: relative;
  }
  .window {
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
    will-change: transform;
  }
  .body .row {
    cursor: default;
  }
  .body .row.odd {
    background: color-mix(in srgb, var(--panel) 60%, transparent);
  }
  .body .row:hover {
    background: var(--info-bg);
  }
  .body .row[aria-selected="true"] {
    background: var(--accent);
    color: #fff;
  }
  .row.error {
    color: var(--bad);
  }
  .row.pending .cell {
    opacity: 0.75;
  }
  .row[aria-selected="true"].error {
    color: #fff;
  }
  .cell {
    padding: 0 6px;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .flags span {
    margin-right: 4px;
  }
  .empty {
    position: absolute;
    top: 40px;
    left: 0;
    right: 0;
    padding: 1rem;
    color: var(--muted);
    text-align: center;
  }
</style>
