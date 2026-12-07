<script lang="ts" module>
  export type MenuItem =
    | {label: string; action: () => void; disabled?: boolean; checked?: boolean}
    | "separator";

  export interface MenuState {
    x: number;
    y: number;
    items: MenuItem[];
  }
</script>

<script lang="ts">
  import {tick} from "svelte";

  let {menu = $bindable()}: {menu: MenuState | null} = $props();
  let box: HTMLDivElement | undefined = $state();
  let pos = $state({left: 0, top: 0});

  // Keep the menu inside the window.
  $effect(() => {
    if (!menu) {
      return;
    }
    pos = {left: menu.x, top: menu.y};
    void tick().then(() => {
      if (!box || !menu) {
        return;
      }
      const r = box.getBoundingClientRect();
      pos = {
        left: Math.max(0, Math.min(menu.x, innerWidth - r.width - 4)),
        top: Math.max(0, Math.min(menu.y, innerHeight - r.height - 4)),
      };
      box.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
    });
  });

  function close() {
    menu = null;
  }

  function run(item: Exclude<MenuItem, "separator">) {
    close();
    item.action();
  }

  function onKey(e: KeyboardEvent) {
    if (!menu) {
      return;
    }
    if (e.key === "Escape") {
      close();
      return;
    }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const buttons = [...(box?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [])];
      const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
      const next = e.key === "ArrowDown" ? (at + 1) % buttons.length : (at - 1 + buttons.length) % buttons.length;
      buttons[next]?.focus();
    }
  }
</script>

<svelte:window
  onkeydown={onKey}
  onblur={close}
  onresize={close}
  onpointerdown={(e) => {
    if (menu && box && !box.contains(e.target as Node)) close();
  }}
/>

{#if menu}
  <div class="menu" role="menu" bind:this={box} style:left="{pos.left}px" style:top="{pos.top}px">
    {#each menu.items as item, i (i)}
      {#if item === "separator"}
        <hr />
      {:else}
        <button
          role={item.checked === undefined ? "menuitem" : "menuitemcheckbox"}
          aria-checked={item.checked}
          disabled={item.disabled}
          onclick={() => run(item)}
        >
          <span class="check" aria-hidden="true">{item.checked ? "✓" : ""}</span>{item.label}
        </button>
      {/if}
    {/each}
  </div>
{/if}

<style>
  .menu {
    position: fixed;
    z-index: 100;
    min-width: 200px;
    padding: 4px 0;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    box-shadow: 0 6px 20px rgb(0 0 0 / 0.2);
  }
  button {
    display: flex;
    width: 100%;
    border: none;
    border-radius: 0;
    background: none;
    padding: 0.3rem 0.8rem 0.3rem 0.4rem;
    text-align: left;
  }
  button:hover:not(:disabled),
  button:focus-visible {
    background: var(--info-bg);
    outline: none;
  }
  .check {
    width: 1.2rem;
    flex: none;
  }
  hr {
    border: none;
    border-top: 1px solid var(--border);
    margin: 4px 0;
  }
</style>
