// The config saver against the replay server, which echoes config changes like pro-xy.

import path from "node:path";
import {fileURLToPath} from "node:url";

import {afterEach, describe, expect, it} from "vitest";

import {Connection} from "../connection.svelte";
import {startReplay} from "../../../../tools/traffic/lib/replayer.mjs";
import {ConfigSaver} from "./saver.svelte";
import {DELAY, addItem, readSection} from "./sections";

const here = path.dirname(fileURLToPath(import.meta.url));
const fixture = path.join(here, "../../../../tools/traffic/fixtures/basic.jsonl");

const cleanups: (() => unknown)[] = [];
afterEach(async () => {
  while (cleanups.length) await cleanups.pop()!();
});

function until(check: () => boolean, timeoutMs = 4000): Promise<void> {
  const started = Date.now();
  return new Promise((resolve, reject) => {
    (function poll() {
      if (check()) return resolve();
      if (Date.now() - started > timeoutMs) return reject(new Error("timed out"));
      setTimeout(poll, 10);
    })();
  });
}

describe("ConfigSaver", () => {
  it("sends an edit of the latest config and is confirmed by pro-xy's echo", async () => {
    const replay = await startReplay({file: fixture, port: 0, speed: 0});
    cleanups.push(() => replay.close());
    const connection = new Connection();
    cleanups.push(() => connection.disconnect());
    const saver = new ConfigSaver(connection);
    connection.connect(replay.url);
    await until(() => !!connection.config);

    const before = connection.configCount;
    expect(saver.apply((c) => addItem(c, DELAY, {urlPattern: "x", delay: 5}))).toBe(true);
    expect(saver.pending).toBe(true);
    await until(() => connection.configCount > before);
    saver.received(connection.configCount);
    expect(saver.pending).toBe(false);
    expect(saver.error).toBeNull();
    expect(readSection(connection.config, DELAY).items).toEqual([{urlPattern: "x", delay: 5}]);
    // Other sections came through untouched.
    expect(connection.config?.["pro-xy-url-replace"]).toBeTruthy();
  });

  it("refuses to save while disconnected", () => {
    const saver = new ConfigSaver(new Connection());
    expect(saver.apply((c) => c)).toBe(false);
    expect(saver.error).toMatch(/Not connected/);
    expect(saver.pending).toBe(false);
  });
});
