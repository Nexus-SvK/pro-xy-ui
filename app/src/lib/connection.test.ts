// Connection tests against real socket.io servers: the replay server from tools/traffic
// (needs `npm install` in tools/traffic) and small stand-ins for refusing proxies.

import http from "node:http";
import path from "node:path";
import {fileURLToPath} from "node:url";

import {Server} from "socket.io";
import {afterEach, describe, expect, it} from "vitest";

import {Connection} from "./connection.svelte";
import type {RequestEvent} from "./protocol";

import {startReplay} from "../../../tools/traffic/lib/replayer.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const fixture = path.join(here, "../../../tools/traffic/fixtures/basic.jsonl");

const cleanups: (() => unknown)[] = [];
afterEach(async () => {
  while (cleanups.length) {
    await cleanups.pop()!();
  }
});

function until(check: () => boolean, timeoutMs = 4000): Promise<void> {
  const started = Date.now();
  return new Promise((resolve, reject) => {
    (function poll() {
      if (check()) {
        return resolve();
      }
      if (Date.now() - started > timeoutMs) {
        return reject(new Error("timed out"));
      }
      setTimeout(poll, 10);
    })();
  });
}

/** A bare socket.io 4 server; `setup` adds behaviour (middleware, events). */
async function server(setup: (io: Server) => void, options: ConstructorParameters<typeof Server>[1] = {}) {
  const httpServer = http.createServer();
  const io = new Server(httpServer, options);
  setup(io);
  await new Promise<void>((resolve) => httpServer.listen(0, "127.0.0.1", resolve));
  const port = (httpServer.address() as {port: number}).port;
  cleanups.push(() => io.close());
  return {io, url: `http://127.0.0.1:${port}`, port};
}

function connection(options: ConstructorParameters<typeof Connection>[0] = {}) {
  const c = new Connection({reconnectDelayMax: 300, ...options});
  cleanups.push(() => c.disconnect());
  return c;
}

describe("Connection", () => {
  it("connects to a replayed proxy, reads hello and config, and passes on traffic", async () => {
    const replay = await startReplay({file: fixture, port: 0, speed: 0});
    cleanups.push(() => replay.close());
    const c = connection();
    const requests: RequestEvent[] = [];
    let ends = 0;
    c.on("request", (r) => requests.push(r));
    c.on("response-body-end", () => (ends += 1));

    c.connect(replay.url);
    await until(() => ends === 17);

    expect(c.status).toBe("connected");
    expect(c.hello?.protocol).toBe(2);
    expect(c.warning).toBeNull();
    expect(c.config?.plugins).toContain("pro-xy-ws-api");
    expect(requests.map((r) => r.method)).toContain("DELETE");
    expect(requests.some((r) => r.headers["x-pro-xy-url-replace"])).toBe(true);
  });

  it("sends kill and config changes to the proxy", async () => {
    const replay = await startReplay({file: fixture, port: 0, speed: 0});
    cleanups.push(() => replay.close());
    const c = connection();
    expect(c.kill()).toBe(false); // not connected yet
    c.connect(replay.url);
    await until(() => c.connected && c.config !== null);

    expect(c.updateConfig({logLevel: "TRACE"})).toBe(true);
    await until(() => c.config?.logLevel === "TRACE"); // replay echoes config changes like the plugin
    expect(c.kill()).toBe(true);
  });

  it("explains a refused token and stops retrying", async () => {
    const {url} = await server((io) => io.use((_socket, next) => next(new Error("missing or wrong token"))));
    const c = connection();
    c.connect(url, "wrong");
    await until(() => c.status === "refused");
    expect(c.problem).toContain("token");
  });

  it("says pro-xy isn't running when nothing listens on the port", async () => {
    const c = connection({portListening: async () => false});
    c.connect("http://127.0.0.1:1");
    await until(() => c.problem !== null);
    expect(c.problem).toContain("not running on port 1");
    expect(c.status).toBe("connecting");
  });

  it("points to the plugin upgrade when the port is open but the socket refuses", async () => {
    const {url} = await server(() => {}, {allowRequest: (_req, cb) => cb("nope", false)});
    const c = connection({portListening: async () => true});
    c.connect(url);
    await until(() => c.problem !== null);
    expect(c.problem).toContain("pro-xy-ws-api 0.1.x");
    expect(c.problem).toContain("allowedOrigins");
  });

  it("warns about a different protocol version", async () => {
    const {url} = await server((io) =>
      io.on("connection", (s) => {
        s.emit("hello", {plugin: "pro-xy-ws-api", version: "9.0.0", protocol: 3});
        s.emit("config", {});
      }),
    );
    const c = connection();
    c.connect(url);
    await until(() => c.hello !== null);
    expect(c.warning).toContain("protocol 3");
  });

  it("reports a dropped connection and reconnects when the proxy comes back", async () => {
    const replay = await startReplay({file: fixture, port: 0, speed: 0});
    const port = Number(new URL(replay.url).port);
    const c = connection();
    c.connect(replay.url);
    await until(() => c.connected);

    await replay.close();
    await until(() => c.status === "disconnected");
    expect(c.wasConnected).toBe(true);

    const again = await startReplay({file: fixture, port, speed: 0});
    cleanups.push(() => again.close());
    await until(() => c.connected, 6000);
  });
});
