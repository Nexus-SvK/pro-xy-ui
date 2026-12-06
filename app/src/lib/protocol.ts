// The pro-xy-ws-api socket protocol, version 2 (pro-xy-ws-api 1.x).
// See https://github.com/Nexus-SvK/pro-xy-ws-api#protocol-version-2

export const PROTOCOL_VERSION = 2;

export const UPGRADE_HINT = "npm i -g github:Nexus-SvK/pro-xy-ws-api#v1.0.0";

export interface Hello {
  plugin: string;
  version: string;
  protocol: number;
}

export type Headers = Record<string, string | string[] | number | undefined>;

/** The pro-xy config as the plugin sends it; only the fields the UI reads are typed. */
export interface ProxyConfig {
  port?: number;
  plugins?: string[];
  "pro-xy-url-replace"?: {
    disabled?: boolean;
    replaces?: { name?: string; pattern?: string; replacement?: string; disabled?: boolean }[];
  };
  [section: string]: unknown;
}

export interface RequestEvent {
  id: number;
  url: string;
  origUrl?: string;
  method: string;
  headers: Headers;
}

export interface ResponseEvent {
  id: number;
  statusCode: number;
  headers: Headers;
}

export interface BodyChunkEvent {
  id: number;
  chunk: ArrayBuffer | Uint8Array;
}

export interface BodyEndEvent {
  id: number;
  bytes?: number;
  truncated?: boolean;
  aborted?: boolean;
}

/** Traffic events the proxy sends, by socket event name. */
export interface TrafficEvents {
  request: RequestEvent;
  response: ResponseEvent;
  "request-body-chunk": BodyChunkEvent;
  "response-body-chunk": BodyChunkEvent;
  "request-body-end": BodyEndEvent;
  "response-body-end": BodyEndEvent;
}

export const TRAFFIC_EVENTS = [
  "request",
  "response",
  "request-body-chunk",
  "response-body-chunk",
  "request-body-end",
  "response-body-end",
] as const satisfies readonly (keyof TrafficEvents)[];
