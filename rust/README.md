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

**Behaviour:** the proxy matches Node pro-xy on 58 recorded cases (`equivalence/`), plugin bugs
included at first ([KNOWN-BUGS.md](KNOWN-BUGS.md)). Deliberate differences: it listens on this machine only
by default, it tunnels HTTPS (below), and every plugin bug kept from Node is fixed: header-replace finds
request headers whatever the case of the name in the config; neither header-replace nor
cookie-replace adds a missing header or cookie for a pattern like `^$`; and a rule with an
invalid regular expression, or an auto response without a `"target"`, is skipped with a
warning instead of answering 502 (KNOWN-BUGS.md).

| Folder | What |
| --- | --- |
| `proxy/` | the proxy library: config, the five plugins, JavaScript regexes, server, events |
| `app/` | the binary: `--headless`, or the egui window (list, inspector, composer, rule editors, raw config, logs, remote proxies, curl and HAR export) |
| `equivalence/` | records Node pro-xy and checks a build against it |
| `packaging/` | desktop entry, icon, and the `.tgz` installer (the `.deb`/`.rpm` metadata is in `app/Cargo.toml`) |

## Build and run

```bash
cargo run --release                   # the window
cargo run --release -- --headless     # only the proxy, like the pro-xy command
cargo test --workspace
(cd ../app/proxy-bundle && npm ci --no-bin-links) && node equivalence/run.mjs check target/debug/pro-xy-native
```

**Packages** (`.deb`, `.rpm`, `.tgz`): CI builds them on Ubuntu 22.04 (`.github/workflows/rust-native.yml`,
artifact `pro-xy-native-linux-x64`). By hand, on Ubuntu 22.04 or in a container, so they also run there:

```bash
cargo install --locked cargo-deb cargo-generate-rpm
cargo build --release -p pro-xy-native
cargo deb -p pro-xy-native --no-build -o dist/          # Ubuntu, Debian
cargo generate-rpm -p app -o dist/                      # Fedora
packaging/build-package.sh target/release/pro-xy-native # any x86_64 Linux, installs to ~/.local
```

The package is `pro-xy-native`, separate from the Tauri app's `pro-xy-ui`, so both can be installed.
OpenGL, Wayland and X11 libraries are loaded at run time and listed as dependencies in `app/Cargo.toml`.

**Who can use the proxy:** only this machine (127.0.0.1 and ::1) by default. To let other
machines send traffic through it, tick "Let other machines use the proxy" in the "Open…" menu,
or put `"listenAll": true` in `~/.pro-xyrc.json` (ADR-015).

**HTTPS:** `https://` requests pass through as encrypted tunnels (CONNECT), so a browser set to
use the proxy keeps working. The list shows each tunnel's host and sizes but not its contents,
and the plugins don't apply to it: URL replace and the auto responder work on `http://` only
(ADR-016).

**Logins behind URL replace (OAuth2):** a backend reached through a replace sees the replaced
address (`localhost:8080`), so a login like Spring Security's builds its `redirect_uri` to it
and the identity provider sends the browser around the proxy. Tick "Send X-Forwarded headers"
in the URL replace tab (`"forwardedHeaders": true` in the `pro-xy-url-replace` section, or
`pro-xy-native rules forwarded-headers on`): replaced requests then carry the address the
browser asked for as X-Forwarded-Host, -Proto and -Port. Spring Boot uses them with
`server.forward-headers-strategy=framework`. The identity provider must still allow that
`redirect_uri`; with HTTPS decryption you can browse the real dev address and replace only the
API path, so the URI it already allows keeps working (ADR-023).

**With an AI assistant (MCP):** `pro-xy-native mcp` lets an assistant such as Claude Code look
at the running proxy's traffic (including its last 500 requests), wait for a request while you
reproduce a problem, check why a browser refuses an HTTPS certificate, read the log, change
rules and options, and send or replay requests:

```bash
claude mcp add pro-xy -- pro-xy-native mcp
claude mcp add pro-xy-work -- ssh work-pc pro-xy-native mcp   # a proxy on another machine
```

Cookies, tokens, OAuth codes and credential headers are masked in what it returns unless you
let it ask with `reveal: true` (ADR-024).

**From a terminal (also over SSH):**

```bash
pro-xy-native tail                          # every finished request, one line each
pro-xy-native tail --status errors --search ORD-1042 --bodies
pro-xy-native tail --json | jq .url         # for scripts
pro-xy-native status                        # is one running? which port?
pro-xy-native rules                         # list rules, numbered, with problems
pro-xy-native rules add url --pattern //prod/ --replacement //dev/
pro-xy-native rules disable url 2           # rules --help lists every kind and option
pro-xy-native service install --at-boot     # run --headless in the background, from boot
```

