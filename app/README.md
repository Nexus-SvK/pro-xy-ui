# pro-xy-ui desktop app

The new pro-xy-ui: Tauri 2, Svelte 5 and TypeScript. It talks to pro-xy through [pro-xy-ws-api 1.x](https://github.com/Nexus-SvK/pro-xy-ws-api) over socket.io 4.

| Folder | What |
| --- | --- |
| `src/` | the window (SvelteKit in single-page mode) |
| `src/lib/connection.svelte.ts` | the socket connection: status, hello/config, traffic events, kill and config messages |
| `src/lib/controller.svelte.ts` | start, kill, restart, connect to a remote proxy |
| `src/lib/traffic/` | captured traffic: the store (row and body limits), body decoding (in a worker), filters, find |
| `src/lib/config/` | config editing: plugin sections, forms, the raw editor's diff, saving through pro-xy, save as auto response |
| `src/lib/compose/` | the composer's request format, compose and replay from captured requests |
| `src/lib/components/` | the request list (virtualized), inspector, find bar, menus, toolbar, logs |
| `src-tauri/` | the Tauri shell and its commands (`src/lib.rs`) |
| `core/` | Rust logic without Tauri: config file, starting pro-xy, reading its log, auto-response files, sending requests through pro-xy; builds and tests without WebKit |

## Prerequisites

- Node 20+ and Rust (via [rustup](https://rustup.rs)).
- Linux system libraries for Tauri. On Fedora:
  ```bash
  sudo dnf install webkit2gtk4.1-devel libappindicator-gtk3-devel librsvg2-devel libxdo-devel
  ```
  On Ubuntu:
  ```bash
  sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev libxdo-dev build-essential
  ```
- pro-xy with the 1.x socket plugin:
  ```bash
  npm i -g pro-xy github:Nexus-SvK/pro-xy-ws-api#v1.0.0 github:Nexus-SvK/pro-xy-url-replace#v1.0.0 github:Nexus-SvK/pro-xy-delay#v1.0.0 pro-xy-header-replace pro-xy-cookie-replace pro-xy-auto-responder
  ```

## Develop

```bash
npm install
npm run tauri dev
```

**The development window loads from `http://localhost:1420`,** an origin the plugin refuses by default (it blocks web pages). Allow it in `~/.pro-xyrc.json` while developing:

```json
"pro-xy-ws-api": {
  "allowedOrigins": ["http://localhost:1420", "tauri://localhost", "http://tauri.localhost", "https://tauri.localhost"]
}
```

The released app uses `tauri://localhost`, which is allowed without this.

**Without a proxy:** run the replay server from `tools/traffic` on port 8000, then open the window in a plain browser (`npm run dev`, then http://localhost:1420). Outside Tauri the window connects to `localhost:8000` (or the `?proxy=` URL, for example http://localhost:1420/?proxy=http://localhost:8100) and skips the desktop-only parts (starting pro-xy, reading its log).

```bash
cd ../tools/traffic && npm install && node replay.mjs fixtures/basic.jsonl --loop
```

**Performance checks:** in development builds the traffic store is on `window.__proxyUi.traffic`, so the console can inject thousands of requests (`traffic.onRequest(...)`, `onResponse`, `onChunk`, `onEnd`) and time the list.

## Test

```bash
(cd ../tools/traffic && npm install)   # the connection tests use its replay server
npm test                               # Vitest: title, connection against real socket.io servers
npm run check                          # svelte-check / TypeScript
cargo test -p proxyui-core             # Rust: config, starting pro-xy, log tail

# Optional: with a real pro-xy (plugins installed next to it)
PRO_XY_BIN=/path/to/node_modules/.bin/pro-xy cargo test -p proxyui-core --test real_proxy
PRO_XY_BIN=/path/to/node_modules/.bin/pro-xy npx vitest run autoResponse.real
```

## Build

```bash
npm run tauri build
```

This first prepares `proxy-bundle/` (pro-xy and its plugins, shipped inside the packages; see its README), then builds the `.deb`, `.rpm` and AppImage into `target/release/bundle/`. Build on Ubuntu 22.04 (or in a container) for packages that also run there: a build on a newer system needs its newer glibc. Releases are built by `.github/workflows/release.yml`.
