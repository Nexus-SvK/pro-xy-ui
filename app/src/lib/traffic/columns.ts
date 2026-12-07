// The request list's columns.

import type {Exchange} from "./store.svelte";
import {formatBytes, headerValue} from "./http";

export const COLUMN_IDS = ["method", "status", "host", "path", "type", "size", "time", "flags"] as const;
export type ColumnId = (typeof COLUMN_IDS)[number];

export const COLUMN_LABELS: Record<ColumnId, string> = {
  method: "Method",
  status: "Status",
  host: "Host",
  path: "Path",
  type: "Content type",
  size: "Size",
  time: "Time",
  flags: "Flags",
};

/** The legacy app's columns are on by default; size and time are new and off. */
export const DEFAULT_COLUMNS: Record<ColumnId, boolean> = {
  method: true,
  status: true,
  host: true,
  path: true,
  type: true,
  size: false,
  time: false,
  flags: true,
};

export const DEFAULT_WIDTHS: Record<ColumnId, number> = {
  method: 70,
  status: 60,
  host: 160,
  path: 320,
  type: 140,
  size: 80,
  time: 70,
  flags: 70,
};

export interface Flag {
  icon: string;
  title: string;
}

/** Icons for what pro-xy's plugins did to the request, as in the legacy app's flags column. */
export function flagsOf(ex: Exchange): Flag[] {
  const flags: Flag[] = [];
  if (ex.origUrl) {
    flags.push({icon: "⇄", title: `Replaced: ${ex.origUrl}`});
  }
  const delay = headerValue(ex.resHeaders, "x-pro-xy-delay") ?? headerValue(ex.reqHeaders, "x-pro-xy-delay");
  if (delay) {
    flags.push({icon: "⏱", title: `Delayed: ${delay} ms`});
  }
  const auto = headerValue(ex.resHeaders, "x-pro-xy-auto-response");
  if (auto) {
    flags.push({icon: "↩", title: `Auto responded: ${auto}`});
  }
  if (ex.res.cutByApp || ex.res.cutByProxy || ex.req.cutByApp || ex.req.cutByProxy) {
    flags.push({icon: "✂", title: "Body cut: only its start is shown"});
  }
  return flags;
}

export function cellText(ex: Exchange, id: ColumnId): string {
  switch (id) {
    case "method":
      return ex.method;
    case "status":
      return ex.status ? String(ex.status) : "…";
    case "host":
      return ex.host;
    case "path":
      return ex.path;
    case "type":
      return ex.contentType;
    case "size":
      return ex.res.state === "done" ? formatBytes(ex.res.bytes) : "";
    case "time":
      return ex.finishedAt ? `${ex.finishedAt - ex.startedAt} ms` : "";
    case "flags":
      return flagsOf(ex)
        .map((f) => f.icon)
        .join(" ");
  }
}
