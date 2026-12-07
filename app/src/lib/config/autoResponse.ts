// "Save as auto response": a captured response turned into an auto-responder rule and a file.

import {headerValue} from "../traffic/http";
import type {Exchange} from "../traffic/store.svelte";
import type {AutoResponse} from "./sections";

/** Headers that describe the transfer rather than the content: Node sets them itself. */
const DROP_HEADERS = new Set([
  "content-length",
  "content-encoding", // the saved body is decoded
  "transfer-encoding",
  "connection",
  "keep-alive",
  "date",
  "x-pro-xy-auto-response",
  "x-pro-xy-delay",
]);

export function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function extensionFor(contentType: string): string {
  if (contentType.includes("json")) return "json";
  if (contentType.includes("html")) return "html";
  if (contentType.includes("xml")) return "xml";
  if (contentType.includes("javascript")) return "js";
  if (contentType.includes("css")) return "css";
  return "txt";
}

const pad = (n: number) => String(n).padStart(2, "0");

/** "users_42_20261207_143005.json": the last two path parts and a timestamp, as the legacy app named them. */
export function fileNameFor(url: string, contentType: string, now: Date): string {
  let path = url;
  try {
    path = new URL(url).pathname;
  } catch {
    // keep the raw text
  }
  const parts = path.replace(/\/$/, "").split("/").filter(Boolean).slice(-2);
  const base = (parts.join("_") || "root").replace(/[^A-Za-z0-9._-]/g, "_").slice(0, 80);
  const stamp = `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}_${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`;
  return `${base}_${stamp}.${extensionFor(contentType)}`;
}

/** Why this exchange can't be saved as an auto response, or null. */
export function cannotSave(ex: Exchange): string | null {
  if (ex.res.state !== "done") return "The response hasn't finished yet.";
  if (ex.res.text === null) return "The response body is binary; the app keeps only text bodies.";
  if (ex.res.cutByApp || ex.res.cutByProxy) return "Only the start of the response body was kept (body limit).";
  if (ex.res.aborted) return "The response was aborted.";
  return null;
}

export function autoResponseFor(ex: Exchange, now = new Date()): {rule: AutoResponse; fileName: string; body: string} {
  const headers: Record<string, string | string[]> = {};
  for (const [name, value] of Object.entries(ex.resHeaders ?? {})) {
    if (value === undefined || DROP_HEADERS.has(name.toLowerCase())) continue;
    headers[name] = Array.isArray(value) ? value.map(String) : String(value);
  }
  const fileName = fileNameFor(ex.url, ex.contentType || (headerValue(ex.resHeaders, "content-type") ?? ""), now);
  return {
    rule: {
      urlPattern: `^${escapeRegExp(ex.url)}$`,
      method: ex.method,
      status: ex.status ?? 200,
      headers,
      target: fileName,
      disabled: false,
    },
    fileName,
    body: ex.res.text ?? "",
  };
}
