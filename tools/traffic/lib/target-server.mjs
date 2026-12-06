// A local HTTP server with one route per kind of traffic the UI must handle.
// make-fixture.mjs sends requests to it through a real pro-xy.

import http from "node:http";
import zlib from "node:zlib";

const SAMPLE_JSON = {zeta: 1, alpha: {b: 2, a: 1}, list: [3, 2, 1], text: "Žltý kôň úpel ďábelské ódy"};

function bigJson() {
  return {
    items: Array.from({length: 8000}, (_, i) => ({
      id: i,
      name: `item ${i}`,
      tags: ["a", "b", "c"],
      nested: {z: i, y: String(i), x: [i, i + 1]},
    })),
  };
}

function send(res, status, headers, body) {
  res.writeHead(status, headers);
  res.end(body);
}

export function startTargetServer() {
  const server = http.createServer((req, res) => {
    res.sendDate = false; // keeps recorded fixtures stable
    const url = new URL(req.url, "http://target");
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => route(url, req, res, Buffer.concat(chunks)));
  });

  function route(url, req, res, body) {
    const base = `http://127.0.0.1:${server.address().port}`;
    const status = url.pathname.match(/^\/status\/(\d{3})$/);
    if (status) {
      return send(res, Number(status[1]), {"content-type": "text/plain"}, `status ${status[1]}\n`);
    }
    switch (url.pathname) {
      case "/text":
        return send(res, 200, {"content-type": "text/plain; charset=utf-8"}, "hello from target\n");
      case "/html":
        return send(res, 200, {"content-type": "text/html; charset=utf-8"}, "<!doctype html><p>Žltý kôň</p>\n");
      case "/json":
        return send(res, 200, {"content-type": "application/json"}, JSON.stringify(SAMPLE_JSON));
      case "/json-gzip":
        return send(
          res,
          200,
          {"content-type": "application/json; charset=utf-8", "content-encoding": "gzip"},
          zlib.gzipSync(JSON.stringify(SAMPLE_JSON)),
        );
      case "/big-json-gzip":
        return send(
          res,
          200,
          {"content-type": "application/json", "content-encoding": "gzip"},
          zlib.gzipSync(JSON.stringify(bigJson())),
        );
      case "/binary":
        return send(res, 200, {"content-type": "application/octet-stream"}, Buffer.from(Array.from({length: 256}, (_, i) => i)));
      case "/echo":
        return send(res, 200, {"content-type": req.headers["content-type"] ?? "application/octet-stream"}, body);
      case "/redirect":
        return send(res, 302, {location: `${base}/text`, "content-type": "text/plain"}, "redirecting\n");
      case "/cookies":
        return send(res, 200, {"content-type": "text/plain", "set-cookie": ["a=1; Path=/", "b=2; HttpOnly"]}, "cookies set\n");
      case "/chunked": {
        res.writeHead(200, {"content-type": "text/plain"});
        let n = 0;
        const timer = setInterval(() => {
          n += 1;
          res.write(`chunk ${n}\n`);
          if (n === 5) {
            clearInterval(timer);
            res.end();
          }
        }, 80);
        return undefined;
      }
      default:
        return send(res, 404, {"content-type": "text/plain"}, "not found\n");
    }
  }

  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      resolve({
        port: server.address().port,
        close: () => new Promise((done) => server.close(done)),
      });
    });
  });
}
