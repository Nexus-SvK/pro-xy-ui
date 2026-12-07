// Sends config edits to pro-xy and tracks whether it confirmed them.
// pro-xy writes ~/.pro-xyrc.json and sends the new config back to every window.

import type {Connection} from "../connection.svelte";
import type {ProxyConfig} from "../protocol";

const CONFIRM_TIMEOUT = 4000;

export class ConfigSaver {
  /** An edit was sent and pro-xy hasn't sent the new config back yet. */
  pending = $state(false);
  error: string | null = $state(null);

  #connection: Connection;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #sentAt = -1;

  constructor(connection: Connection) {
    this.#connection = connection;
  }

  get connected(): boolean {
    return this.#connection.connected;
  }

  /** The current config as a plain object (safe to clone and edit), or null. */
  current(): ProxyConfig | null {
    const config = this.#connection.config;
    return config ? ($state.snapshot(config) as ProxyConfig) : null;
  }

  /** Called when a config message arrives (see the effect in +page.svelte). */
  received(count: number): void {
    if (this.pending && count > this.#sentAt) {
      this.pending = false;
      clearTimeout(this.#timer);
    }
  }

  /** Applies `edit` to the latest config and sends the whole result (configreplace). */
  apply(edit: (config: ProxyConfig) => ProxyConfig): boolean {
    const base = this.current();
    if (!base || !this.#connection.connected) {
      this.error = "Not connected to pro-xy: the change was not saved.";
      return false;
    }
    return this.send(edit(base));
  }

  send(config: ProxyConfig): boolean {
    if (!this.#connection.replaceConfig(config)) {
      this.error = "Not connected to pro-xy: the change was not saved.";
      return false;
    }
    this.error = null;
    this.pending = true;
    this.#sentAt = this.#connection.configCount;
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => {
      if (this.pending) {
        this.pending = false;
        this.error = "pro-xy didn't confirm the change. Check its log; the config file may not be writable.";
      }
    }, CONFIRM_TIMEOUT);
    return true;
  }
}
