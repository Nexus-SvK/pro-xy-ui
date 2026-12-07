// Captured traffic: one Exchange per request, built from the socket's traffic events.
//
// Memory rules (docs/modernization-plan.md):
// - at most `maxRows` exchanges; the oldest are dropped, with everything they hold;
// - at most `bodyLimit` bytes of each body are kept; the rest is only counted;
// - raw chunks are freed once a body is decoded to text.
//
// Exchanges are immutable snapshots: every change makes a new object, so the list
// re-renders exactly the rows that changed. `rows` is published at most once per frame.

import type {Connection} from "../connection.svelte";
import type {BodyChunkEvent, BodyEndEvent, Headers, RequestEvent, ResponseEvent} from "../protocol";
import {Decoder} from "./decoder";
import {charsetOf, headerValue, mediaType, splitUrl} from "./http";

export type BodyState = "streaming" | "decoding" | "done";

export interface Body {
  state: BodyState;
  /** Bytes the proxy reported (or counted so far). */
  bytes: number;
  /** The app kept only the first `bodyLimit` bytes. */
  cutByApp: boolean;
  /** The proxy sent only the start of the body (pro-xy-ws-api maxBodyBytes). */
  cutByProxy: boolean;
  aborted: boolean;
  /** Decoded text; null while streaming, and for binary bodies. */
  text: string | null;
  flags: string[];
}

export interface Exchange {
  /** Unique within this store; pro-xy's own ids restart at 1 when it restarts. */
  key: number;
  id: number;
  method: string;
  url: string;
  origUrl?: string;
  host: string;
  path: string;
  reqHeaders: Headers;
  status?: number;
  resHeaders?: Headers;
  /** Response media type ("application/json"). */
  contentType: string;
  req: Body;
  res: Body;
  startedAt: number;
  finishedAt?: number;
}

export interface TrafficOptions {
  maxRows?: number;
  /** Bytes kept per body. */
  bodyLimit?: number;
  decoder?: Decoder;
  /** Schedules a publish of `rows`; defaults to the next animation frame. */
  schedule?: (publish: () => void) => void;
  now?: () => number;
}

interface Pending {
  chunks: Uint8Array[];
  kept: number;
  cutByApp: boolean;
}

const EMPTY_BODY: Body = Object.freeze({
  state: "streaming",
  bytes: 0,
  cutByApp: false,
  cutByProxy: false,
  aborted: false,
  text: null,
  flags: [],
}) as Body;

export const DEFAULT_MAX_ROWS = 1000;
export const DEFAULT_BODY_LIMIT = 1024 * 1024;

function defaultSchedule(publish: () => void): void {
  if (typeof requestAnimationFrame === "function") {
    requestAnimationFrame(publish);
  } else {
    setTimeout(publish, 16);
  }
}

function toBytes(chunk: ArrayBuffer | Uint8Array | ArrayBufferView): Uint8Array {
  if (chunk instanceof Uint8Array) {
    return chunk;
  }
  if (ArrayBuffer.isView(chunk)) {
    return new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength);
  }
  return new Uint8Array(chunk);
}

function concat(chunks: Uint8Array[], size: number): Uint8Array {
  const out = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk.subarray(0, size - offset), offset);
    offset += Math.min(chunk.byteLength, size - offset);
    if (offset >= size) {
      break;
    }
  }
  return out;
}

export class TrafficStore {
  /** Exchanges, oldest first. Reassigned (never mutated) when anything changes. */
  rows: Exchange[] = $state.raw([]);
  /** Requests received since the last clear, including ones dropped by the row limit. Published with `rows`. */
  received = $state(0);

  #byKey = new Map<number, Exchange>();
  #order: number[] = [];
  /** Protocol id -> key, for requests whose response hasn't finished. */
  #live = new Map<number, number>();
  #pending = new Map<string, Pending>();
  #received = 0;
  #nextKey = 1;
  #generation = 0;
  #scheduled = false;
  #maxRows: number;
  #bodyLimit: number;
  #decoder: Decoder;
  #schedule: (publish: () => void) => void;
  #now: () => number;

