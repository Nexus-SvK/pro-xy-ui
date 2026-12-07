// A saved auto response, served by a real pro-xy with pro-xy-auto-responder.
// Skipped unless PRO_XY_BIN points to pro-xy's script with its plugins installed next to it:
//   PRO_XY_BIN=proxy-bundle/node_modules/pro-xy/bin/pro-xy npx vitest run autoResponse.real

import {spawn} from "node:child_process";
import {mkdirSync, mkdtempSync, writeFileSync} from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";

import {describe, expect, it} from "vitest";

import type {Exchange} from "../traffic/store.svelte";
import {autoResponseFor} from "./autoResponse";
import {RECOMMENDED_PLUGINS} from "./sections";

const bin = process.env.PRO_XY_BIN;

function freePort(): Promise<number> {
  return new Promise((resolve) => {
    const s = net.createServer().listen(0, "127.0.0.1", () => {
      const {port} = s.address() as net.AddressInfo;
      s.close(() => resolve(port));
    });
  });
}

function get(proxyPort: number, url: string): Promise<{status: number; headers: http.IncomingHttpHeaders; body: string}> {
  return new Promise((resolve, reject) => {
    const req = http.request({host: "127.0.0.1", port: proxyPort, path: url, method: "GET", headers: {host: new URL(url).host}}, (res) => {
      let body = "";
      res.setEncoding("utf8");
      res.on("data", (c) => (body += c));
      res.on("end", () => resolve({status: res.statusCode ?? 0, headers: res.headers, body}));
    });
    req.on("error", reject);
    req.end();
  });
}

describe.skipIf(!bin)("auto response with a real pro-xy", () => {
  it("answers the saved URL with the saved body, status and headers", async () => {
    const home = mkdtempSync(path.join(os.tmpdir(), "pro-xy-ui-auto-"));
    const port = await freePort();
    const url = "http://nowhere.invalid/v1/users/42?x=1";
    const ex = {
      key: 1, id: 1, method: "GET", url, host: "nowhere.invalid", path: "/v1/users/42?x=1", reqHeaders: {},
      status: 201, contentType: "application/json",
      resHeaders: {"content-type": "application/json", "content-encoding": "gzip", "transfer-encoding": "chunked", "set-cookie": ["a=1", "b=2"]},
      req: {state: "done", bytes: 0, cutByApp: false, cutByProxy: false, aborted: false, text: "", flags: []},
      res: {state: "done", bytes: 20, cutByApp: false, cutByProxy: false, aborted: false, text: '{\n  "ok": true\n}', flags: []},
      startedAt: 0,
    } as Exchange;
    const {rule, fileName, body} = autoResponseFor(ex);
    mkdirSync(path.join(home, ".auto-respond"));
    writeFileSync(path.join(home, ".auto-respond", fileName), body);
    writeFileSync(
      path.join(home, ".pro-xyrc.json"),
      JSON.stringify({port, plugins: RECOMMENDED_PLUGINS, "pro-xy-auto-responder": {disabled: false, responses: [rule]}}),
    );
    // Through Node, as the app starts it: the script may lack an executable bit (npm --no-bin-links).
    const proc = spawn(process.execPath, [bin!], {env: {...process.env, HOME: home}, stdio: "ignore"});
    try {
      for (let i = 0; i < 50; i++) {
        const up = await new Promise<boolean>((r) => net.connect(port, "127.0.0.1").on("connect", function (this: net.Socket) { this.end(); r(true); }).on("error", () => r(false)));
        if (up) break;
        await new Promise((r) => setTimeout(r, 100));
      }
      const res = await get(port, url);
      expect(res.status).toBe(201);
      expect(res.body).toBe(body);
      expect(res.headers["content-type"]).toBe("application/json");
      expect(res.headers["set-cookie"]).toEqual(["a=1", "b=2"]);
      expect(res.headers["content-encoding"]).toBeUndefined();
      expect(res.headers["x-pro-xy-auto-response"]).toBe(fileName);
    } finally {
      proc.kill();
    }
  }, 20_000);
});
