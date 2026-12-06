import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {test} from "node:test";
import {fileURLToPath} from "node:url";

import {io} from "socket.io-client";

import {startRecording} from "../lib/recorder.mjs";
import {startReplay} from "../lib/replayer.mjs";
import {PROXY_EVENTS, decode, encode, readSession} from "../lib/session.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const fixture = path.join(here, "..", "fixtures", "basic.jsonl");

function tmpFile(name) {
  return path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pro-xy-traffic-test-")), name);
}

/** Connects a v4 client and collects proxy events until `until` returns true. */
function collect(url, until) {
  return new Promise((resolve, reject) => {
    const socket = io(url, {transports: ["websocket"], reconnection: false, forceNew: true});
    const seen = [];
    socket.on("connect_error", reject);
    for (const event of PROXY_EVENTS) {
      socket.on(event, (data) => {
        seen.push({event, data});
        if (until(seen)) {
          socket.close();
          resolve(seen);
        }
      });
    }
  });
}

test("encode and decode keep binary payloads byte for byte", () => {
  const value = {id: 3, chunk: Buffer.from([0, 1, 254, 255]), nested: [{b: new Uint8Array([7, 8]).buffer}], text: "Žltý"};
  const back = decode(JSON.parse(JSON.stringify(encode(value))));
  assert.deepEqual(back.chunk, Buffer.from([0, 1, 254, 255]));
  assert.deepEqual(back.nested[0].b, Buffer.from([7, 8]));
  assert.equal(back.text, "Žltý");
  assert.equal(back.id, 3);
});

test("the committed fixture is complete: every request has a response and both end events", () => {
  const {meta, events} = readSession(fixture);
  assert.equal(meta.format, "pro-xy-session");
  const byId = new Map();
  for (const e of events) {
    if (typeof e.data?.id === "number") {
      byId.set(e.data.id, (byId.get(e.data.id) ?? new Set()).add(e.event));
    }
  }
  assert.ok(byId.size >= 17, `expected at least 17 requests, found ${byId.size}`);
  for (const [id, seen] of byId) {
    for (const needed of ["request", "response", "request-body-end", "response-body-end"]) {
      assert.ok(seen.has(needed), `request #${id} has no ${needed}`);
    }
  }
});

test("replay serves hello and config first, then every recorded event in order", async () => {
  const {events} = readSession(fixture);
  const traffic = events.filter((e) => e.event !== "config" && e.event !== "hello");
  const replay = await startReplay({file: fixture, port: 0, speed: 0});
  try {
    const seen = await collect(replay.url, (s) => s.length === traffic.length + 2);
    assert.equal(seen[0].event, "hello");
    assert.equal(seen[0].data.protocol, 2);
    assert.equal(seen[1].event, "config");
    assert.deepEqual(
      seen.slice(2).map((s) => s.event),
      traffic.map((e) => e.event),
    );
    const firstChunk = seen.find((s) => s.event === "response-body-chunk");
    assert.ok(Buffer.isBuffer(firstChunk.data.chunk), "body chunks arrive as binary");
  } finally {
    await replay.close();
  }
});

test("replay --loop keeps request ids increasing across rounds", async () => {
  const {events} = readSession(fixture);
  const requests = events.filter((e) => e.event === "request").length;
  const replay = await startReplay({file: fixture, port: 0, speed: 0, loop: true});
  try {
    const seen = await collect(replay.url, (s) => s.filter((x) => x.event === "request").length === requests * 2);
    const ids = seen.filter((s) => s.event === "request").map((s) => s.data.id);
    assert.equal(new Set(ids).size, ids.length, "no repeated ids");
    assert.ok(ids.at(-1) > ids[requests - 1], "second round continues after the first");
  } finally {
    await replay.close();
  }
});

test("a session recorded from replay round-trips to the same events", async () => {
  const replay = await startReplay({file: fixture, port: 0, speed: 0});
  const out = tmpFile("roundtrip.jsonl");
  try {
    // hello is the replay server's own (version "replay"), so compare everything else
    const withoutHello = (events) => events.filter((e) => e.event !== "hello");
    const original = withoutHello(readSession(fixture).events);
    const recording = startRecording({url: replay.url, out, protocol: "v4"});
    await recording.connected;
    await new Promise((r) => setTimeout(r, 500));
    await recording.stop();
    const all = readSession(out).events;
    assert.equal(all.find((e) => e.event === "hello")?.data.version, "replay");
    const copy = withoutHello(all);
    assert.deepEqual(
      copy.map((e) => [e.event, e.data]),
      original.map((e) => [e.event, e.data]),
    );
  } finally {
    await replay.close();
  }
});
