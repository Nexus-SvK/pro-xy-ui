import {createRequire} from "node:module";

import {PROXY_EVENTS, SessionWriter} from "./session.mjs";

const require = createRequire(import.meta.url);

/**
 * Socket.io client per protocol:
 *  - v2: talks to today's pro-xy-ws-api (socket.io 1.x server, Engine.IO 3)
 *  - v4: talks to the upgraded pro-xy-ws-api and to replay.mjs
 */
function loadClient(protocol) {
  if (protocol === "v2") {
    return require("socket.io-client-v2");
  }
  if (protocol === "v4") {
    return require("socket.io-client").io;
  }
  throw new Error(`Unknown protocol "${protocol}" (use v2 or v4)`);
}

/**
 * Connects to a pro-xy socket and writes every proxy event to `out`.
 * Resolves with {stop, connected, writer}; call stop() to close the socket and the file.
 */
export function startRecording({url, out, protocol = "v4", token, log = () => {}}) {
  const io = loadClient(protocol);
  const writer = new SessionWriter(out, {source: url, protocol, startedAt: new Date().toISOString()});
  // socket.io 4 sends the token in the handshake; socket.io 2 can only send it as a query parameter
  const auth = token ? (protocol === "v4" ? {auth: {token}} : {query: {token}}) : {};
  const socket = io(url, {transports: ["websocket"], reconnection: true, forceNew: true, ...auth});

  const connected = new Promise((resolve, reject) => {
    socket.once("connect", resolve);
    socket.once("connect_error", (err) => reject(new Error(`Cannot connect to ${url}: ${err.message ?? err}`)));
  });

  socket.on("connect", () => log(`connected to ${url}`));
  socket.on("disconnect", (reason) => log(`disconnected: ${reason}`));
  for (const event of PROXY_EVENTS) {
    socket.on(event, (data) => writer.write(event, data));
  }

  async function stop() {
    socket.close();
    await writer.close();
    return writer.counts;
  }

  return {stop, connected, writer, socket};
}
