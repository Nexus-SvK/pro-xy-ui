<script lang="ts">
  // Add or edit one item of a config list.
  import {fromForm, toForm, type ListSchema} from "$lib/config/forms";
  import type {Item} from "$lib/config/sections";
  import Modal from "./Modal.svelte";

  let {
    schema,
    item,
    isNew,
    onsave,
    oncancel,
  }: {schema: ListSchema; item: Item; isNew: boolean; onsave: (item: Item) => void; oncancel: () => void} = $props();

  // svelte-ignore state_referenced_locally
  let values = $state(toForm(item, schema));
  let tried = $state(false);
  const result = $derived(fromForm(values, schema, item));
  const errors = $derived(tried ? result.errors : {});

  function submit(e: SubmitEvent) {
    e.preventDefault();
    tried = true;
    if (!Object.keys(result.errors).length) {
      onsave(result.item);
    }
  }
</script>

<Modal title="{isNew ? 'Add' : 'Edit'} rule: {schema.spec.title}" onclose={oncancel}>
  <form id="item-form" onsubmit={submit} novalidate>
    {#each schema.fields as f (f.key)}
      <label class="field">
        <span class="label">{f.label}{f.required ? "" : " (optional)"}</span>
        {#if f.kind === "headers"}
          <textarea rows="5" bind:value={values[f.key]} placeholder={f.placeholder} spellcheck="false" aria-invalid={!!errors[f.key]}></textarea>
        {:else}
          <input
            bind:value={values[f.key]}
            placeholder={f.placeholder}
            inputmode={f.kind === "number" ? "numeric" : undefined}
            class:mono={f.kind === "regex" || f.kind === "file" || f.key === "replacement"}
            spellcheck="false"
            autocomplete="off"
            aria-invalid={!!errors[f.key]}
          />
        {/if}
        {#if errors[f.key]}
          <span class="error">{errors[f.key]}</span>
        {:else if f.help}
          <span class="help">{f.help}</span>
        {/if}
      </label>
    {/each}
  </form>
  {#snippet actions()}
    <button type="button" class="ghost" onclick={oncancel}>Cancel</button>
    <button type="submit" form="item-form" class="primary">{isNew ? "Add" : "Save"}</button>
  {/snippet}
</Modal>

<style>
  .field {
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
    margin-bottom: 0.8rem;
  }
  .label {
    font-weight: 600;
    font-size: 13px;
  }
  input,
  textarea {
    width: 100%;
    box-sizing: border-box;
  }
  textarea {
    font: 12.5px/1.4 var(--mono);
    padding: 0.4rem;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg);
    color: var(--text);
    resize: vertical;
  }
  .mono {
    font-family: var(--mono);
  }
  [aria-invalid="true"] {
    border-color: var(--bad);
    background: var(--bad-bg);
  }
  .help {
    color: var(--muted);
    font-size: 12px;
  }
  .error {
    color: var(--bad);
    font-size: 12px;
  }
</style>
