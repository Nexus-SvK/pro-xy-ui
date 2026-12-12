// Records the cases against Node pro-xy, or checks a build against the recordings.
//   node run.mjs record                       -> cases/<name>.json from Node pro-xy
//   node run.mjs check <binary> [--case name] -> compares <binary> --headless with them
// What is compared and what is ignored: rust/DECISIONS.md, ADR-005.
// A Node bug fixed in Rust (KNOWN-BUGS.md) keeps Node's recording in cases/ and the fixed
// result, with its reason, in fixed/<name>.json; check compares against the fixed one.

import {spawn} from "node:child_process";
import {existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import {fileURLToPath} from "node:url";

import {CASES, pluginsOf} from "./cases.mjs";
import {startTarget} from "./target.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const NODE_PRO_XY = path.join(here, "../../app/proxy-bundle/node_modules/pro-xy/bin/pro-xy");
const IGNORED = new Set(["date", "connection", "keep-alive", "transfer-encoding"]);

function freePort() {
  return new Promise((resolve) => {
    const s = net.createServer().listen(0, "127.0.0.1", () => {
      const {port} = s.address();
      s.close(() => resolve(port));
    });
  });
}

async function waitForPort(port, ms = 10000) {
  const until = Date.now() + ms;
  while (Date.now() < until) {
    const ok = await new Promise((r) => net.connect(port, "127.0.0.1").on("connect", function () { this.end(); r(true); }).on("error", () => r(false)));
    if (ok) return;
    await new Promise((r) => setTimeout(r, 50));
  }
  throw new Error(`proxy didn't open port ${port}`);
}

const fill = (v, vars) =>
  typeof v === "string" ? v.replaceAll("{tlsTarget}", vars.target).replaceAll("{target}", vars.target).replaceAll("{home}", vars.home)
  : Array.isArray(v) ? v.map((x) => fill(x, vars))
  : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).map(([k, x]) => [fill(k, vars), fill(x, vars)]))
  : v;

/** Replaces run-specific values (ports, temp folders) with placeholders for comparing. */
const generalize = (text, vars) =>
  text.replaceAll(vars.target, "{target}").replaceAll(vars.home, "{home}").replaceAll(`127.0.0.1:${vars.proxyPort}`, "{proxy}").replaceAll(`localhost:${vars.proxyPort}`, "{proxy}");

function send(proxyPort, req) {
  return new Promise((resolve) => {
    const started = Date.now();
    const headers = {...req.headers};
    if (!req.chunked && req.body) headers["content-length"] = Buffer.byteLength(req.body);
    const host = new URL(req.url).host;
    const r = http.request({host: "127.0.0.1", port: proxyPort, method: req.method, path: req.url, headers: {host, ...headers}, agent: false}, (res) => {
      const chunks = [];
      res.on("data", (c) => chunks.push(c));
      res.on("end", () => resolve({status: res.statusCode, message: res.statusMessage, headers: res.headers, body: Buffer.concat(chunks), ms: Date.now() - started}));
    });
    r.on("error", (e) => resolve({error: e.message, ms: Date.now() - started}));
    if (req.chunked) {
      r.write(req.body);
    } else if (req.body) {
      r.write(req.body);
    }
    r.end();
  });
}

const bodyView = (buf) => {
  const text = buf.toString("utf8");
  return Buffer.from(text, "utf8").equals(buf) ? {text} : {base64: buf.toString("base64")};
};

const headerView = (headers, vars) =>
  Object.fromEntries(
    Object.entries(headers)
      .filter(([k]) => !IGNORED.has(k))
      .map(([k, v]) => [k, generalize(Array.isArray(v) ? JSON.stringify(v) : String(v), vars)])
      .sort(([a], [b]) => a.localeCompare(b)),
  );

