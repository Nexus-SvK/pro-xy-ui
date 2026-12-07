// UI settings remembered between runs (localStorage, like the legacy app).

import {COLUMN_IDS, DEFAULT_COLUMNS, DEFAULT_WIDTHS, type ColumnId} from "./traffic/columns";

const KEY = "pro-xy-ui.settings.v1";

export interface Settings {
  /** Path to the pro-xy executable; empty = look it up on PATH. */
  proxyPath: string;
  /** Last remote proxy URL used with "Connect to remote". */
  remoteUrl: string;
  logLines: number;
  logIntervalSeconds: number;

  // Traffic (#3, #15)
  maxRows: number;
  /** KB kept per body. */
  bodyLimitKb: number;
  urlPattern: string;
  replacedOnly: boolean;
  columns: Record<ColumnId, boolean>;
  columnWidths: Record<ColumnId, number>;
  /** Share of the window width taken by the request list. */
  splitFraction: number;
  rightView: RightView;
  /** The plugins list (JSON) the user chose to keep despite the recommendation. */
  keptPlugins: string;
  /** The composer's text, kept between runs. */
  composerText: string;
  checkUpdates: boolean;
  lastUpdateCheck: number;
  /** A release the user dismissed the notice for. */
  dismissedVersion: string;
}

export const RIGHT_VIEWS = ["inspector", "composer", "urlReplace", "autoResponder", "delay", "config", "logs"] as const;
export type RightView = (typeof RIGHT_VIEWS)[number];

export const DEFAULT_SETTINGS: Settings = {
  proxyPath: "",
  remoteUrl: "",
  logLines: 100,
  logIntervalSeconds: 3,
  maxRows: 1000,
  bodyLimitKb: 1024,
  urlPattern: "",
  replacedOnly: false,
  columns: {...DEFAULT_COLUMNS},
  columnWidths: {...DEFAULT_WIDTHS},
  splitFraction: 0.5,
  rightView: "inspector",
  keptPlugins: "",
  composerText: "",
  checkUpdates: true,
  lastUpdateCheck: 0,
  dismissedVersion: "",
};

function record<T>(defaults: Record<ColumnId, T>, saved: unknown, valid: (v: unknown) => v is T): Record<ColumnId, T> {
  const out = {...defaults};
  if (saved && typeof saved === "object") {
    for (const id of COLUMN_IDS) {
      const v = (saved as Record<string, unknown>)[id];
      if (valid(v)) {
        out[id] = v;
      }
    }
  }
  return out;
}

const isBool = (v: unknown): v is boolean => typeof v === "boolean";
const isWidth = (v: unknown): v is number => typeof v === "number" && v >= 30 && v <= 2000;

export function parseSettings(json: string | null): Settings {
  let saved: Partial<Settings> = {};
  try {
    const parsed = JSON.parse(json ?? "{}");
    if (parsed && typeof parsed === "object") {
      saved = parsed;
    }
  } catch {
    // keep defaults
  }
  const s: Settings = {...DEFAULT_SETTINGS, ...saved};
  s.columns = record(DEFAULT_COLUMNS, saved.columns, isBool);
  s.columnWidths = record(DEFAULT_WIDTHS, saved.columnWidths, isWidth);
  if (!(s.splitFraction >= 0.15 && s.splitFraction <= 0.85)) {
    s.splitFraction = DEFAULT_SETTINGS.splitFraction;
  }
  if (!RIGHT_VIEWS.includes(s.rightView)) {
    s.rightView = "inspector";
  }
  return s;
}

export const settings: Settings = $state(parseSettings(globalThis.localStorage?.getItem(KEY) ?? null));

export function saveSettings(): void {
  globalThis.localStorage?.setItem(KEY, JSON.stringify($state.snapshot(settings)));
}
