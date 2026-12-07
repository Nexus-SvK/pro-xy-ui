// Start, kill, restart and connect: the connection bar's actions, combining the socket
// connection with the Rust commands.

import {backend, inTauri, type ConfigSummary} from "./backend";
import {Connection} from "./connection.svelte";
import {saveSettings, settings} from "./settings.svelte";

export class Controller {
  connection = new Connection({portListening: inTauri() ? backend.portListening : undefined});
  summary: ConfigSummary | null = $state(null);
  busy: string | null = $state(null);
  error: string | null = $state(null);
  /** True while connected to a URL the user typed, not the local config's port. */
  remote = $state(false);

  localUrl(): string {
    // "localhost" rather than 127.0.0.1: pro-xy-ws-api 0.1.x refuses IPv4 on modern Node,
    // so this at least connects far enough to show the upgrade hint.
    return `http://localhost:${this.summary?.port ?? 8000}`;
  }

  async init(): Promise<void> {
    if (!inTauri()) {
      // In a plain browser (development): ?proxy=http://localhost:8100 picks the proxy or replay server.
      const proxy = new URLSearchParams(globalThis.location?.search ?? "").get("proxy");
      this.connection.connect(proxy || "http://localhost:8000");
      return;
    }
    await this.refreshSummary();
    this.connectLocal();
  }

  async refreshSummary(): Promise<void> {
    try {
      this.summary = await backend.configSummary();
      this.error = this.summary.error;
    } catch (e) {
      this.error = String(e);
    }
  }

  connectLocal(): void {
    this.remote = false;
    this.connection.connect(this.localUrl(), this.summary?.token);
  }

  connectRemote(url: string, token: string): void {
    const trimmed = url.trim();
    try {
      new URL(trimmed);
    } catch {
      this.error = `"${url}" is not a valid URL (example: http://server:8000)`;
      return;
    }
    settings.remoteUrl = trimmed;
    saveSettings();
    this.remote = true;
    this.error = null;
    this.connection.connect(trimmed, token || null);
  }

  async #run(label: string, action: () => Promise<void>): Promise<void> {
    if (this.busy) {
      return;
    }
    this.busy = label;
    this.error = null;
    try {
      await action();
    } catch (e) {
      this.error = e instanceof Error ? e.message : String(e);
    } finally {
      this.busy = null;
    }
  }

  /** Creates the default config when missing (after asking), then starts pro-xy. */
  start(confirmCreate: (path: string) => boolean): Promise<void> {
    return this.#run("Starting pro-xy…", async () => {
      await this.refreshSummary();
      if (this.summary && !this.summary.exists) {
        if (!confirmCreate(this.summary.path)) {
          return;
        }
        this.summary = await backend.createDefaultConfig();
      }
      const started = await backend.startProxy(settings.proxyPath || null);
      this.connection.log = [...this.connection.log, {time: new Date(), text: `started ${started.path} (pid ${started.pid})`}];
      if (this.remote || this.connection.url !== this.localUrl()) {
        this.connectLocal();
      }
    });
  }

  kill(): Promise<void> {
    return this.#run("Stopping pro-xy…", async () => {
      if (!this.connection.kill()) {
        throw new Error("Not connected to pro-xy, so it can't be told to stop.");
      }
      await this.connection.waitForDisconnect(3000);
    });
  }

  /** Where to send composed and replayed requests: the proxy this window is connected to. */
  proxyUrl(): string | null {
    if (this.connection.url) {
      return this.connection.url;
    }
    return inTauri() ? this.localUrl() : null;
  }

  /** After the port changed in the config: pro-xy moves by itself, so follow it there. */
  async followPortChange(): Promise<void> {
    if (!inTauri() || this.remote) {
      return;
    }
    await new Promise((r) => setTimeout(r, 800));
    await this.refreshSummary();
    if (this.connection.url !== this.localUrl()) {
      this.connectLocal();
    }
  }

  restart(confirmCreate: (path: string) => boolean): Promise<void> {
    return this.#run("Restarting pro-xy…", async () => {
      if (this.connection.kill()) {
        await this.connection.waitForDisconnect(3000);
        await new Promise((r) => setTimeout(r, 300)); // let the OS release the port
      }
      this.busy = null; // hand over to start(), which takes the busy slot itself
      await this.start(confirmCreate);
    });
  }
}
