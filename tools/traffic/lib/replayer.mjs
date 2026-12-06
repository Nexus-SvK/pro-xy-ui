import http from "node:http";

import {Server} from "socket.io";

import {CLIENT_EVENTS, readSession} from "./session.mjs";

/**
 * Serves a recorded session over socket.io 4, acting like pro-xy-ws-api.
 * Each connecting client gets the session's config, then the recorded events with
 * their original timing scaled by `speed` (0 = as fast as possible).
 * With `loop`, the session repeats and request ids keep increasing.
 */
export async function startReplay({file, port = 8000, host = "127.0.0.1", speed = 1, loop = false, log = () => {}}) {
  const {events} = readSession(file);
  const configIndex = events.findIndex((e) => e.event === "config");
  let config = configIndex === -1 ? {} : events[configIndex].data;
  // Sessions recorded from pro-xy-ws-api 0.1.x have no hello: answer as protocol 2 anyway,
  // since the replay server speaks socket.io 4 like pro-xy-ws-api 1.x.
  const recordedHello = events.find((e) => e.event === "hello")?.data;
  const hello = {...recordedHello, plugin: "pro-xy-ws-api", version: "replay", protocol: 2};
  const traffic = events.filter((e) => e.event !== "config" && e.event !== "hello");
  const maxId = traffic.reduce((max, e) => Math.max(max, e.data?.id ?? 0), 0);

  const httpServer = http.createServer();
  const io = new Server(httpServer, {serveClient: false, cors: {origin: false}});
  const timers = new Set();

  function later(ms, fn) {
    const timer = setTimeout(() => {
      timers.delete(timer);
      fn();
    }, ms);
    timers.add(timer);
  }

  function play(socket, round) {
    if (!socket.connected) {
      return;
    }
    const offset = round * maxId;
    const t0 = traffic[0]?.t ?? 0;
    traffic.forEach((entry, i) => {
      const data = typeof entry.data?.id === "number" ? {...entry.data, id: entry.data.id + offset} : entry.data;
      const send = () => socket.connected && socket.emit(entry.event, data);
      if (speed === 0) {
        later(0, send);
      } else {
        later((entry.t - t0) / speed, send);
      }
      if (loop && i === traffic.length - 1) {
        later(speed === 0 ? 0 : (entry.t - t0) / speed + 500, () => play(socket, round + 1));
      }
    });
    if (traffic.length === 0) {
      log("session has no traffic events");
    }
  }

  io.on("connection", (socket) => {
    log(`client connected (${socket.id})`);
    socket.emit("hello", hello);
    socket.emit("config", config);
    for (const event of CLIENT_EVENTS) {
      socket.on(event, (msg) => {
        log(`client sent "${event}"`);
        if (event === "configupdate") {
          config = {...config, ...msg};
          io.emit("config", config);
        } else if (event === "configreplace") {
          config = msg;
          io.emit("config", config);
        }
        // "kill" is logged only: the replay server keeps running.
      });
    }
    socket.on("disconnect", () => log(`client disconnected (${socket.id})`));
    play(socket, 0);
  });

  await new Promise((resolve, reject) => {
    httpServer.once("error", reject);
    httpServer.listen(port, host, resolve);
  });

  const address = httpServer.address();
  return {
    url: `http://${host}:${address.port}`,
    eventCount: traffic.length,
    async close() {
      for (const timer of timers) {
        clearTimeout(timer);
      }
      await io.close();
    },
  };
}
