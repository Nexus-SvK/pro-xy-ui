// The traffic store, fed by the replay server (a recorded real pro-xy session) and by
// hand-made events for the edge cases.

import path from "node:path";
import {fileURLToPath} from "node:url";
import {gzipSync} from "node:zlib";

import {afterEach, describe, expect, it} from "vitest";

import {Connection} from "../connection.svelte";
import {startReplay} from "../../../../tools/traffic/lib/replayer.mjs";
import {Decoder} from "./decoder";
import {TrafficStore, type Exchange} from "./store.svelte";

const here = path.dirname(fileURLToPath(import.meta.url));
const fixture = path.join(here, "../../../../tools/traffic/fixtures/basic.jsonl");

const cleanups: (() => unknown)[] = [];
afterEach(async () => {
  while (cleanups.length) {
    await cleanups.pop()!();
  }
});

function until(check: () => boolean, timeoutMs = 5000): Promise<void> {
  const started = Date.now();
  return new Promise((resolve, reject) => {
    (function poll() {
      if (check()) {
        return resolve();
      }
      if (Date.now() - started > timeoutMs) {
        return reject(new Error("timed out"));
      }
      setTimeout(poll, 5);
    })();
  });
}

function store(options: ConstructorParameters<typeof TrafficStore>[0] = {}) {
  return new TrafficStore({decoder: new Decoder(false), schedule: (fn) => setTimeout(fn, 0), ...options});
}

const allDone = (s: TrafficStore) => s.rows.length > 0 && s.rows.every((r) => r.res.state === "done" && r.req.state === "done");
const enc = new TextEncoder();

/** One whole exchange as events. */
function exchange(s: TrafficStore, id: number, body: Uint8Array | string = "", headers: Record<string, string> = {}) {
  const bytes = typeof body === "string" ? enc.encode(body) : body;
  s.onRequest({id, url: `http://example.test/${id}`, method: "GET", headers: {}});
  s.onEnd("req", {id, bytes: 0});
  s.onResponse({id, statusCode: 200, headers: {"content-type": "text/plain", ...headers}});
  if (bytes.length) {
    s.onChunk("res", {id, chunk: bytes});
  }
  s.onEnd("res", {id, bytes: bytes.length, truncated: false});
}

describe("TrafficStore with a replayed pro-xy session", () => {
  it("builds one decoded exchange per request", async () => {
    const replay = await startReplay({file: fixture, port: 0, speed: 0});
    cleanups.push(() => replay.close());
    const connection = new Connection();
    cleanups.push(() => connection.disconnect());
    const s = store();
    cleanups.push(s.attach(connection));
    connection.connect(replay.url);
    await until(() => s.rows.length === 17 && allDone(s));

    const byPath = new Map<string, Exchange>(s.rows.map((r) => [r.path, r]));
    expect(s.received).toBe(17);

    const json = byPath.get("/json")!;
    expect(json.status).toBe(200);
    expect(json.contentType).toBe("application/json");
    expect(json.res.flags).toContain("[JSON formatted & sorted]");

    const big = byPath.get("/big-json-gzip")!;
    expect(big.res.bytes).toBe(122023);
    // ~1 MB of JSON once unzipped; formatted, it passes the 1 MB display limit and is cut.
    expect(big.res.flags).toEqual(["[GZIP decoded]", "[JSON formatted & sorted]", "[text cut at 1,048,576 characters]"]);
    expect(big.res.text).toHaveLength(1024 * 1024);

    const post = s.rows.find((r) => r.method === "POST")!;
    expect(post.req.text?.length).toBeGreaterThan(0);

    expect(byPath.get("/binary")!.res.text).toBeNull();
    expect(byPath.get("/binary")!.res.flags).toEqual(["[binary, 256 bytes]"]);
    expect(byPath.get("/status/404")!.status).toBe(404);
    expect(byPath.get("/status/204")!.res.text).toBe("");

    const replaced = s.rows.find((r) => r.origUrl);
    expect(replaced?.origUrl).toBe("http://replace-me.test/json");
  });
});

