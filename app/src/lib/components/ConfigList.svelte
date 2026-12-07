<script lang="ts">
  // One list-shaped plugin section (URL replace, delay, auto responder): switch the
  // section and its rules on and off, add, edit, duplicate, reorder and delete rules (#7–#9).
  import {openUrl} from "$lib/backend";
  import type {ListSchema} from "$lib/config/forms";
  import type {ConfigSaver} from "$lib/config/saver.svelte";
  import {
    addEmptySection,
    addItem,
    moveItem,
    readSection,
    removeItem,
    replaceItem,
    setItemDisabled,
    setSectionDisabled,
    type Item,
  } from "$lib/config/sections";
  import type {ProxyConfig} from "$lib/protocol";
  import type {MenuItem} from "./ContextMenu.svelte";
  import ItemForm from "./ItemForm.svelte";

  let {
    schema,
    config,
    saver,
    showMenu,
    fileKey,
    onopenfile,
    ondeletefile,
  }: {
    schema: ListSchema;
    config: ProxyConfig | null;
    saver: ConfigSaver;
    showMenu: (e: MouseEvent, items: MenuItem[]) => void;
    /** Item key holding a file path, shown as a link (auto responder's "target"). */
    fileKey?: string;
    onopenfile?: (target: string) => void;
    /** Offered as "Delete with file" when given. */
    ondeletefile?: (target: string) => Promise<string | null>;
  } = $props();

  const spec = $derived(schema.spec);
  const view = $derived(readSection(config, spec));
  const editable = $derived(!!config && saver.connected);

  let editing: {item: Item; index: number | null} | null = $state(null);
  let undo: {label: string; item: Item; index: number; timer: ReturnType<typeof setTimeout>} | null = $state(null);
  let fileNote: string | null = $state(null);

  const apply = (edit: (c: ProxyConfig) => ProxyConfig) => saver.apply(edit);

  function save(item: Item) {
    const at = editing?.index;
    editing = null;
    apply((c) => (at == null ? addItem(c, spec, item) : replaceItem(c, spec, at, item)));
  }

  function remove(index: number, withFile = false) {
    const item = view.items[index];
    if (!apply((c) => removeItem(c, spec, index))) {
      return;
    }
    if (undo) clearTimeout(undo.timer);
    undo = {label: schema.label(item) || "rule", item, index, timer: setTimeout(() => (undo = null), 10_000)};
    if (withFile && fileKey && ondeletefile) {
      void ondeletefile(String(item[fileKey] ?? "")).then((note) => (fileNote = note));
    }
  }

  function restore() {
    if (!undo) return;
    const {item, index, timer} = undo;
    clearTimeout(timer);
    undo = null;
    apply((c) => addItem(c, spec, item, index));
  }

  function rowMenu(e: MouseEvent, index: number) {
    e.preventDefault();
    if (!editable) return;
    const item = view.items[index];
    const items: MenuItem[] = [
      {label: "Edit…", action: () => (editing = {item, index})},
      {label: "Duplicate", action: () => apply((c) => addItem(c, spec, structuredClone(item), index + 1))},
    ];
    if (schema.ordered) {
      items.push(
        {label: "Move up", action: () => apply((c) => moveItem(c, spec, index, -1)), disabled: index === 0},
        {label: "Move down", action: () => apply((c) => moveItem(c, spec, index, 1)), disabled: index === view.items.length - 1},
      );
    }
    if (fileKey && onopenfile && item[fileKey]) {
      items.push("separator", {label: "Open response file", action: () => onopenfile(String(item[fileKey]))});
    }
    items.push("separator", {label: "Delete", action: () => remove(index)});
    if (fileKey && ondeletefile && item[fileKey]) {
      items.push({label: "Delete with response file", action: () => remove(index, true)});
    }
    showMenu(e, items);
  }
</script>

