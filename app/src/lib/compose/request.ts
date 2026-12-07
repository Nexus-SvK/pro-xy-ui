// The composer's text format, as in the legacy app:
//   METHOD URL
//   name: value
//   …
//   (blank line)
//   body

import {bodyText} from "../traffic/http";
import type {Exchange} from "../traffic/store.svelte";

export interface Outgoing {
  method: string;
  url: string;
  headers: [string, string][];
  body: string;
}

export const SAMPLE_REQUEST = 'POST http://httpbin.org/post\ncontent-type: application/json\naccept: */*\n\n{"sample": 1}';

const TOKEN = /^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/;

export type ParseResult = {ok: true; request: Outgoing} | {ok: false; error: string; line: number};

export function parseRequest(text: string): ParseResult {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  const first = lines[0].trim();
  if (!first) {
    return {ok: false, error: "The first line needs a method and a URL, like: GET http://example.com/", line: 1};
  }
  const space = first.search(/\s/);
  const method = space < 0 ? first : first.slice(0, space);
  const url = space < 0 ? "" : first.slice(space).trim();
  if (!TOKEN.test(method)) {
    return {ok: false, error: `"${method}" is not a valid method`, line: 1};
  }
  if (!url) {
    return {ok: false, error: "The first line needs a URL after the method", line: 1};
  }
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return {ok: false, error: `"${url}" is not an absolute URL`, line: 1};
  }
  if (parsed.protocol !== "http:") {
    return {ok: false, error: "Only http:// URLs: pro-xy doesn't tunnel HTTPS", line: 1};
  }

  const headers: [string, string][] = [];
  let i = 1;
  for (; i < lines.length && lines[i].trim() !== ""; i++) {
    const line = lines[i];
    const colon = line.indexOf(":");
    const name = (colon < 0 ? line : line.slice(0, colon)).trim();
    if (colon < 0 || !TOKEN.test(name)) {
      return {ok: false, error: `"${line.trim()}" is not a header line (name: value)`, line: i + 1};
    }
    headers.push([name, line.slice(colon + 1).trim()]);
  }
  const body = i < lines.length ? lines.slice(i + 1).join("\n") : "";
  return {ok: true, request: {method: method.toUpperCase(), url, headers, body}};
}

function headerPairs(headers: Exchange["reqHeaders"]): [string, string][] {
  const pairs: [string, string][] = [];
  for (const [name, value] of Object.entries(headers ?? {})) {
    if (value === undefined || value === null) continue;
    for (const v of Array.isArray(value) ? value : [value]) pairs.push([name, String(v)]);
  }
  return pairs;
}

/** Headers left out of composer text: pro-xy's own, and ones the HTTP client sets from the
 *  URL and body (a captured Host would be wrong once the URL is edited). */
const LEAVE_OUT = new Set(["x-pro-xy-url-replace", "x-pro-xy-delay", "host", "content-length", "transfer-encoding", "connection", "keep-alive", "proxy-connection"]);

/** A captured request in composer format; the original URL when pro-xy replaced it. */
export function composerText(ex: Exchange): string {
  const url = ex.origUrl ?? ex.url;
  const headers = headerPairs(ex.reqHeaders)
    .filter(([n]) => !LEAVE_OUT.has(n.toLowerCase()))
    .map(([n, v]) => `${n}: ${v}`);
  return `${ex.method} ${url}\n${headers.join("\n")}\n\n${bodyText(ex.req)}`;
}

/** Why an exchange can't be replayed exactly, or null. */
export function cannotReplay(ex: Exchange): string | null {
  const url = ex.origUrl ?? ex.url;
  if (!url.startsWith("http://")) return "Only http:// requests can be replayed through pro-xy.";
  if (ex.req.state !== "done") return "The request body hasn't arrived yet.";
  if (ex.req.text === null) return "The request body is binary; the app keeps only text bodies.";
  if (ex.req.cutByApp || ex.req.cutByProxy) return "Only the start of the request body was kept (body limit).";
  return null;
}

/** The captured request, as sent by the browser (before pro-xy's replace). */
export function replayRequest(ex: Exchange): Outgoing {
  const parsed = parseRequest(composerText(ex));
  if (!parsed.ok) {
    throw new Error(parsed.error);
  }
  // Keep the body exactly, even if it starts with blank lines.
  return {...parsed.request, body: ex.req.text ?? ""};
}
