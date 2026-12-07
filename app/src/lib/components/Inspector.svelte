<script lang="ts">
  // The selected request and response: headers, flags and decoded bodies, with find (#4, #6).
  import {requestHead, responseHead} from "$lib/traffic/copy";
  import {findMatches, splitBlocks} from "$lib/traffic/find";
  import type {Body, Exchange} from "$lib/traffic/store.svelte";

  let {
    ex,
    dropped = false,
    term,
    current = $bindable(0),
    count = $bindable(0),
    more = $bindable(false),
    oncontextmenu,
  }: {
    ex: Exchange | undefined;
    /** The request is no longer in the list (row limit); this is its last state. */
    dropped?: boolean;
    term: string;
    current: number;
    count: number;
    more: boolean;
    oncontextmenu: (e: MouseEvent) => void;
  } = $props();

  let root: HTMLDivElement | undefined = $state();

  function bodyNote(body: Body, side: "request" | "response"): string {
    if (body.state === "streaming") {
      return side === "response" ? "(waiting for the response body…)" : "(receiving…)";
    }
    if (body.state === "decoding") {
      return "(decoding…)";
    }
    return "";
  }

  // Searched text: request head, request body, response head, response body.
  const blocks = $derived(
    ex ? [requestHead(ex), ex.req.text ?? "", responseHead(ex), ex.res.text ?? ""] : ["", "", "", ""],
  );
  const found = $derived(findMatches(blocks, term));
  const pieces = $derived(splitBlocks(blocks, found.matches));

  $effect(() => {
    count = found.matches.length;
    more = found.more;
    if (current >= count) {
      current = 0;
    }
  });

  // Bring the current match into view.
  $effect(() => {
    if (!root || !count) {
      return;
    }
    root.querySelector(`mark[data-match="${current}"]`)?.scrollIntoView({block: "center", inline: "nearest"});
  });

  // Ctrl+A inside a section selects only that section, like the legacy app.
  function selectAll(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
      e.preventDefault();
      const range = document.createRange();
      range.selectNodeContents(e.currentTarget as Node);
      const sel = getSelection();
      sel?.removeAllRanges();
      sel?.addRange(range);
    }
  }
</script>

{#snippet text(block: number)}
  {#each pieces[block] as piece, i (i)}{#if piece.match < 0}{piece.text}{:else}<mark data-match={piece.match} class:current={piece.match === current}>{piece.text}</mark>{/if}{/each}
{/snippet}

{#snippet flags(body: Body)}
  {#if body.flags.length}<em class="flags">{body.flags.join(" ")}</em>{"\n"}{/if}
{/snippet}

<div class="inspector" bind:this={root} oncontextmenu={(e) => { if (ex) { e.preventDefault(); oncontextmenu(e); } }} role="region" aria-label="Inspector">
  {#if !ex}
    <p class="empty">Select a request on the left to inspect it.</p>
  {:else}
    {#if dropped}
      <p class="dropped" role="status">This request has left the list (row limit); showing what was captured.</p>
    {/if}
    <section aria-label="Request">
      <h3>Request</h3>
      <div class="text" tabindex="0" role="textbox" aria-readonly="true" aria-multiline="true" aria-label="Request" onkeydown={selectAll}>{@render text(0)}{"\n\n"}{@render flags(ex.req)}{#if bodyNote(ex.req, "request")}<span class="note">{bodyNote(ex.req, "request")}</span>{:else}{@render text(1)}{/if}</div>
    </section>
    <section aria-label="Response">
      <h3>Response</h3>
      {#if !ex.status}
        <p class="note">Waiting for the response…</p>
      {:else}
        <div class="text" tabindex="0" role="textbox" aria-readonly="true" aria-multiline="true" aria-label="Response" onkeydown={selectAll}>{@render text(2)}{"\n\n"}{@render flags(ex.res)}{#if bodyNote(ex.res, "response")}<span class="note">{bodyNote(ex.res, "response")}</span>{:else}{@render text(3)}{/if}</div>
      {/if}
    </section>
  {/if}
</div>

<style>
  .inspector {
    height: 100%;
    overflow: auto;
    padding: 0.5rem 0.75rem 1rem;
    box-sizing: border-box;
  }
  h3 {
    margin: 0.5rem 0 0.25rem;
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
  }
  .text {
    margin: 0;
    padding: 0.5rem;
    font: 12.5px/1.45 var(--mono);
    white-space: pre-wrap;
    word-break: break-all;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 4px;
    outline: none;
  }
  .text:focus-visible {
    border-color: var(--accent);
  }
  .flags {
    color: var(--muted);
  }
  .note,
  .empty {
    color: var(--muted);
  }
  .empty {
    padding: 1rem 0;
  }
  .dropped {
    margin: 0.25rem 0;
    padding: 0.3rem 0.5rem;
    background: var(--warn-bg);
    border-radius: 4px;
    font-size: 12.5px;
  }
  mark {
    background: #fde68a;
    color: #000;
    border-radius: 2px;
  }
  mark.current {
    background: #f59e0b;
    outline: 1px solid #b45309;
  }
</style>
