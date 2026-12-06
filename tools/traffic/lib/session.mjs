// Session file format (JSONL, one object per line):
//   line 1:  {"meta": {format, version, source, protocol, startedAt}}
//   then:    {"t": <ms since start>, "event": <socket event name>, "data": <payload>}
// Binary payloads (body chunks) are stored as {"$b64": "<base64>"}.

import fs from "node:fs";

export const FORMAT = "pro-xy-session";
export const VERSION = 1;

/** The socket events the proxy sends to the UI, in protocol order. */
export const PROXY_EVENTS = [
  "hello", // pro-xy-ws-api 1.x only: {plugin, version, protocol}
  "config",
  "request",
  "response",
  "request-body-chunk",
  "response-body-chunk",
  "request-body-end",
  "response-body-end",
];

/** The socket events the UI sends to the proxy. */
export const CLIENT_EVENTS = ["configupdate", "configreplace", "kill"];

export function encode(value) {
  if (Buffer.isBuffer(value)) {
    return {$b64: value.toString("base64")};
  }
  if (value instanceof ArrayBuffer) {
    return {$b64: Buffer.from(value).toString("base64")};
  }
  if (ArrayBuffer.isView(value)) {
    return {$b64: Buffer.from(value.buffer, value.byteOffset, value.byteLength).toString("base64")};
  }
  if (Array.isArray(value)) {
    return value.map(encode);
  }
  if (value && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, encode(v)]));
  }
  return value;
}

export function decode(value) {
  if (Array.isArray(value)) {
    return value.map(decode);
  }
  if (value && typeof value === "object") {
    const keys = Object.keys(value);
    if (keys.length === 1 && keys[0] === "$b64" && typeof value.$b64 === "string") {
      return Buffer.from(value.$b64, "base64");
    }
    return Object.fromEntries(keys.map((k) => [k, decode(value[k])]));
  }
  return value;
}

export class SessionWriter {
  constructor(file, meta) {
    this.stream = fs.createWriteStream(file, {flags: "w"});
    this.start = performance.now();
    this.counts = {};
    this.stream.write(JSON.stringify({meta: {format: FORMAT, version: VERSION, ...meta}}) + "\n");
  }

  write(event, data) {
    const t = Math.round(performance.now() - this.start);
    this.counts[event] = (this.counts[event] ?? 0) + 1;
    this.stream.write(JSON.stringify({t, event, data: encode(data)}) + "\n");
  }

  close() {
    return new Promise((resolve) => this.stream.end(resolve));
  }
}

export function readSession(file) {
  const lines = fs.readFileSync(file, "utf8").split("\n").filter(Boolean);
  if (lines.length === 0) {
    throw new Error(`${file} is empty`);
  }
  const first = JSON.parse(lines[0]);
  if (first.meta?.format !== FORMAT) {
    throw new Error(`${file} is not a ${FORMAT} file`);
  }
  if (first.meta.version > VERSION) {
    throw new Error(`${file} uses format version ${first.meta.version}; this tool reads up to ${VERSION}`);
  }
  const events = lines.slice(1).map((line, i) => {
    const entry = JSON.parse(line);
    if (typeof entry.t !== "number" || typeof entry.event !== "string") {
      throw new Error(`${file}:${i + 2}: expected {t, event, data}`);
    }
    return {t: entry.t, event: entry.event, data: decode(entry.data)};
  });
  return {meta: first.meta, events};
}