  constructor(options: TrafficOptions = {}) {
    this.#maxRows = options.maxRows ?? DEFAULT_MAX_ROWS;
    this.#bodyLimit = options.bodyLimit ?? DEFAULT_BODY_LIMIT;
    this.#decoder = options.decoder ?? new Decoder();
    this.#schedule = options.schedule ?? defaultSchedule;
    this.#now = options.now ?? Date.now;
  }

  /** Listens to a connection's traffic events; returns a function that stops listening. */
  attach(connection: Connection): () => void {
    const offs = [
      connection.on("request", (e) => this.onRequest(e)),
      connection.on("response", (e) => this.onResponse(e)),
      connection.on("request-body-chunk", (e) => this.onChunk("req", e)),
      connection.on("response-body-chunk", (e) => this.onChunk("res", e)),
      connection.on("request-body-end", (e) => this.onEnd("req", e)),
      connection.on("response-body-end", (e) => this.onEnd("res", e)),
    ];
    return () => offs.forEach((off) => off());
  }

  get maxRows(): number {
    return this.#maxRows;
  }

  set maxRows(value: number) {
    this.#maxRows = Math.max(1, Math.floor(value) || DEFAULT_MAX_ROWS);
    this.#trim();
    this.#changed();
  }

  get bodyLimit(): number {
    return this.#bodyLimit;
  }

  /** Applies to bodies that start after the change. */
  set bodyLimit(value: number) {
    this.#bodyLimit = Math.max(1024, Math.floor(value) || DEFAULT_BODY_LIMIT);
  }

  /** The current snapshot of an exchange. Reactive: reads `rows`. */
  get(key: number | null | undefined): Exchange | undefined {
    void this.rows;
    return key == null ? undefined : this.#byKey.get(key);
  }

  clear(): void {
    this.#byKey.clear();
    this.#order = [];
    this.#live.clear();
    this.#pending.clear();
    this.#generation++;
    this.#received = 0;
    this.#changed();
  }

