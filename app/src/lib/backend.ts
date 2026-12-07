// Calls into the Rust side (src-tauri/src/lib.rs). Outside Tauri (a plain browser
// during UI work, or tests) these fail with a clear message instead of crashing.

import {invoke} from "@tauri-apps/api/core";

export interface ConfigSummary {
  path: string;
  exists: boolean;
  port: number;
  token: string | null;
  hasWsApi: boolean;
  error: string | null;
}

export interface Started {
  pid: number;
  path: string;
}

export interface LogTail {
  path: string;
  lines: string[] | null;
}

export interface ComposedAnswer {
  status: number;
  headers: [string, string][];
  bodyBase64: string;
  truncated: boolean;
  millis: number;
}

export function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!inTauri()) {
    throw new Error(`"${command}" needs the desktop app (running in a plain browser)`);
  }
  return invoke<T>(command, args);
}

export const backend = {
  configSummary: () => call<ConfigSummary>("config_summary"),
  createDefaultConfig: () => call<ConfigSummary>("create_default_config"),
  startProxy: (proxyPath: string | null) => call<Started>("start_proxy", {proxyPath}),
  portListening: (port: number) => call<boolean>("port_listening", {port}),
  readLog: (lines: number) => call<LogTail>("read_log", {lines}),
  defaultConfig: () => call<Record<string, unknown>>("default_config"),
  /** Returns the file name used (a suffix is added if the name is taken). */
  saveAutoResponse: (name: string, contents: string) => call<string>("save_auto_response", {name, contents}),
  openAutoResponse: (target: string) => call<void>("open_auto_response", {target}),
  deleteAutoResponse: (target: string) => call<boolean>("delete_auto_response", {target}),
  sendRequest: (request: {method: string; url: string; headers: [string, string][]; body: string}, proxyUrl: string, bodyLimit: number) =>
    call<ComposedAnswer>("send_request", {request, proxyUrl, bodyLimit}),
  whichProxy: (proxyPath: string | null) => call<string>("which_proxy", {proxyPath}),
  openInSystem: (what: "config" | "log" | "autoRespond") => call<void>("open_in_system", {what}),
  appVersion: async () => {
    const {getVersion} = await import("@tauri-apps/api/app");
    return getVersion();
  },
};

/** Opens a web page in the system browser (in a plain browser: a new tab). */
export async function openUrl(url: string): Promise<void> {
  if (inTauri()) {
    const {openUrl} = await import("@tauri-apps/plugin-opener");
    await openUrl(url);
  } else {
    window.open(url, "_blank", "noopener");
  }
}

export async function setWindowTitle(title: string): Promise<void> {
  document.title = title;
  if (inTauri()) {
    const {getCurrentWindow} = await import("@tauri-apps/api/window");
    await getCurrentWindow().setTitle(title);
  }
}
