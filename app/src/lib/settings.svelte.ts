// UI settings remembered between runs (localStorage, like the legacy app).

const KEY = "pro-xy-ui.settings.v1";

export interface Settings {
  /** Path to the pro-xy executable; empty = look it up on PATH. */
  proxyPath: string;
  /** Last remote proxy URL used with "Connect to remote". */
  remoteUrl: string;
  logLines: number;
  logIntervalSeconds: number;
}

export const DEFAULT_SETTINGS: Settings = {
  proxyPath: "",
  remoteUrl: "",
  logLines: 100,
  logIntervalSeconds: 3,
};

function load(): Settings {
  try {
    const saved = JSON.parse(globalThis.localStorage?.getItem(KEY) ?? "{}");
    return {...DEFAULT_SETTINGS, ...saved};
  } catch {
    return {...DEFAULT_SETTINGS};
  }
}

export const settings: Settings = $state(load());

export function saveSettings(): void {
  globalThis.localStorage?.setItem(KEY, JSON.stringify($state.snapshot(settings)));
}
