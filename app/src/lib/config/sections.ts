// Plugin sections of the pro-xy config, and the edits the config views make to them.
// Every edit returns a new config (the input is never changed); the views send it to
// pro-xy with `configreplace`, which writes ~/.pro-xyrc.json and echoes it back.

import type {ProxyConfig} from "../protocol";

/** Same list and order as the default config in core/src/config.rs (checked by a test). */
export const RECOMMENDED_PLUGINS = [
  "pro-xy-header-replace",
  "pro-xy-cookie-replace",
  "pro-xy-url-replace",
  "pro-xy-ws-api",
  "pro-xy-delay",
  "pro-xy-auto-responder",
];

export interface UrlReplace {
  name?: string;
  pattern: string;
  replacement: string;
  disabled?: boolean;
}

export interface DelayRule {
  urlPattern: string;
  delay: number;
  disabled?: boolean;
}

export interface AutoResponse {
  urlPattern: string;
  /** Matches any method when empty. */
  method?: string;
  status?: number;
  headers?: Record<string, string | string[]>;
  /** File to answer with: absolute, or relative to ~/.auto-respond. */
  target: string;
  disabled?: boolean;
  [other: string]: unknown;
}

/** The list-shaped plugin sections the views edit. */
export interface SectionSpec {
  plugin: string;
  /** The array inside the section. */
  items: string;
  title: string;
  docs: string;
}

export const URL_REPLACE: SectionSpec = {
  plugin: "pro-xy-url-replace",
  items: "replaces",
  title: "URL replace",
  docs: "https://github.com/Nexus-SvK/pro-xy-url-replace",
};

export const DELAY: SectionSpec = {
  plugin: "pro-xy-delay",
  items: "rules",
  title: "Delay",
  docs: "https://github.com/Nexus-SvK/pro-xy-delay",
};

export const AUTO_RESPONDER: SectionSpec = {
  plugin: "pro-xy-auto-responder",
  items: "responses",
  title: "Auto responder",
  docs: "https://github.com/adros/pro-xy-auto-responder",
};

export type Item = Record<string, unknown>;

export interface SectionView {
  /** The section isn't in the config at all. */
  missing: boolean;
  disabled: boolean;
  items: Item[];
  /** The plugin isn't in "plugins", so the section has no effect. */
  notLoaded: boolean;
}

function isObject(v: unknown): v is Record<string, unknown> {
  return !!v && typeof v === "object" && !Array.isArray(v);
}

export function readSection(config: ProxyConfig | null | undefined, spec: SectionSpec): SectionView {
  const section = config?.[spec.plugin];
  const plugins = Array.isArray(config?.plugins) ? config!.plugins : [];
  const notLoaded = !!config && !plugins.includes(spec.plugin);
  if (!isObject(section)) {
    return {missing: true, disabled: false, items: [], notLoaded};
  }
  const raw = section[spec.items];
  return {
    missing: false,
    disabled: !!section.disabled,
    items: Array.isArray(raw) ? raw.filter(isObject) : [],
    notLoaded,
  };
}

/** Applies `change` to a copy of the section (created if missing). */
function editSection(config: ProxyConfig, spec: SectionSpec, change: (section: Record<string, unknown>, items: Item[]) => void): ProxyConfig {
  const next = structuredClone(config) as ProxyConfig;
  const section = isObject(next[spec.plugin]) ? (next[spec.plugin] as Record<string, unknown>) : {disabled: false};
  if (!Array.isArray(section[spec.items])) {
    section[spec.items] = [];
  }
  change(section, section[spec.items] as Item[]);
  next[spec.plugin] = section;
  return next;
}

export const addEmptySection = (config: ProxyConfig, spec: SectionSpec) => editSection(config, spec, () => {});

export const setSectionDisabled = (config: ProxyConfig, spec: SectionSpec, disabled: boolean) =>
  editSection(config, spec, (section) => {
    section.disabled = disabled;
  });

export const setItemDisabled = (config: ProxyConfig, spec: SectionSpec, index: number, disabled: boolean) =>
  editSection(config, spec, (_, items) => {
    if (items[index]) {
      items[index] = {...items[index], disabled};
    }
  });

export const addItem = (config: ProxyConfig, spec: SectionSpec, item: Item, at?: number) =>
  editSection(config, spec, (_, items) => {
    items.splice(at ?? items.length, 0, item);
  });

export const replaceItem = (config: ProxyConfig, spec: SectionSpec, index: number, item: Item) =>
  editSection(config, spec, (_, items) => {
    if (index >= 0 && index < items.length) {
      items[index] = item;
    }
  });

export const removeItem = (config: ProxyConfig, spec: SectionSpec, index: number) =>
  editSection(config, spec, (_, items) => {
    items.splice(index, 1);
  });

export const moveItem = (config: ProxyConfig, spec: SectionSpec, index: number, by: -1 | 1) =>
  editSection(config, spec, (_, items) => {
    const to = index + by;
    if (index >= 0 && to >= 0 && to < items.length) {
      [items[index], items[to]] = [items[to], items[index]];
    }
  });

/** Plugins as recommended: same list and order. */
export function pluginsMatch(config: ProxyConfig | null | undefined): boolean {
  const plugins = config?.plugins;
  return Array.isArray(plugins) && plugins.length === RECOMMENDED_PLUGINS.length && plugins.every((p, i) => p === RECOMMENDED_PLUGINS[i]);
}

/** Why a regular expression is invalid, or null. */
export function regexError(pattern: string): string | null {
  if (!pattern) {
    return "Required";
  }
  try {
    new RegExp(pattern);
    return null;
  } catch (e) {
    return e instanceof Error ? e.message.replace(/^Invalid regular expression: /, "") : String(e);
  }
}
