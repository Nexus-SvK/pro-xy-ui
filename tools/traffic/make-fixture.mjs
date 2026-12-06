#!/usr/bin/env node
// Produce a reproducible session file from a real pro-xy:
//   node make-fixture.mjs --proxy-dir <dir> --out fixtures/basic.jsonl
// <dir> must contain node_modules/.bin/pro-xy and the plugins
// (npm i pro-xy pro-xy-ws-api pro-xy-url-replace ...). The proxy runs with a
// temporary HOME, so your own ~/.pro-xyrc.json and logs are never touched.

import {spawn} from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import {parseArgs} from "node:util";

import {startRecording} from "./lib/recorder.mjs";
import {readSession} from "./lib/session.mjs";
import {startTargetServer} from "./lib/target-server.mjs";

const {values} = parseArgs({
  options: {
    "proxy-dir": {type: "string"},
    out: {type: "string", short: "o"},
    protocol: {type: "string", default: "v2"},
    help: {type: "boolean", short: "h"},
  },
});

if (values.help || !values["proxy-dir"] || !values.out) {
  console.log("usage: node make-fixture.mjs --proxy-dir <dir with node_modules/.bin/pro-xy> --out <file.jsonl> [--protocol v2|v4]");
  process.exit(values.help ? 0 : 1);
}

const log = (msg) => console.error(`[fixture] ${msg}`);

function freePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.once("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const {port} = srv.address();
      srv.close(() => resolve(port));
    });
  });
}

async function waitForPort(port, timeoutMs = 10_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const ok = await new Promise((resolve) => {
      const s = net.connect(port, "127.0.0.1", () => {
        s.end();
        resolve(true);
      });
      s.once("error", () => resolve(false));
    });
    if (ok) {
      return;
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`pro-xy did not open port ${port} within ${timeoutMs} ms`);
}

/** Sends one request through the proxy (absolute URL in the request line, like a browser does). */
function viaProxy(proxyPort, method, url, {headers = {}, body} = {}) {
  return new Promise((resolve) => {
    const req = http.request({host: "127.0.0.1", port: proxyPort, method, path: url, headers}, (res) => {
      res.resume();
      res.on("end", () => resolve(res.statusCode));
    });
    req.on("error", (err) => resolve(`error: ${err.message}`));
    if (body !== undefined) {
      req.write(body);
    }
    req.end();
  });
}

const proxyBin = path.resolve(values["proxy-dir"], "node_modules/.bin/pro-xy");
if (!fs.existsSync(proxyBin)) {
  console.error(`[fixture] ${proxyBin} not found`);
  process.exit(1);
}

const target = await startTargetServer();
const proxyPort = await freePort();
const closedPort = await freePort();
const home = fs.mkdtempSync(path.join(os.tmpdir(), "pro-xy-fixture-home-"));
const t = `http://127.0.0.1:${target.port}`;

fs.writeFileSync(
  path.join(home, ".pro-xyrc.json"),
  JSON.stringify(
    {
      port: proxyPort,
      logLevel: "INFO",
      plugins: ["pro-xy-header-replace", "pro-xy-cookie-replace", "pro-xy-url-replace", "pro-xy-ws-api", "pro-xy-delay", "pro-xy-auto-responder"],
      "pro-xy-url-replace": {
        disabled: false,
        replaces: [{name: "fixture-replace", pattern: "//replace-me\\.test/", replacement: `//127.0.0.1:${target.port}/`, disabled: false}],
        replaceBackHeaders: ["location", "link"],
      },
      "pro-xy-auto-responder": {disabled: true, responses: []},
      "pro-xy-cookie-replace": {disabled: true, replaces: []},
      "pro-xy-header-replace": {disabled: true, replaces: []},
      "pro-xy-delay": {disabled: true, delays: []},
    },
    null,
    "\t",
  ),
);

log(`target on ${t}, proxy on :${proxyPort}, HOME=${home}`);
const proxy = spawn(proxyBin, [], {cwd: values["proxy-dir"], env: {...process.env, HOME: home}, stdio: ["pipe", "ignore", "pipe"]});
let proxyErr = "";
proxy.stderr.on("data", (d) => (proxyErr += d));

let exitCode = 0;
try {
  await waitForPort(proxyPort);
  // "localhost", not 127.0.0.1: pro-xy-ws-api 0.1.x only accepts sockets whose local address is
  // exactly 127.0.0.1 or ::1, and on a dual-stack listener IPv4 shows up as ::ffff:127.0.0.1.
  const recording = startRecording({url: `http://localhost:${proxyPort}`, out: values.out, protocol: values.protocol, log});
  await recording.connected;
  await new Promise((r) => setTimeout(r, 300)); // let the initial config arrive

  const json = {"content-type": "application/json"};
  const scenario = [
    ["GET", `${t}/text`],
    ["GET", `${t}/html`],
    ["GET", `${t}/json`],
    ["GET", `${t}/json-gzip`, {headers: {"accept-encoding": "gzip"}}],
    ["GET", `${t}/big-json-gzip`, {headers: {"accept-encoding": "gzip"}}],
    ["POST", `${t}/echo`, {headers: json, body: JSON.stringify({b: 2, a: [1, 2, 3], nested: {y: true, x: null}})}],
    ["POST", `${t}/echo`, {headers: json, body: "{not valid json"}],
    ["PUT", `${t}/echo`, {headers: {"content-type": "text/plain"}, body: "plain text body\n"}],
    ["GET", `${t}/binary`],
    ["GET", `${t}/redirect`],
    ["GET", `${t}/cookies`],
    ["GET", `${t}/chunked`],
    ["GET", `${t}/status/404`],
    ["GET", `${t}/status/500`],
    ["DELETE", `${t}/status/204`],
    ["GET", "http://replace-me.test/json"],
    ["GET", `http://127.0.0.1:${closedPort}/unreachable`],
  ];
  for (const [method, url, opts] of scenario) {
    const status = await viaProxy(proxyPort, method, url, opts);
    log(`${method.padEnd(6)} ${url} -> ${status}`);
  }

  await new Promise((r) => setTimeout(r, 500)); // trailing body-end events
  const counts = await recording.stop();
  log(`saved ${values.out}`);
  for (const [event, n] of Object.entries(counts)) {
    log(`  ${String(n).padStart(5)}  ${event}`);
  }

  // Sanity check: every request should have a response and both end events.
  const {events} = readSession(values.out);
  const byId = new Map();
  for (const e of events) {
    if (typeof e.data?.id === "number") {
      byId.set(e.data.id, (byId.get(e.data.id) ?? new Set()).add(e.event));
    }
  }
  for (const [id, seen] of byId) {
    const missing = ["request", "response", "request-body-end", "response-body-end"].filter((x) => !seen.has(x));
    if (missing.length) {
      log(`  request #${id}: no ${missing.join(", ")}`);
    }
  }
  if (byId.size !== scenario.length) {
    log(`expected ${scenario.length} requests, recorded ${byId.size}`);
    exitCode = 1;
  }
} catch (err) {
  log(err.message);
  exitCode = 1;
} finally {
  proxy.kill("SIGINT");
  await target.close();
  fs.rmSync(home, {recursive: true, force: true});
  if (proxyErr.trim()) {
    log(`pro-xy stderr:\n${proxyErr.trim()}`);
  }
}
process.exit(exitCode);
