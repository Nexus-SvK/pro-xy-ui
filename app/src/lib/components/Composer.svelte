<script lang="ts">
  // Edit and send a request through pro-xy (#11). The request also shows in the traffic list.
  import {backend, inTauri, type ComposedAnswer} from "$lib/backend";
  import {SAMPLE_REQUEST, parseRequest} from "$lib/compose/request";
  import {saveSettings, settings} from "$lib/settings.svelte";
  import {decodeBody, type Decoded} from "$lib/traffic/decode";
  import {charsetOf, headersText, mediaType, statusLine} from "$lib/traffic/http";

  let {proxyUrl, bodyLimit}: {proxyUrl: string | null; bodyLimit: number} = $props();

  let sending = $state(false);
  let answer: (ComposedAnswer & {decoded: Decoded}) | null = $state(null);
  let error: string | null = $state(null);

  if (!settings.composerText) {
    settings.composerText = SAMPLE_REQUEST;
  }
  const parsed = $derived(parseRequest(settings.composerText));

  async function send() {
    if (!parsed.ok || !proxyUrl || sending) return;
    sending = true;
    error = null;
    saveSettings();
    try {
      const result = await backend.sendRequest(parsed.request, proxyUrl, bodyLimit);
      const bytes = Uint8Array.from(atob(result.bodyBase64), (c) => c.charCodeAt(0));
      const headers = Object.fromEntries(result.headers);
      const decoded = await decodeBody({
        bytes,
        mediaType: mediaType(headers),
        charset: charsetOf(headers),
        encoding: headers["content-encoding"],
        maxChars: bodyLimit,
        partial: result.truncated,
      });
      answer = {...result, decoded};
    } catch (e) {
      answer = null;
      error = e instanceof Error ? e.message : String(e);
    } finally {
      sending = false;
    }
  }

  function onKey(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      e.preventDefault();
      void send();
    }
  }

  const answerHeaders = $derived.by(() => (answer ? headersText(Object.fromEntries(answer.headers)) : ""));
  const why = $derived(
    !inTauri() ? "Sending needs the desktop app." : !proxyUrl ? "Connect to pro-xy first." : !parsed.ok ? null : "",
  );
</script>

<div class="composer">
  <textarea
    bind:value={settings.composerText}
    onkeydown={onKey}
    onchange={saveSettings}
    spellcheck="false"
    autocomplete="off"
    aria-label="Request to send"
    aria-invalid={!parsed.ok}
  ></textarea>

  <div class="bar">
    <button class="primary" onclick={send} disabled={!!why || !parsed.ok || sending} title="Ctrl+Enter">{sending ? "Sending…" : "Send"}</button>
    <button onclick={() => (settings.composerText = SAMPLE_REQUEST)}>Load sample</button>
    <span class="status" role="status">
      {#if !parsed.ok}<span class="err">Line {parsed.line}: {parsed.error}</span>
      {:else if why}{why}
      {:else}Sent through pro-xy at {proxyUrl}, so it also shows in the request list.{/if}
    </span>
  </div>

  {#if error}
    <p class="banner bad" role="alert">{error}</p>
  {:else if answer}
    <section class="answer" aria-label="Response">
      <h3>Response <span class="meta">{answer.millis} ms</span></h3>
      <div class="text" class:bad-status={answer.status >= 400}>{statusLine(answer.status)}
{answerHeaders}

{#if answer.decoded.flags.length}<em class="flags">{answer.decoded.flags.join(" ")}{answer.truncated ? " [cut at the body limit]" : ""}</em>
{/if}{answer.decoded.text ?? ""}</div>
    </section>
  {:else}
    <p class="hint">
      Format: <code>METHOD URL</code>, then one <code>name: value</code> header per line, a blank line, and the body. Right-click a
      request in the list and choose “Compose” to start from it.
    </p>
  {/if}
</div>

<style>
  .composer {
    height: 100%;
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    padding: 0.5rem 0.75rem;
    box-sizing: border-box;
    overflow: auto;
  }
  textarea {
    flex: 0 0 40%;
    min-height: 8rem;
    width: 100%;
    box-sizing: border-box;
    font: 12.5px/1.45 var(--mono);
    padding: 0.5rem;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--panel);
    color: var(--text);
    resize: vertical;
  }
  textarea[aria-invalid="true"] {
    border-color: var(--bad);
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    flex-wrap: wrap;
  }
  .status,
  .hint,
  .meta,
  .flags {
    color: var(--muted);
    font-size: 12.5px;
  }
  .err {
    color: var(--bad);
  }
  .banner {
    margin: 0;
    padding: 0.35rem 0.6rem;
    border-radius: 4px;
  }
  .bad {
    background: var(--bad-bg);
  }
  h3 {
    margin: 0 0 0.25rem;
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
  }
  .meta {
    text-transform: none;
    letter-spacing: 0;
    margin-left: 0.4rem;
  }
  .text {
    white-space: pre-wrap;
    word-break: break-all;
    font: 12.5px/1.45 var(--mono);
    padding: 0.5rem;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 4px;
  }
  .text.bad-status::first-line {
    color: var(--bad);
  }
</style>
