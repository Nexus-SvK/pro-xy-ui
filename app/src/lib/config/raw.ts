// The raw config editor's text handling: format, parse with a useful error, diff, and
// what changed that needs more than a config reload.

import {diffLines} from "diff";

import type {ProxyConfig} from "../protocol";

export function formatConfig(config: unknown): string {
  return JSON.stringify(config, null, 2);
}

export type Parsed = {ok: true; config: ProxyConfig} | {ok: false; error: string};

/** Line and column of a character offset, both from 1. */
function lineCol(text: string, offset: number): string {
  const before = text.slice(0, offset);
  const line = before.split("\n").length;
  const col = offset - before.lastIndexOf("\n");
  return `line ${line}, column ${col}`;
}

export function parseConfig(text: string): Parsed {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    // V8: "... at position 123"; newer V8 adds "(line 5 column 3)"; WebKit gives no position.
    const pos = /position (\d+)/.exec(message);
    const where = pos && !/line \d+/.test(message) ? ` (${lineCol(text, Number(pos[1]))})` : "";
    return {ok: false, error: `Invalid JSON: ${message}${where}`};
  }
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return {ok: false, error: "The config must be a JSON object ({ … })."};
  }
  return {ok: true, config: value as ProxyConfig};
}

export interface DiffLine {
  kind: "added" | "removed" | "same";
  text: string;
}

/** Line diff of two configs, both formatted the same way so only real changes show. */
export function diffConfigs(before: unknown, after: unknown): DiffLine[] {
  const lines: DiffLine[] = [];
  for (const part of diffLines(formatConfig(before), formatConfig(after))) {
    const kind = part.added ? "added" : part.removed ? "removed" : "same";
    for (const text of part.value.replace(/\n$/, "").split("\n")) {
      lines.push({kind, text});
    }
  }
  return lines;
}

/** Unchanged lines far from any change are folded, as in a code review. */
export function foldDiff(lines: DiffLine[], context = 3): (DiffLine | {kind: "fold"; count: number})[] {
  const keep = lines.map(() => false);
  lines.forEach((l, i) => {
    if (l.kind !== "same") {
      for (let j = Math.max(0, i - context); j <= Math.min(lines.length - 1, i + context); j++) keep[j] = true;
    }
  });
  const out: (DiffLine | {kind: "fold"; count: number})[] = [];
  let folded = 0;
  lines.forEach((l, i) => {
    if (keep[i]) {
      if (folded) out.push({kind: "fold", count: folded});
      folded = 0;
      out.push(l);
    } else {
      folded++;
    }
  });
  if (folded) out.push({kind: "fold", count: folded});
  return out;
}

export interface ConfigChanges {
  any: boolean;
  /** pro-xy loads plugins only when it starts. */
  plugins: boolean;
  /** pro-xy restarts its server on the new port by itself. */
  port: boolean;
}

export function changesBetween(before: ProxyConfig, after: ProxyConfig): ConfigChanges {
  return {
    any: formatConfig(before) !== formatConfig(after),
    plugins: JSON.stringify(before.plugins ?? null) !== JSON.stringify(after.plugins ?? null),
    port: (before.port ?? 8000) !== (after.port ?? 8000),
  };
}
