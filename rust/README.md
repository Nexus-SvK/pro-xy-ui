# pro-xy-native: pro-xy and its window in one Rust binary

Branch `rust-native` of the fork. It is never merged into `master`: the released app is the
Tauri one in `app/`. Why and how: [DECISIONS.md](DECISIONS.md); progress: [MAP.md](MAP.md).

**What it is:** the Node proxy (pro-xy with its five plugins) rewritten in Rust and the Tauri/WebKit
window rewritten in egui, in one process. No Node.js, no WebKit, no socket in between. Same
`~/.pro-xyrc.json`, same plugin behaviour, same log file (`~/pro-xy-logs/pro-xy.log`).

**Memory** (Fedora 45, NVIDIA, PSS; 1,000 requests of ~3 KB JSON kept):

| | Idle | After 2,000 requests |
| --- | --- | --- |
| Tauri app + Node pro-xy (v0.1.0) | ~245 MB | ~357 MB |
| pro-xy-native, window | ~95 MB | ~102 MB |
| Node pro-xy alone | 24 MB | 60 MB |
| pro-xy-native `--headless` | 4 MB | 6 MB |

**Behaviour:** the proxy matches Node pro-xy on 56 recorded cases (`equivalence/`), plugin bugs
included ([KNOWN-BUGS.md](KNOWN-BUGS.md)).

| Folder | What |
| --- | --- |
| `proxy/` | the proxy library: config, the five plugins, JavaScript regexes, server, events |
| `app/` | the binary: `--headless`, or the egui window (list, inspector, composer, rule editors, raw config, logs) |
| `equivalence/` | records Node pro-xy and checks a build against it |
| `packaging/` | the `.tgz` with an installer |

## Build and run

```bash
cargo run --release                   # the window
cargo run --release -- --headless     # only the proxy, like the pro-xy command
cargo test --workspace
(cd ../app/proxy-bundle && npm ci --no-bin-links) && node equivalence/run.mjs check target/debug/pro-xy-native
```

Packages: build on Ubuntu 22.04 (CI does, `.github/workflows/rust-native.yml`, artifact
`pro-xy-native-linux-x64`), then `packaging/build-package.sh target/release/pro-xy-native`.

**Differences from the Tauri app:** closing the window stops the proxy (they are one process);
no remote-proxy connection (ADR-004); the Node proxy and this app can't both use the same port.

**Development hook:** `PRO_XY_SCREENSHOT=shot.png` saves one frame after `PRO_XY_SCREENSHOT_MS`
(default 2500) and quits; `PRO_XY_SCREENSHOT_SELECT=last` selects the newest request first.
