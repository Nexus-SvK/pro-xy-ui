// The socket connection to pro-xy (pro-xy-ws-api). Independent of Tauri, so it runs in
// tests against tools/traffic's replay server.

import {io, type Socket} from "socket.io-client";

import {
  PROTOCOL_VERSION,
  TRAFFIC_EVENTS,
  UPGRADE_HINT,
  type Hello,
  type ProxyConfig,
  type TrafficEvents,
} from "./protocol";

export type Status = "idle" | "connecting" | "connected" | "disconnected" | "refused";

export interface LogEntry {
  time: Date;
  text: string;
}

type TrafficHandler<K extends keyof TrafficEvents> = (event: TrafficEvents[K]) => void;

const MAX_LOG = 50;

export interface ConnectionOptions {
  /** Answers "is something listening on this port?" for better error messages (Tauri only). */
  portListening?: (port: number) => Promise<boolean>;
  /** Max delay between reconnect attempts, ms. */
  reconnectDelayMax?: number;
}

export class Connection {
  status: Status = $state("idle");
  url = $state("");
  hello: Hello | null = $state(null);
  config: ProxyConfig | null = $state(null);
  /** Counts config messages; a save is confirmed when the next one arrives. */
  configCount = $state(0);
  /** Why the last attempt failed, phrased for the user; null while connected. */
  problem: string | null = $state(null);
  /** Protocol mismatch etc.: shown while connected. */
  warning: string | null = $state(null);
  log: LogEntry[] = $state([]);
  /** True once connected at least once since connect() was called. */
  wasConnected = $state(false);

  #socket: Socket | null = null;
  #handlers = new Map<keyof TrafficEvents, Set<(event: never) => void>>();
  #options: ConnectionOptions;
  #failures = 0;

  constructor(options: ConnectionOptions = {}) {
    this.#options = options;
  }

  get connected(): boolean {
    return this.status === "connected";
  }

  #note(text: string): void {
    this.log = [...this.log.slice(-(MAX_LOG - 1)), {time: new Date(), text}];
  }

  /** Subscribes to a traffic event; returns an unsubscribe function. */
  on<K extends keyof TrafficEvents>(event: K, handler: TrafficHandler<K>): () => void {
    let set = this.#handlers.get(event);
    if (!set) {
      set = new Set();
      this.#handlers.set(event, set);
    }
    set.add(handler as (event: never) => void);
    return () => set.delete(handler as (event: never) => void);
  }

  connect(url: string, token?: string | null): void {
    this.disconnect();
    this.url = url;
    this.status = "connecting";
    this.problem = null;
    this.warning = null;
    this.wasConnected = false;
    this.#failures = 0;
    this.#note(`connecting to ${url}`);

    const socket = io(url, {
      transports: ["websocket"],
      auth: token ? {token} : undefined,
      reconnection: true,
      reconnectionDelay: 1000,
      reconnectionDelayMax: this.#options.reconnectDelayMax ?? 5000,
      forceNew: true,
    });
    this.#socket = socket;

    socket.on("connect", () => {
      this.status = "connected";
      this.problem = null;
      this.wasConnected = true;
      this.#failures = 0;
      this.#note("connected");
    });

    socket.on("hello", (hello: Hello) => {
      this.hello = hello;
      this.warning =
        hello.protocol === PROTOCOL_VERSION
          ? null
          : `The proxy speaks protocol ${hello.protocol}; this app expects ${PROTOCOL_VERSION}. Some features may not work.`;
      this.#note(`${hello.plugin} ${hello.version} (protocol ${hello.protocol})`);
    });

    socket.on("config", (config: ProxyConfig) => {
      this.config = config;
      this.configCount++;
      this.#note("config received");
    });

    socket.on("disconnect", (reason) => {
      if (this.#socket !== socket) {
        return;
      }
      this.status = "disconnected";
      this.#note(`disconnected: ${reason}`);
    });

    socket.on("connect_error", (err: Error) => {
      if (this.#socket !== socket) {
        return;
      }
      this.#failures += 1;
      void this.#explain(url, err, socket.active);
    });

    for (const event of TRAFFIC_EVENTS) {
      socket.on(event, (data: TrafficEvents[typeof event]) => {
        this.#handlers.get(event)?.forEach((handler) => handler(data as never));
      });
    }
  }

  async #explain(url: string, err: Error, willRetry: boolean): Promise<void> {
    // Errors from the plugin's handshake check (token) come with its message and are not retried.
    if (!willRetry) {
      this.status = "refused";
      this.problem =
        err.message === "missing or wrong token"
          ? "The proxy refused the token. Check \"token\" in the \"pro-xy-ws-api\" section of ~/.pro-xyrc.json."
          : `The proxy refused the connection: ${err.message}`;
      this.#note(`refused: ${err.message}`);
      return;
    }
    if (this.status !== "connected") {
      this.status = this.wasConnected ? "disconnected" : "connecting";
    }
    // Log the first failure and then every 10th, so a stopped proxy doesn't flood the log.
    if (this.#failures === 1 || this.#failures % 10 === 0) {
      this.#note(`cannot connect (${err.message}); retrying`);
    }
    const port = Number(new URL(url).port || 80);
    const listening = this.#options.portListening ? await this.#options.portListening(port).catch(() => null) : null;
    if (this.#socket?.connected) {
      return;
    }
    if (listening === false) {
      this.problem = `pro-xy is not running on port ${port}. Start it, or check "port" in ~/.pro-xyrc.json.`;
    } else if (listening === true) {
      this.problem =
        `Something is listening on port ${port}, but its socket refuses this app. ` +
        `If pro-xy uses pro-xy-ws-api 0.1.x, upgrade it (${UPGRADE_HINT}). ` +
        `In development, the plugin also needs "allowedOrigins" to include this window's origin.`;
    } else {
      this.problem = `Cannot reach ${url} (${err.message}). Retrying.`;
    }
  }

  disconnect(): void {
    const socket = this.#socket;
    this.#socket = null;
    if (socket) {
      socket.removeAllListeners();
      socket.close();
      this.#note("disconnected by user");
    }
    this.status = "idle";
    this.hello = null;
  }

  /** Asks pro-xy to exit. */
  kill(): boolean {
    if (!this.#socket?.connected) {
      return false;
    }
    this.#note("sending kill");
    this.#socket.emit("kill");
    return true;
  }

  updateConfig(partial: ProxyConfig): boolean {
    if (!this.#socket?.connected) {
      return false;
    }
    this.#socket.emit("configupdate", partial);
    return true;
  }

  replaceConfig(config: ProxyConfig): boolean {
    if (!this.#socket?.connected) {
      return false;
    }
    this.#socket.emit("configreplace", config);
    return true;
  }

  /** Resolves when the socket disconnects, or after timeoutMs. */
  waitForDisconnect(timeoutMs: number): Promise<boolean> {
    return new Promise((resolve) => {
      if (!this.#socket?.connected) {
        return resolve(true);
      }
      const socket = this.#socket;
      const timer = setTimeout(() => resolve(false), timeoutMs);
      socket.once("disconnect", () => {
        clearTimeout(timer);
        resolve(true);
      });
    });
  }
}