describe("TrafficStore", () => {
  it("keeps only the newest maxRows exchanges and ignores events for dropped ones", async () => {
    const s = store({maxRows: 3});
    for (let id = 1; id <= 5; id++) {
      s.onRequest({id, url: `http://a.test/${id}`, method: "GET", headers: {}});
    }
    s.onResponse({id: 1, statusCode: 500, headers: {}}); // dropped already
    s.onResponse({id: 5, statusCode: 201, headers: {}});
    s.flush();
    expect(s.rows.map((r) => r.id)).toEqual([3, 4, 5]);
    expect(s.rows[2].status).toBe(201);
    expect(s.received).toBe(5);

    s.maxRows = 2;
    s.flush();
    expect(s.rows.map((r) => r.id)).toEqual([4, 5]);
  });

  it("keeps only bodyLimit bytes of a body and says so", async () => {
    const s = store({bodyLimit: 2048});
    exchange(s, 1, "y".repeat(5000));
    await until(() => allDone(s));
    const res = s.rows[0].res;
    expect(res.bytes).toBe(5000);
    expect(res.cutByApp).toBe(true);
    expect(res.text).toHaveLength(2048);
    expect(res.flags).toEqual(["[showing the first 2,048 bytes of 5,000; raise the body limit to keep more]"]);
  });

  it("marks bodies the proxy cut and connections that were aborted", async () => {
    const s = store();
    s.onRequest({id: 1, url: "http://a.test/", method: "GET", headers: {}});
    s.onResponse({id: 1, statusCode: 200, headers: {"content-type": "application/json"}});
    s.onChunk("res", {id: 1, chunk: enc.encode('{"a":')});
    s.onEnd("res", {id: 1, bytes: 9000, truncated: true, aborted: true});
    await until(() => allDone(s) || s.rows[0]?.res.state === "done");
    expect(s.rows[0].res.flags).toEqual([
      "[JSON not formatted: body incomplete]",
      "[connection aborted]",
      "[the proxy sent only the first 5 bytes of 9,000]",
    ]);
  });

  it("tells requests apart when pro-xy restarts and its ids start again at 1", () => {
    const s = store();
    s.onRequest({id: 1, url: "http://a.test/before", method: "GET", headers: {}});
    s.onEnd("res", {id: 1, bytes: 0});
    s.onRequest({id: 1, url: "http://a.test/after", method: "GET", headers: {}});
    s.onResponse({id: 1, statusCode: 204, headers: {}});
    s.flush();
    expect(s.rows.map((r) => [r.path, r.status])).toEqual([["/before", undefined], ["/after", 204]]);
    expect(new Set(s.rows.map((r) => r.key)).size).toBe(2);
  });

  it("drops decode results that arrive after clear", async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const slow = new Decoder(false);
    const decode = slow.decode.bind(slow);
    slow.decode = async (input) => {
      await gate;
      return decode(input);
    };
    const s = store({decoder: slow});
    exchange(s, 1, "hello");
    s.clear();
    exchange(s, 2, "world");
    release();
    await until(() => allDone(s));
    expect(s.rows.map((r) => [r.id, r.res.text])).toEqual([[2, "world"]]);
  });

  it("gunzips response bodies", async () => {
    const s = store();
    exchange(s, 1, gzipSync("zipped text"), {"content-encoding": "gzip"});
    await until(() => allDone(s));
    expect(s.rows[0].res.text).toBe("zipped text");
    expect(s.rows[0].res.flags).toEqual(["[GZIP decoded]"]);
  });

  it("publishes changes once per scheduled frame, as new objects only for changed rows", () => {
    const frames: (() => void)[] = [];
    const s = store({schedule: (fn) => frames.push(fn)});
    s.onRequest({id: 1, url: "http://a.test/1", method: "GET", headers: {}});
    s.onRequest({id: 2, url: "http://a.test/2", method: "GET", headers: {}});
    expect(frames).toHaveLength(1);
    frames.shift()!();
    const [first, second] = s.rows;
    s.onResponse({id: 2, statusCode: 200, headers: {}});
    frames.shift()!();
    expect(s.rows[0]).toBe(first);
    expect(s.rows[1]).not.toBe(second);
    expect(s.get(second.key)?.status).toBe(200);
  });
});

describe("TrafficStore under load", () => {
  it("handles 10,000 exchanges quickly", async () => {
    const s = store({maxRows: 10_000});
    const started = performance.now();
    for (let id = 1; id <= 10_000; id++) {
      exchange(s, id, `{"id":${id},"name":"row ${id}"}`, {"content-type": "application/json"});
    }
    await until(() => s.rows.length === 10_000 && allDone(s), 20_000);
    const ms = performance.now() - started;
    expect(ms).toBeLessThan(5000);
  });

  // Run with NODE_OPTIONS=--expose-gc for an exact number (about 50 MB).
  it("stays under 150 MB with 1,000 exchanges of ~50 KB formatted JSON", async () => {
    const gc = (globalThis as {gc?: () => void}).gc;
    gc?.();
    const before = process.memoryUsage().heapUsed;
    const s = store();
    const body = JSON.stringify(Array.from({length: 800}, (_, i) => ({id: i, name: `name ${i}`, ok: i % 2 === 0})));
    expect(body.length).toBeGreaterThan(30_000);
    for (let id = 1; id <= 1000; id++) {
      exchange(s, id, body, {"content-type": "application/json"});
    }
    await until(() => s.rows.length === 1000 && allDone(s), 30_000);
    gc?.();
    const usedMb = (process.memoryUsage().heapUsed - before) / 1024 / 1024;
        expect(usedMb).toBeLessThan(150);
  }, 40_000);
});
