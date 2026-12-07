// Small HTTP helpers for showing captured traffic.

import type {Headers} from "../protocol";

const STATUS_TEXT: Record<number, string> = {
  100: "Continue", 101: "Switching Protocols", 102: "Processing", 103: "Early Hints",
  200: "OK", 201: "Created", 202: "Accepted", 203: "Non-Authoritative Information", 204: "No Content",
  205: "Reset Content", 206: "Partial Content", 207: "Multi-Status", 208: "Already Reported", 226: "IM Used",
  300: "Multiple Choices", 301: "Moved Permanently", 302: "Found", 303: "See Other", 304: "Not Modified",
  305: "Use Proxy", 307: "Temporary Redirect", 308: "Permanent Redirect",
  400: "Bad Request", 401: "Unauthorized", 402: "Payment Required", 403: "Forbidden", 404: "Not Found",
  405: "Method Not Allowed", 406: "Not Acceptable", 407: "Proxy Authentication Required", 408: "Request Timeout",
  409: "Conflict", 410: "Gone", 411: "Length Required", 412: "Precondition Failed", 413: "Payload Too Large",
  414: "URI Too Long", 415: "Unsupported Media Type", 416: "Range Not Satisfiable", 417: "Expectation Failed",
  418: "I'm a Teapot", 421: "Misdirected Request", 422: "Unprocessable Entity", 423: "Locked",
  424: "Failed Dependency", 425: "Too Early", 426: "Upgrade Required", 428: "Precondition Required",
  429: "Too Many Requests", 431: "Request Header Fields Too Large", 451: "Unavailable For Legal Reasons",
  500: "Internal Server Error", 501: "Not Implemented", 502: "Bad Gateway", 503: "Service Unavailable",
  504: "Gateway Timeout", 505: "HTTP Version Not Supported", 506: "Variant Also Negotiates",
  507: "Insufficient Storage", 508: "Loop Detected", 510: "Not Extended", 511: "Network Authentication Required",
};

/** "404 Not Found", or "" before the response arrives. */
export function statusLine(code: number | undefined): string {
  if (!code) {
    return "";
  }
  const text = STATUS_TEXT[code];
  return text ? `${code} ${text}` : String(code);
}

/** A header's value as one string (repeated headers joined with ", "), looked up case-insensitively. */
export function headerValue(headers: Headers | undefined, name: string): string | undefined {
  if (!headers) {
    return undefined;
  }
  const lower = name.toLowerCase();
  const key = lower in headers ? lower : Object.keys(headers).find((k) => k.toLowerCase() === lower);
  const value = key === undefined ? undefined : headers[key];
  if (value === undefined || value === null) {
    return undefined;
  }
  return Array.isArray(value) ? value.join(", ") : String(value);
}

/** The media type without parameters, lower case: "application/json". */
export function mediaType(headers: Headers | undefined): string {
  return (headerValue(headers, "content-type") ?? "").split(";")[0].trim().toLowerCase();
}

/** The charset parameter of content-type, if any. */
export function charsetOf(headers: Headers | undefined): string | undefined {
  const match = /;\s*charset\s*=\s*"?([^";\s]+)/i.exec(headerValue(headers, "content-type") ?? "");
  return match?.[1];
}

/** "name: value" lines; repeated headers (set-cookie) get one line per value. */
export function headersText(headers: Headers | undefined): string {
  if (!headers) {
    return "";
  }
  const lines: string[] = [];
  for (const [name, value] of Object.entries(headers)) {
    if (value === undefined || value === null) {
      continue;
    }
    for (const v of Array.isArray(value) ? value : [value]) {
      lines.push(`${name}: ${v}`);
    }
  }
  return lines.join("\n");
}

/** Host (with port) and path (with query) of a URL; a URL that can't be parsed is all path. */
export function splitUrl(url: string): {host: string; path: string} {
  try {
    const u = new URL(url);
    return {host: u.host, path: u.pathname + u.search};
  } catch {
    return {host: "", path: url};
  }
}

/** 1536 -> "1.5 KB". */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

/** Body text for copying: the decoded text, or a note for binary and unfinished bodies. */
export function bodyText(body: {state: string; text: string | null; bytes: number}): string {
  if (body.state !== "done") {
    return "";
  }
  return body.text ?? `(binary, ${body.bytes} bytes)`;
}
