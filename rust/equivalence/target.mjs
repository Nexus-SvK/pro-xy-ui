// The server behind the proxy: records what reaches it and answers by path.
import {execFileSync} from "node:child_process";
import {mkdtempSync, readFileSync, rmSync} from "node:fs";
import http from "node:http";
import https from "node:https";
import os from "node:os";
import path from "node:path";
import {gzipSync} from "node:zlib";

const BIG = "x".repeat(1024 * 1024);

export function routes(req, body) {
  const url = new URL(req.url, "http://target");
  const p = url.pathname;
  if (p === "/json") return {status: 200, headers: {"content-type": "application/json"}, body: '{"b":1,"a":[1,2]}'};
  if (p === "/echo") return {status: 200, headers: {"content-type": req.headers["content-type"] || "text/plain"}, body};
  if (p === "/gzip") return {status: 200, headers: {"content-type": "application/json", "content-encoding": "gzip"}, body: gzipSync('{"zipped":true}')};
  if (p === "/redirect") return {status: 302, headers: {location: `http://${req.headers.host}/landing`, "content-type": "text/plain"}, body: "moving"};
  if (p === "/links") return {status: 200, headers: {link: [`<http://${req.headers.host}/a>; rel=prev`, `<http://${req.headers.host}/b>; rel=next`], "content-type": "text/plain"}, body: "links"};
  if (p === "/cookies") return {status: 200, headers: {"set-cookie": ["a=1; Path=/", "b=2; HttpOnly"], "content-type": "text/html"}, body: "<p>cookies</p>"};
  if (p === "/empty") return {status: 204, headers: {}, body: ""};
  if (p === "/not-modified") return {status: 304, headers: {etag: '"x"'}, body: ""};
  if (p === "/teapot") return {status: 418, message: "Short And Stout", headers: {"content-type": "text/plain"}, body: "tea"};
  if (p === "/error") return {status: 500, headers: {"content-type": "text/plain"}, body: "boom"};
  if (p === "/big") return {status: 200, headers: {"content-type": "text/plain"}, body: BIG};
  if (p === "/chunked") return {status: 200, headers: {"content-type": "text/plain"}, chunks: ["one ", "two ", "three"]};
  if (p === "/binary") return {status: 200, headers: {"content-type": "application/octet-stream"}, body: Buffer.from([0, 1, 2, 250, 255])};
  return {status: 200, headers: {"content-type": "text/plain"}, body: `path ${p}${url.search}`};
}

/** A self-signed certificate for 127.0.0.1, made once per run with openssl. */
let cert;
function selfSigned() {
  if (!cert) {
    const dir = mkdtempSync(path.join(os.tmpdir(), "pro-xy-eq-cert-"));
    execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=127.0.0.1",
      "-keyout", path.join(dir, "key.pem"), "-out", path.join(dir, "cert.pem")], {stdio: "ignore"});
    cert = {key: readFileSync(path.join(dir, "key.pem")), cert: readFileSync(path.join(dir, "cert.pem"))};
    rmSync(dir, {recursive: true, force: true});
  }
  return cert;
}

/** `tls`: an HTTPS server with a self-signed certificate. */
export function startTarget({tls = false} = {}) {
  const seen = [];
  const handler = (req, res) => {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => {
      const body = Buffer.concat(chunks);
      seen.push({method: req.method, url: req.url, headers: req.headers, body: body.toString("base64")});
      const r = routes(req, body);
      res.statusCode = r.status;
      if (r.message) res.statusMessage = r.message;
      for (const [k, v] of Object.entries(r.headers)) res.setHeader(k, v);
      if (r.chunks) {
        for (const c of r.chunks) res.write(c);
        res.end();
      } else {
        res.end(r.body);
      }
    });
  };
  const server = tls ? https.createServer(selfSigned(), handler) : http.createServer(handler);
  return new Promise((resolve) =>
    server.listen(0, "127.0.0.1", () => resolve({port: server.address().port, seen, close: () => new Promise((r) => server.close(r))})),
  );
}