`tail` follows the proxy that is running for your user (the background service, `--headless`,
or the window's), with the window's filters and search, and waits for it when it restarts. It
reaches it through a socket in `~/.local/state/pro-xy-native/` that only you can open; nothing
listens on the network. `rules` edits `~/.pro-xyrc.json` with the window's checks, and a
running proxy applies it within a second. `service` installs a systemd *user* service (no root;
it runs as you, with your config); `--at-boot` starts it before anyone logs in (ADR-022).

**Search requests:** the Search field above the list shows only the requests that contain a
text anywhere: URL, headers or bodies (as the inspector shows them), ignoring case. The inspector
highlights it in the request on view. It works with the other filters, and it isn't remembered
between runs.

**Import HAR:** "Import HAR…" above the list adds the requests of a HAR file to the list: pick
one of the `.har` files in your Downloads folder or type a path. You can also drop a `.har` file
onto the window, or start with `pro-xy-native file.har`. Files from Export HAR and from browser
DevTools both work (base64 bodies, requests without a response). Imported rows are marked 📥
in the Flags column; a request that URL replace changed keeps its original URL when the file
came from Export HAR.

**Compare two responses:** right-click a request and choose "Mark for comparison", then
right-click another and choose "Compare with marked request". A window shows the line diff of the
two responses (status, headers, and the body as the inspector shows it, so JSON key order doesn't
count), with unchanged stretches folded; a checkbox adds the requests to the comparison.

**Setup:** "Setup…" in the top bar (or the link in the empty list) shows the address to use
(`http://localhost:<port>`, plus this machine's network address when other machines may
connect), with Copy buttons and short steps for Firefox, Chrome on GNOME, and the command line.

**Pause and filters:** "Pause" above the list stops adding new requests (the proxy keeps
working, and requests already listed still finish) and counts the ones left out; "Resume"
captures again. Next to the URL pattern, filter by status (2xx, 3xx, 4xx, 5xx, 4xx and 5xx, or
no response yet) and by method; both are remembered like the URL pattern.

**Config file edits apply right away:** while the proxy runs, it reads `~/.pro-xyrc.json` every
second and applies a change made in an editor, as the window's own edits apply (a new port moves
the proxy). If the file has an error or is deleted, the proxy keeps its current config and the
window says why until the file is fixed (ADR-019). Node pro-xy read the file only at start.

**Rule checks:** rules are checked as you edit them, against what the proxy would do with them
(`proxy/src/plugins/check.rs`). The rule form shows problems as you type; the URL replace, Auto
responder and Delay lists mark rules that won't work as meant with ⚠ (hover for why), including
auto responses whose file doesn't exist yet; the Config tab lists problems in every plugin's
rules, header-replace and cookie-replace included, below the editor (ADR-018).

**Sharing requests:** "Copy as curl" in a row's menu (right-click, also in the inspector) copies the
request as the client sent it, with its original URL before URL replace. "Export HAR…" above the
list opens a file-save dialog (defaulting to `pro-xy-<time>.har` in your Downloads folder) to
save the requests on view for browser DevTools and other HTTP tools. HTTPS tunnels and unfinished
requests are left out, and binary bodies are not kept, so the file says so instead (ADR-017, ADR-021).

**HTTPS decryption:** off by default (HTTPS passes through as CONNECT tunnels). Tick
"Decrypt HTTPS traffic" in `Open…` (or set `"decryptHttps": true` in `~/.pro-xyrc.json`) to
generate a local Root CA in `~/.pro-xy-ca/ca.crt` and decrypt `https://` traffic so all five
plugins and the inspector work on it. "Setup…" shows the CA path to import into your browser
or pass to `curl --cacert` (ADR-021). With decryption on, pro-xy checks each real server's
certificate on the browser's behalf: a site with a certificate that isn't trusted gets a 502
explaining why instead of a padlock (URL replace may still send requests to a dev server with a
self-signed certificate). Keep `~/.pro-xy-ca/ca.key` private: whoever has it can impersonate any
site to a browser that trusts the CA.

**Watching a pro-xy on another machine:** "Remote…" in the top bar, or
`PRO_XY_TOKEN=… pro-xy-native --remote http://server:8000`. The other machine runs Node pro-xy
with pro-xy-ws-api 1.x, `"allowRemoteConnect": true` and a `"token"` (ADR-014). Traffic,
config edits, "Stop remote proxy", composer and replay work against it; saving auto responses
and opening response files are for this machine's proxy only.

**Differences from the Tauri app:** closing the window stops this machine's proxy (they are one
process); the Node proxy and this app can't both use the same port; pro-xy-native --headless
can't be watched remotely.

**Click-through tests:** `app/src/ui/click_tests.rs` drives the real window with egui_kittest:
clicking buttons, typing, opening menus and dropping files through its accessibility tree, in a
temporary HOME, without a screen. They run with `cargo test` (also in CI) and fail when a control
has no accessible name, so the window stays usable with a screen reader (ADR-020).

**Development hook:** `PRO_XY_SCREENSHOT=shot.png` saves one frame after `PRO_XY_SCREENSHOT_MS`
(default 2500) and quits; `PRO_XY_SCREENSHOT_SELECT=last` selects the newest request first; `PRO_XY_SCREENSHOT_OPEN=setup`
opens the Setup dialog, `=compare` compares the first and last requests, and `=import` opens Import HAR; `PRO_XY_SCREENSHOT_SEARCH=text` searches the list.
