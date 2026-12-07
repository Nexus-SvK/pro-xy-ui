<script lang="ts">
  // Ctrl+F search in the inspector (#6).
  let {
    term = $bindable(""),
    current = $bindable(0),
    count,
    more,
    onclose,
  }: {term: string; current: number; count: number; more: boolean; onclose: () => void} = $props();

  let input: HTMLInputElement | undefined = $state();
  let draft = $state(term);
  let timer: ReturnType<typeof setTimeout> | undefined;

  export function focus() {
    input?.focus();
    input?.select();
  }

  $effect(() => {
    focus();
  });

  function onInput() {
    clearTimeout(timer);
    timer = setTimeout(() => {
      term = draft;
      current = 0;
    }, 150);
  }

  function step(by: number) {
    if (draft !== term) {
      clearTimeout(timer);
      term = draft;
      current = 0;
      return;
    }
    if (count) {
      current = (current + by + count) % count;
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      step(e.shiftKey ? -1 : 1);
    } else if (e.key === "Escape") {
      e.preventDefault();
      onclose();
    }
  }
</script>

<div class="find" role="search">
  <input
    bind:this={input}
    bind:value={draft}
    oninput={onInput}
    onkeydown={onKey}
    placeholder="Find in inspector"
    aria-label="Find in inspector"
    spellcheck="false"
    autocomplete="off"
  />
  <span class="count" aria-live="polite">
    {#if term}{count ? current + 1 : 0} of {count}{more ? "+" : ""}{/if}
  </span>
  <button class="ghost" onclick={() => step(-1)} disabled={!count} aria-label="Previous match" title="Previous (Shift+Enter)">↑</button>
  <button class="ghost" onclick={() => step(1)} disabled={!count} aria-label="Next match" title="Next (Enter)">↓</button>
  <button class="ghost" onclick={onclose} aria-label="Close find" title="Close (Esc)">×</button>
</div>

<style>
  .find {
    display: flex;
    align-items: center;
    gap: 0.3rem;
    padding: 0.3rem 0.5rem;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }
  input {
    flex: 1;
    min-width: 0;
  }
  .count {
    min-width: 4.5rem;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    text-align: right;
  }
  button {
    padding: 0.15rem 0.5rem;
  }
</style>
