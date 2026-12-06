#!/usr/bin/env node
// Record a live pro-xy session:
//   node record.mjs --url http://localhost:8000 --out my-session.jsonl [--protocol v2|v4]
// Stop with Ctrl+C. The file can be replayed with replay.mjs.

import {parseArgs} from "node:util";

import {startRecording} from "./lib/recorder.mjs";

const {values} = parseArgs({
  options: {
    url: {type: "string", default: "http://localhost:8000"},
    out: {type: "string", short: "o"},
    protocol: {type: "string", default: "v4"},
    token: {type: "string"},
    help: {type: "boolean", short: "h"},
  },
});

if (values.help || !values.out) {
  console.log("usage: node record.mjs --out <file.jsonl> [--url http://localhost:8000] [--protocol v2|v4] [--token <token>]");
  console.log("  v4 (default) = pro-xy-ws-api 1.x (socket.io 4), v2 = pro-xy-ws-api 0.1.x (socket.io 1.x)");
  process.exit(values.help ? 0 : 1);
}

const recording = startRecording({
  url: values.url,
  out: values.out,
  protocol: values.protocol,
  token: values.token,
  log: (msg) => console.error(`[record] ${msg}`),
});

try {
  await recording.connected;
} catch (err) {
  console.error(`[record] ${err.message}`);
  await recording.stop();
  process.exit(1);
}

console.error(`[record] writing to ${values.out}; press Ctrl+C to stop`);

process.on("SIGINT", async () => {
  const counts = await recording.stop();
  console.error(`[record] saved ${values.out}`);
  for (const [event, n] of Object.entries(counts)) {
    console.error(`  ${String(n).padStart(6)}  ${event}`);
  }
  process.exit(0);
});