<div class="list">
  <header>
    {#if !view.missing}
      <label class="master">
        <input
          type="checkbox"
          checked={!view.disabled}
          disabled={!editable}
          onchange={(e) => apply((c) => setSectionDisabled(c, spec, !e.currentTarget.checked))}
        />
        {spec.title} enabled
      </label>
      <span class="count">{view.items.length} {view.items.length === 1 ? "rule" : "rules"}</span>
    {:else}
      <strong>{spec.title}</strong>
    {/if}
    <span class="spacer"></span>
    {#if saver.pending}<span class="muted" role="status">Saving…</span>{/if}
    <button class="ghost link" onclick={() => openUrl(spec.docs)}>Plugin docs</button>
    {#if !view.missing}
      <button onclick={() => (editing = {item: schema.blank(), index: null})} disabled={!editable}>Add rule…</button>
    {/if}
  </header>

  {#if !config}
    <p class="note">Connect to pro-xy to see its configuration.</p>
  {:else}
    {#if !saver.connected}
      <p class="banner warn">Not connected: changes can't be saved until pro-xy is back.</p>
    {/if}
    {#if saver.error}
      <p class="banner bad" role="alert">{saver.error}</p>
    {/if}
    {#if view.notLoaded}
      <p class="banner warn">
        <code>{spec.plugin}</code> is not in the config's <code>plugins</code>, so these rules have no effect. Add it in the Config tab and restart pro-xy.
      </p>
    {/if}
    {#if undo}
      <p class="banner info" role="status">Deleted “{undo.label}”. <button class="ghost link" onclick={restore}>Undo</button></p>
    {/if}
    {#if fileNote}
      <p class="banner info" role="status">{fileNote} <button class="ghost link" onclick={() => (fileNote = null)}>OK</button></p>
    {/if}

    {#if view.missing}
      <div class="missing">
        <p>The config has no <code>{spec.plugin}</code> section yet.</p>
        <button onclick={() => apply((c) => addEmptySection(c, spec))} disabled={!editable}>Add an empty section</button>
      </div>
    {:else if !view.items.length}
      <p class="note">No rules yet. Use “Add rule…”{spec.plugin === "pro-xy-auto-responder" ? ", or right-click a request in the list and choose “Save as auto response”" : ""}.</p>
    {:else}
      {#if schema.ordered}<p class="hint">{schema.orderNote} Right-click a rule to move it.</p>{/if}
      <table class:off={view.disabled}>
        <thead>
          <tr>
            <th>Rule</th>
            {#each schema.columns as col (col.label)}<th>{col.label}</th>{/each}
            <th class="actions"><span class="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          {#each view.items as item, index (index)}
            <tr class:item-off={!!item.disabled} oncontextmenu={(e) => rowMenu(e, index)} ondblclick={() => editable && (editing = {item, index})}>
              <td class="name">
                <label title={String(item.urlPattern ?? item.pattern ?? "")}>
                  <input
                    type="checkbox"
                    checked={!item.disabled}
                    disabled={!editable || view.disabled}
                    onchange={(e) => apply((c) => setItemDisabled(c, spec, index, !e.currentTarget.checked))}
                  />
                  <span class="mono">{schema.label(item) || "(unnamed)"}</span>
                </label>
              </td>
              {#each schema.columns as col (col.label)}
                <td class:mono={col.mono} title={col.title?.(item) ?? col.value(item)}>
                  {#if fileKey && col.label === "Target" && onopenfile && item[fileKey]}
                    <button class="ghost link mono" onclick={() => onopenfile(String(item[fileKey]))} title="Open in the system editor">{col.value(item)}</button>
                  {:else}
                    {col.value(item)}
                  {/if}
                </td>
              {/each}
              <td class="actions">
                <button class="ghost" aria-label="Actions for {schema.label(item)}" disabled={!editable} onclick={(e) => rowMenu(e, index)}>⋯</button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  {/if}
</div>

{#if editing}
  <ItemForm {schema} item={editing.item} isNew={editing.index === null} onsave={save} oncancel={() => (editing = null)} />
{/if}

<style>
  .list {
    height: 100%;
    overflow: auto;
    padding: 0.5rem 0.75rem 1rem;
    box-sizing: border-box;
    font-size: 13px;
  }
  header {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    margin-bottom: 0.5rem;
  }
  .master {
    display: flex;
    gap: 0.35rem;
    align-items: center;
    font-weight: 600;
  }
  .count,
  .muted,
  .hint,
  .note {
    color: var(--muted);
  }
  .hint {
    margin: 0 0 0.4rem;
    font-size: 12px;
  }
  .spacer {
    flex: 1;
  }
  .banner {
    margin: 0 0 0.5rem;
    padding: 0.35rem 0.6rem;
    border-radius: 4px;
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
  .missing {
    padding: 0.5rem 0;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    table-layout: auto;
  }
  th {
    text-align: left;
    font-weight: 600;
    padding: 0.3rem 0.4rem;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
    position: sticky;
    top: 0;
  }
  td {
    padding: 0.25rem 0.4rem;
    border-bottom: 1px solid var(--border);
    max-width: 22rem;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  tbody tr:hover {
    background: var(--info-bg);
  }
  .name label {
    display: flex;
    align-items: center;
    gap: 0.35rem;
  }
  .mono {
    font-family: var(--mono);
    font-size: 12.5px;
  }
  .item-off td,
  table.off td {
    color: var(--muted);
  }
  .actions {
    width: 2rem;
    text-align: right;
  }
  .actions button {
    padding: 0 0.4rem;
    border: none;
  }
  .link {
    border: none;
    padding: 0;
    color: var(--accent);
    text-decoration: underline;
    cursor: pointer;
  }
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
  }
</style>
