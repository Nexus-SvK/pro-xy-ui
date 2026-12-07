<script lang="ts">
  // A modal dialog (native <dialog>): Escape and the close button call onclose.
  import type {Snippet} from "svelte";

  let {
    title,
    onclose,
    wide = false,
    children,
    actions,
  }: {title: string; onclose: () => void; wide?: boolean; children: Snippet; actions?: Snippet} = $props();

  let dialog: HTMLDialogElement | undefined = $state();

  $effect(() => {
    dialog?.showModal();
    // Start in the first field of the body, not on the close button.
    dialog?.querySelector<HTMLElement>(".body :is(input, textarea, select)")?.focus();
    return () => dialog?.close();
  });
</script>

<dialog
  bind:this={dialog}
  class:wide
  aria-labelledby="modal-title"
  oncancel={(e) => {
    e.preventDefault();
    onclose();
  }}
>
  <header>
    <h2 id="modal-title">{title}</h2>
    <button class="ghost close" onclick={onclose} aria-label="Close">×</button>
  </header>
  <div class="body">{@render children()}</div>
  {#if actions}
    <footer>{@render actions()}</footer>
  {/if}
</dialog>

<style>
  dialog {
    width: min(560px, 92vw);
    max-height: 88vh;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg);
    color: var(--text);
    box-shadow: 0 12px 40px rgb(0 0 0 / 0.3);
    display: flex;
    flex-direction: column;
  }
  dialog:not([open]) {
    display: none;
  }
  dialog.wide {
    width: min(900px, 94vw);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.35);
  }
  header {
    display: flex;
    align-items: center;
    padding: 0.6rem 0.9rem;
    border-bottom: 1px solid var(--border);
  }
  h2 {
    margin: 0;
    font-size: 15px;
    flex: 1;
  }
  .close {
    border: none;
    font-size: 18px;
    padding: 0 0.4rem;
  }
  .body {
    padding: 0.9rem;
    overflow: auto;
    min-height: 0;
  }
  footer {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
    padding: 0.6rem 0.9rem;
    border-top: 1px solid var(--border);
  }
</style>
