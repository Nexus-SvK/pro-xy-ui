#!/usr/bin/env node
// Replay a recorded session as if it were a live pro-xy (socket.io 4):
//   node replay.mjs fixtures/basic.jsonl [--port 8000] [--speed 1] [--loop]
// --speed 0 sends everything at once; 2 plays twice as fast.

import {parseArgs} from "node:util";

import {startReplay} from "./lib/replayer.mjs";

const {values, positionals} = parseArgs({
  allowPositionals: true,
  options: {
    port: {type: "string", default: "8000"},
    host: {type: "string", default: "127.0.0.1"},
    speed: {type: "string", default: "1"},
    loop: {type: "boolean", default: false},
    help: {type: "boolean", short: "h"},
  },
});

if (values.help || positionals.length !== 1) {
  console.log("usage: node replay.mjs <session.jsonl> [--port 8000] [--host 127.0.0.1] [--speed 1] [--loop]");
  process.exit(values.help ? 0 : 1);
}

const speed = Number(values.speed);
if (!Number.isFinite(speed) || speed < 0) {
  console.error("--speed must be a number >= 0");
  process.exit(1);
}

const replay = await startReplay({
  file: positionals[0],
  port: Number(values.port),
  host: values.host,
  speed,
  loop: values.loop,
  log: (msg) => console.error(`[replay] ${msg}`),
});

console.error(`[replay] serving ${replay.eventCount} events from ${positionals[0]} at ${replay.url}`);
process.on("SIGINT", async () => {
  await replay.close();
  process.exit(0);
});
