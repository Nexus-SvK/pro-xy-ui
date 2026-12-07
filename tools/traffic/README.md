# Traffic tools

Record what pro-xy sends to the UI over its socket, and play it back later. This lets the new UI be built and tested without a running proxy, and gives fixed test data.

```bash
cd tools/traffic && npm install
```

## Record a live session

```bash
node record.mjs --out s.jsonl                               # pro-xy-ws-api 1.x (socket.io 4) on localhost:8000
node record.mjs --out s.jsonl --url http://localhost:8001 --token <token>
node record.mjs --out s.jsonl --protocol v2                 # pro-xy-ws-api 0.1.x (socket.io 1.x)
```

Stop with Ctrl+C. With 0.1.x, use `localhost`, not `127.0.0.1`: that version refuses IPv4 connections on modern Node (fixed in 1.0).

**Session files contain real traffic**, including headers, cookies and bodies, which may hold tokens or personal data. Don't commit a recording of real work traffic; use `make-fixture.mjs` for anything that goes into the repo.

## Replay a session

```bash
node replay.mjs fixtures/basic.jsonl                 # acts like a proxy on 127.0.0.1:8000
node replay.mjs fixtures/basic.jsonl --speed 0       # everything at once
node replay.mjs fixtures/basic.jsonl --speed 5 --loop --port 8010
```

The replay server speaks socket.io 4, which the new UI uses. It sends the recorded config first, then the traffic with its original timing. It also answers `configupdate` and `configreplace` like the proxy does, and logs `kill` but keeps running.

## Regenerate the fixture

`fixtures/basic.jsonl` is produced from a real pro-xy with pro-xy-ws-api 1.0 and a local test server, so it contains no outside traffic:

```bash
mkdir -p /tmp/pro-xy-env && (cd /tmp/pro-xy-env && npm init -y >/dev/null && \
  npm i pro-xy github:Nexus-SvK/pro-xy-ws-api#v1.0.0 github:Nexus-SvK/pro-xy-url-replace#v1.0.0 github:Nexus-SvK/pro-xy-delay#v1.0.0 pro-xy-header-replace pro-xy-cookie-replace pro-xy-auto-responder)
node make-fixture.mjs --proxy-dir /tmp/pro-xy-env --out fixtures/basic.jsonl
```

The proxy runs with a temporary `HOME`, so your own `~/.pro-xyrc.json` and logs are never touched. The scenario covers:
- text, HTML, JSON, gzipped JSON, a large gzipped JSON body (~1 MB unzipped) and binary
- POST/PUT bodies, including invalid JSON
- a redirect, multiple `set-cookie` headers and a chunked stream
- 404, 500 and an empty 204
- a URL-replaced request and an unreachable host (502)

## File format

JSONL. The first line is `{"meta": {"format": "pro-xy-session", "version": 1, ...}}`. Every following line is `{"t": <ms since start>, "event": <socket event>, "data": <payload>}`, with binary data stored as `{"$b64": "..."}`.

## Tests

```bash
npm test
```