  /** Publishes pending changes now (tests, or before reading `rows` synchronously). */
  flush(): void {
    this.#scheduled = false;
    const rows = new Array<Exchange>(this.#order.length);
    for (let i = 0; i < this.#order.length; i++) {
      rows[i] = this.#byKey.get(this.#order[i])!;
    }
    this.rows = rows;
    this.received = this.#received;
  }

  #changed(): void {
    if (!this.#scheduled) {
      this.#scheduled = true;
      this.#schedule(() => {
        if (this.#scheduled) {
          this.flush();
        }
      });
    }
  }

  #trim(): void {
    const excess = this.#order.length - this.#maxRows;
    if (excess <= 0) {
      return;
    }
    for (const key of this.#order.splice(0, excess)) {
      const ex = this.#byKey.get(key);
      this.#byKey.delete(key);
      this.#pending.delete(`req:${key}`);
      this.#pending.delete(`res:${key}`);
      if (ex && this.#live.get(ex.id) === key) {
        this.#live.delete(ex.id);
      }
    }
  }

  #update(key: number, change: (ex: Exchange) => Exchange): void {
    const ex = this.#byKey.get(key);
    if (ex) {
      this.#byKey.set(key, change(ex));
      this.#changed();
    }
  }

  onRequest(e: RequestEvent): void {
    const key = this.#nextKey++;
    const {host, path} = splitUrl(e.url);
    const origUrl = e.origUrl ?? headerValue(e.headers, "x-pro-xy-url-replace");
    this.#byKey.set(key, {
      key,
      id: e.id,
      method: e.method,
      url: e.url,
      origUrl,
      host,
      path,
      reqHeaders: e.headers ?? {},
      contentType: "",
      req: EMPTY_BODY,
      res: EMPTY_BODY,
      startedAt: this.#now(),
    });
    this.#order.push(key);
    this.#live.set(e.id, key);
    this.#received++;
    this.#trim();
    this.#changed();
  }

  onResponse(e: ResponseEvent): void {
    const key = this.#live.get(e.id);
    if (key === undefined) {
      return;
    }
    this.#update(key, (ex) => ({
      ...ex,
      status: e.statusCode,
      resHeaders: e.headers ?? {},
      contentType: mediaType(e.headers),
    }));
  }

  onChunk(side: "req" | "res", e: BodyChunkEvent): void {
    const key = this.#live.get(e.id);
    if (key === undefined || !this.#byKey.has(key)) {
      return;
    }
    const bytes = toBytes(e.chunk);
    const id = `${side}:${key}`;
    let pending = this.#pending.get(id);
    if (!pending) {
      pending = {chunks: [], kept: 0, cutByApp: false};
      this.#pending.set(id, pending);
    }
    const room = this.#bodyLimit - pending.kept;
    if (room > 0) {
      // Copy: the socket may reuse its buffer, and a slice keeps only what we need.
      const part = bytes.byteLength > room ? bytes.slice(0, room) : bytes.slice();
      pending.chunks.push(part);
      pending.kept += part.byteLength;
    }
    if (bytes.byteLength > room) {
      pending.cutByApp = true;
    }
    // Counted on the exchange without publishing: the size shows when the body ends.
    const ex = this.#byKey.get(key)!;
    const body = ex[side];
    this.#byKey.set(key, {...ex, [side]: {...body, bytes: body.bytes + bytes.byteLength}});
  }

  onEnd(side: "req" | "res", e: BodyEndEvent): void {
    const key = this.#live.get(e.id);
    if (key === undefined) {
      return;
    }
    const pendingId = `${side}:${key}`;
    const pending = this.#pending.get(pendingId);
    this.#pending.delete(pendingId);
    if (side === "res") {
      this.#live.delete(e.id);
    }
    const ex = this.#byKey.get(key);
    if (!ex) {
      return;
    }
    const total = e.bytes ?? ex[side].bytes;
    const cutByApp = pending?.cutByApp ?? false;
    const cutByProxy = !!e.truncated;
    const aborted = !!e.aborted;
    const kept = pending?.kept ?? 0;
    const finishedAt = side === "res" ? this.#now() : ex.finishedAt;

    const flags: string[] = [];
    if (aborted) {
      flags.push("[connection aborted]");
    }
    if (cutByProxy) {
      flags.push(`[the proxy sent only the first ${kept.toLocaleString("en")} bytes of ${total.toLocaleString("en")}]`);
    } else if (cutByApp) {
      flags.push(`[showing the first ${kept.toLocaleString("en")} bytes of ${total.toLocaleString("en")}; raise the body limit to keep more]`);
    }

    if (!kept) {
      this.#update(key, (cur) => ({
        ...cur,
        finishedAt,
        [side]: {state: "done", bytes: total, cutByApp, cutByProxy, aborted, text: "", flags},
      }));
      return;
    }

    this.#update(key, (cur) => ({
      ...cur,
      finishedAt,
      [side]: {...cur[side], state: "decoding", bytes: total, cutByApp, cutByProxy, aborted, flags},
    }));

    const headers = side === "req" ? ex.reqHeaders : (this.#byKey.get(key)?.resHeaders ?? ex.resHeaders);
    const generation = this.#generation;
    const bytes = concat(pending!.chunks, kept);
    pending!.chunks = [];
    void this.#decoder
      .decode({
        bytes,
        mediaType: mediaType(headers),
        charset: charsetOf(headers),
        encoding: headerValue(headers, "content-encoding"),
        maxChars: this.#bodyLimit,
        partial: cutByApp || cutByProxy || aborted,
      })
      .then(
        (decoded) => {
          if (generation !== this.#generation) {
            return;
          }
          this.#update(key, (cur) => ({
            ...cur,
            [side]: {...cur[side], state: "done", text: decoded.text, flags: [...decoded.flags, ...cur[side].flags]},
          }));
        },
        (err: unknown) => {
          if (generation !== this.#generation) {
            return;
          }
          this.#update(key, (cur) => ({
            ...cur,
            [side]: {...cur[side], state: "done", text: null, flags: [...cur[side].flags, `[could not decode: ${String(err)}]`]},
          }));
        },
      );
  }
}