async function runCase(c, start) {
  const target = await startTarget({tls: !!c.tls});
  const home = mkdtempSync(path.join(os.tmpdir(), "pro-xy-eq-"));
  const proxyPort = await freePort();
  const vars = {target: `127.0.0.1:${target.port}`, home, proxyPort};
  const config = {port: proxyPort, logLevel: "INFO", plugins: pluginsOf(c), ...fill(c.config ?? {}, vars)};
  writeFileSync(path.join(home, ".pro-xyrc.json"), JSON.stringify(config, null, "\t"));
  for (const [name, content] of Object.entries(fill(c.files ?? {}, vars))) {
    const file = path.isAbsolute(name) ? name : path.join(home, ".auto-respond", name);
    mkdirSync(path.dirname(file), {recursive: true});
    writeFileSync(file, content);
  }
  const proc = start(home);
  let stderr = "";
  proc.stderr?.on("data", (d) => (stderr += d));
  try {
    await waitForPort(proxyPort);
    const res = await send(proxyPort, fill(c.request, vars));
    await new Promise((r) => setTimeout(r, 30));
    const seen = target.seen.map((s) => ({
      method: s.method,
      url: generalize(s.url, vars),
      headers: headerView(Number(s.headers["content-length"]) === Buffer.from(s.body, "base64").length ? Object.fromEntries(Object.entries(s.headers).filter(([k]) => k !== "content-length")) : s.headers, vars),
      body: bodyView(Buffer.from(s.body, "base64")),
    }));
    // content-length vs. chunked is a transport detail when it just restates the body's length
    // (the body is compared); it stays where it says more (HEAD), and a 502's follows its text.
    const resHeaders = {...res.headers};
    if (!res.error && (res.status === 502 || Number(resHeaders["content-length"]) === res.body.length)) {
      delete resHeaders["content-length"];
    }
    const client = res.error
      ? {error: true}
      : {
          status: res.status,
          message: res.message,
          headers: headerView(resHeaders, vars),
          // A 502's body is the error text, which differs between Node and Rust (ADR-005).
          body: res.status === 502 ? {any: res.body.length > 0} : bodyView(res.body),
        };
    return {client, target: seen, slowEnough: c.minMs ? res.ms >= c.minMs : true, stderr};
  } finally {
    proc.kill();
    await target.close();
    rmSync(home, {recursive: true, force: true});
  }
}

function diff(a, b, at = "") {
  if (JSON.stringify(a) === JSON.stringify(b)) return [];
  if (a && b && typeof a === "object" && typeof b === "object" && !Array.isArray(a) && !Array.isArray(b)) {
    return [...new Set([...Object.keys(a), ...Object.keys(b)])].flatMap((k) => diff(a[k], b[k], `${at}.${k}`));
  }
  const show = (v) => (v === undefined ? "(missing)" : JSON.stringify(v).slice(0, 160));
  return [`${at || "."}: expected ${show(a)}, got ${show(b)}`];
}

const [mode, binary, ...rest] = process.argv.slice(2);
const only = rest[0] === "--case" ? rest[1] : null;
const cases = CASES.filter((c) => !only || c.name === only);

if (mode === "record") {
  for (const c of cases) {
    const r = await runCase(c, (home) => spawn(process.execPath, [NODE_PRO_XY], {env: {...process.env, HOME: home}, stdio: ["ignore", "ignore", "pipe"]}));
    if (!r.slowEnough) throw new Error(`${c.name}: answered too fast for its delay`);
    delete r.stderr;
    delete r.slowEnough;
    writeFileSync(path.join(here, "cases", `${c.name}.json`), JSON.stringify(r, null, 2) + "\n");
    console.log(`recorded ${c.name}: ${r.client.status ?? "error"}${r.target.length ? "" : " (target not reached)"}`);
  }
} else if (mode === "check" && binary) {
  let failed = 0;
  const intended = [];
  for (const c of cases) {
    const fixedFile = path.join(here, "fixed", `${c.name}.json`);
    const fixed = existsSync(fixedFile);
    if (fixed) intended.push(c.name);
    const golden = JSON.parse(readFileSync(fixed ? fixedFile : path.join(here, "cases", `${c.name}.json`), "utf8"));
    const r = await runCase(c, (home) => spawn(path.resolve(binary), ["--headless"], {env: {...process.env, HOME: home}, stdio: ["ignore", "ignore", "pipe"]}));
    const problems = [...diff(golden.client, r.client, "client"), ...diff(golden.target, r.target, "target")];
    if (!r.slowEnough) problems.push(`answered faster than the case's delay (${c.minMs} ms)`);
    if (problems.length) {
      failed++;
      console.log(`FAIL ${c.name}\n  ${problems.join("\n  ")}${r.stderr ? `\n  stderr: ${r.stderr.trim().slice(0, 300)}` : ""}`);
    }
  }
  const note = intended.length ? ` (${intended.length} against a fixed Node bug: ${intended.join(", ")})` : "";
  console.log(`${cases.length - failed}/${cases.length} cases match${note}`);
  process.exit(failed ? 1 : 0);
} else {
  console.error("usage: node run.mjs record | check <binary> [--case <name>]");
  process.exit(2);
}
