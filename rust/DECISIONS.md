# Decisions: pro-xy-ui as one Rust binary

Branch `rust-native`, never merged into `master`. The Tauri app (`app/`) and Node pro-xy
(`app/proxy-bundle/`) stay as the reference.

## ADR-001: One Rust binary: proxy and window in one process
Status: accepted (2026-12-11)
Context: Measured on Fedora 45 (PSS, which splits shared memory fairly): the Tauri app with
the Node proxy takes ~245 MB idle and ~357 MB after 2,000 requests (1,000 kept). The WebKit
web and network processes are ~160–240 MB of that, the app process 60 MB, Node pro-xy 24–60 MB.
Decision: Replace both the Node proxy and the WebKit window: one Rust binary runs the proxy
and draws the window. No Node, no WebKit, no socket between window and proxy.
Consequences: The largest saving. Everything the window shows comes from in-process events.

## ADR-002: egui for the window
Status: accepted (2026-12-11)
Context: Needs a virtualized 10,000-row list, text views of up to 1 MB, forms, menus.
Decision: egui via eframe with the glow (OpenGL) renderer, which uses less memory than wgpu.
Consequences: Same look on GNOME and KDE, not native widgets. Fast to build data-heavy views.

## ADR-003: The five plugins are built in; the config file stays the same
Status: accepted (2026-12-11)
Decision: url-replace, header-replace, cookie-replace, delay and auto-responder are Rust
modules, run in the order of `"plugins"` in `~/.pro-xyrc.json`, which keeps its format: the
same file works with both apps. pro-xy-ws-api has nothing to do (in-process) and is accepted
in the list without effect. Unknown plugin names are logged and skipped.
Consequences: Third-party Node plugins can't be loaded.

## ADR-004: No remote API for now
Status: superseded by ADR-014 (2026-12-11)
Decision: No socket.io server; the window watches only its own proxy.
Consequences: "Connect to a remote proxy" is gone from this branch; it can come back later.

## ADR-005: Equivalence bar: same HTTP behaviour as Node pro-xy
Status: accepted (2026-12-11)
Decision: For every recorded case the Rust proxy gives the client the same status, body and
headers (including the plugins' `x-pro-xy-*`), and the target server receives the same method,
path, headers and body. Ignored: `date`, the order of headers, hop-by-hop headers
(`connection`, `keep-alive`, `transfer-encoding`, `content-length` when the body matches) and
the text of 502 error bodies (Node's and Rust's error messages differ; the status must match).
Log lines may differ; the log stays at `~/pro-xy-logs/pro-xy.log`.
Bugs of the plugins are kept (a port keeps behaviour); each is listed in `KNOWN-BUGS.md` to fix
separately with the user's yes.

## ADR-006: HTTP only, like pro-xy
Status: superseded by ADR-016 (2026-12-12)
Decision: No CONNECT tunnelling. A CONNECT request gets what Node's HTTP server answers.

## ADR-007: Cases come from a comparison harness, not `rust-anything app record`
Status: accepted (2026-12-11)
Context: `app record --http` sends requests to a server's own paths. A forward proxy receives
absolute URLs and forwards them to a third server, whose view must be compared too.
Decision: `rust/equivalence/` starts a target server, runs Node pro-xy and the Rust proxy with
the same config, sends both the same requests, and compares what the client and the target see
(ADR-005). The Node run is recorded as golden files in `rust/equivalence/cases/`.

## ADR-008: Checkpoint only at the end
Status: accepted (2026-12-11)
Decision: Work through all waves (see MAP.md) and report once.

## ADR-009: Memory target
Status: accepted (2026-12-11)
Decision: Under 100 MB PSS in total with 1,000 requests of ~3 KB JSON kept (today ~357 MB).

## ADR-010: A headless mode replaces the `pro-xy` command
Status: accepted (2026-12-11)
Decision: `pro-xy-native --headless` runs only the proxy (no window), with the same config,
port and log file. It is also what the equivalence harness runs.

## ADR-011: Libraries
Status: accepted (2026-12-11)
Decision: tokio and hyper 1 (server and client, hyper-util), `regress` for the configs'
JavaScript regular expressions (same syntax and semantics as Node), serde_json with
`preserve_order` so the config keeps its key order, eframe/egui (glow) for the window.
Linux x86_64 first; packaging (deb, rpm, AppImage) last.

## ADR-012: Branch published, never merged
Status: accepted (2026-12-11)
Decision: `rust-native` is pushed to the fork as a backup, with CI; it is never merged into
`master`.

## ADR-013: Memory result and what the window costs
Status: accepted (2026-12-11)
Context: Measured as in ADR-001: ~95 MB idle and ~102 MB with 1,000 requests kept (target 100 MB).
Headless, the proxy takes 4–6 MB; the rest is egui and the OpenGL stack (NVIDIA driver on the
test machine). Without AccessKit 92 MB, without the emoji fonts 91 MB.
Decision: Keep AccessKit (screen readers) and the emoji fonts (the list's flag icons); accept
~2 MB over the target on this machine. Machines with Mesa drivers (Intel graphics) use less.
Consequences: A further cut would mean a different renderer or toolkit, not settings.

## ADR-014: Watch a remote Node pro-xy
Status: accepted (2026-12-11); supersedes ADR-004
Context: The Tauri app can watch a pro-xy on another machine through pro-xy-ws-api 1.x. The
user asked for the same in the Rust app, for Node pro-xy only (not pro-xy-native --headless).
Decision: A small socket.io 4 client of our own over a WebSocket (`app/src/remote.rs`):
Engine.IO 4, connect with `auth.token`, events, and binary events whose attachments carry
body chunks; no socket.io crate. Remote traffic becomes the same events as the in-process
proxy's, so the list and inspector don't change; request bodies arrive after the request
(`Event::RequestBody`). Config edits go out as `configreplace`; "Stop remote proxy" sends
`kill`. Composer and Replay send through the remote proxy over HTTP. Things that need files
on the proxy's machine (save as auto response, open or delete response files) stay
local-only. The token is never saved. This machine's proxy keeps running while a remote one
is watched; its traffic isn't shown.
Consequences: pro-xy-native --headless can't be watched remotely: it has no socket API.
Tested against a real Node pro-xy with pro-xy-ws-api 1.0 and a token (`remote.rs`, test
`watches_and_edits_a_real_node_pro_xy`).

## ADR-015: Listen on this machine only unless the config says otherwise
Status: accepted (2026-12-12); fixes KNOWN-BUGS #5 with the user's yes
Context: Node pro-xy listened on every interface (`listen(port)`), so anyone on the network
could send traffic through it, including on a work laptop.
Decision: By default the proxy listens on 127.0.0.1 and, where IPv6 is available, ::1
(browsers may try `localhost` as ::1 first; if another program holds [::1]:port, a warning is
logged and 127.0.0.1 alone is used). `"listenAll": true` in `~/.pro-xyrc.json` listens on
every interface as before. The window has a checkbox for it ("Open…" menu) and says in the
status bar which one is in use; changing it moves the listener like a port change does.
Consequences: Node pro-xy ignores the new key. A remote machine that used this proxy needs
`"listenAll": true`. The equivalence cases connect over 127.0.0.1, so they are unaffected.

## ADR-016: Tunnel HTTPS (CONNECT) without reading it
Status: accepted (2026-12-12); supersedes ADR-006
Context: With only plain HTTP, a browser pointed at the proxy can't open `https://` sites, so
the proxy had to be switched on and off by hand. Node pro-xy dropped CONNECT connections.
Decision: A CONNECT request opens a TCP connection to its host:port (443 when missing) and
the proxy passes bytes both ways without reading them. Plugins don't run on tunnels (the URL,
headers and bodies inside are encrypted). The window shows one row per tunnel: host:port,
"(HTTPS tunnel)" as the path, bytes sent and received as the sizes, a note instead of
contents. A target that can't be reached answers 502 with Node's wording
(`connect ECONNREFUSED host:port`). One side closing lets the other finish; an error ends both.
Consequences: Rewriting HTTPS traffic (URL replace, auto responder on https:// URLs) needs
decryption with a CA certificate the user installs: not done, a separate, larger change.
Tested in `proxy/tests/tunnel.rs`.

## ADR-017: Copy as curl and HAR export
Status: accepted (2026-12-12)
Context: Captured requests had to be retyped to share them or replay them elsewhere. The store
keeps JSON bodies formatted and sorted for reading, so the text as sent was gone.
Decision: "Copy as curl" (row and inspector menu) gives the request as the client sent it: its
original URL, its headers without host, content-length, connection and pro-xy's own, the body
as `--data-raw`, `--compressed` for an accept-encoding, single-quoted for a POSIX shell. It is
refused for HTTPS tunnels and for binary or cut request bodies. "Export HAR" (above the list)
writes HAR 1.2 of the requests on view to the Downloads folder (`xdg-user-dir DOWNLOAD`, else
~/Downloads, else HOME), with no file dialog to keep dependencies down; the window says where.
Entries hold the URL as forwarded, with a comment naming the original URL when URL replace
changed it, and the bodies as sent; tunnels and unfinished requests are left out, and binary,
cut or aborted bodies are noted in `comment`. When formatting changes a JSON body, the store
now also keeps the text as sent (`Body::original`), which Replay also uses now: it had
resent the formatted, sorted JSON.
Consequences: JSON bodies that formatting changes are held twice: 107 → 110 MB with 1,000
requests of ~3 KB JSON kept (Fedora 45, NVIDIA, PSS, three runs). Exports checked against the
HAR schema with har-validator 5.

## ADR-018: Check rules while editing them
Status: accepted (2026-12-12)
Context: A rule with a bad pattern, a missing field or a missing response file is skipped by
the proxy, which says so only in the log, when a request arrives. The rule form showed
problems only after Save, checked patterns with regress rather than the proxy's engine, and
rules written in the Config tab (all header-replace and cookie-replace rules) were not checked.
Decision: `pro_xy::plugins::check` lists what each plugin skips or ignores, mirroring its
code: invalid or missing patterns, auto responses without a target, delays that add nothing,
header rules without a header name or set for neither request nor response, a status the
proxy can't send (200 or 502 is sent instead, held to the proxy by a test), sections that
aren't objects or lists. The window shows them as you edit: in the rule form under the field
(errors that block saving in red, as you type; "Required" only after Save; warnings in amber),
as ⚠ on list rows with the reasons on hover (plus a missing response file, on this
machine's proxy only), and in the Config tab below the editor, one row each, at most three
and a hover for the rest. The form checks patterns with the proxy's JsRegex.
Consequences: Warnings never block saving: a rule may be meant for later (a response file not
written yet). When a plugin's handling changes, `check.rs` must change with it.

## ADR-019: Reload the config file when it changes
Status: accepted (2026-12-12)
Context: Edits to `~/.pro-xyrc.json` made in an editor took effect only after a restart, as
in Node pro-xy; the window kept showing and saving the old config in the meantime.
Decision: While running (window or `--headless`), the proxy reads the file every second and
compares its text with the last it read or wrote. A changed, valid file is applied as
setConfig applies one, without writing it back: new requests use it, the log level follows,
and a new port or `listenAll` moves the listener. Its own writes and a rewrite of the same
config in another layout are not reloads. An invalid, unreadable or deleted file keeps the
config in use; the problem is logged once (WARN) and shown under the window's top bar until
the file is fixed. The window says "Config reloaded" and updates the status bar's port.
Polling rather than inotify: no new dependency, and a small file read once a second costs
nothing; editors that write a new file and rename it are covered the same way.
Consequences: A broken save from an editor shows as a warning for up to a second before the
next good save is applied. Unsaved edits in the Config tab still get its "changed outside
this editor" banner.

## ADR-020: Click-through tests of the window
Status: accepted (2026-12-12)
Context: The window's dialogs, menus, dropdowns, text fields and drag-and-drop were checked only
through screenshots with development hooks; nobody had clicked them in an automated way.
Decision: egui_kittest (a dev-dependency, egui's own testing library) runs the real `App` in a
temporary HOME and finds controls by their accessible names, the way a screen reader does:
it clicks, right-clicks, types, opens menus and drops files, then checks the app's state, its
files and what it shows. Its accessibility check stays on: a control without an accessible
name fails the tests. The first run found five (Max rows and Body limit, the status and
method filters, the rule form's fields, the Config editor, the import path field), now named
or linked to their visible labels. Export HAR asks `xdg-user-dir` with the app's HOME, so
tests never write to the real Downloads folder.
Consequences: Tests need no display (they run in CI). A control's visible text is part of
what the tests look for: renaming a button means updating its test.

## ADR-021: HTTPS decryption with a local Root CA and Export HAR save dialog
Status: accepted (2026-12-12)
Context: ADR-016 tunnelled HTTPS without reading it, so rules and traffic inspection could not
apply to `https://` URLs. Separately, Export HAR (ADR-017) wrote directly to Downloads with no
file-save dialog.
Decision:
- HTTPS decryption is opt-in via `"decryptHttps": true` in `~/.pro-xyrc.json` (and the
  "Decrypt HTTPS traffic" checkbox in `Open…`). When off, CONNECT remains a passthrough tunnel.
  When on, the proxy lazily creates or loads an ECDSA P-256 Root CA in `~/.pro-xy-ca/`
  (`ca.crt` and `0600` `ca.key`, via `rcgen`), terminates TLS on upgraded CONNECT streams with
  `tokio-rustls` using per-host leaf certificates cached in memory (max 512 entries, 365-day
  validity, ALPN `http/1.1`), and feeds inner HTTP/1.1 requests into `process` so all five
  plugins and traffic events apply to `https://` URLs. `Setup…` shows the CA path, a
  "Generate CA" button when missing, and a `curl --cacert` command.
- "Export HAR…" opens a native file-save dialog via `rfd` (`xdg-portal` on Linux, avoiding GTK3
  dependencies) on a background thread so the window stays responsive, defaulting to the
  Downloads folder and `pro-xy-<timestamp>.har`. Click-through tests use a `#[cfg(test)]`
  path hook on `App`.
Consequences: Clients must trust `~/.pro-xy-ca/ca.crt` before enabling `"decryptHttps"`.
Tested in `proxy/src/tls.rs`, `proxy/tests/tunnel.rs`, and `app/src/ui/click_tests.rs`.

Amended (2026-12-12, after review):
- **The real server's certificate is checked.** The browser trusts pro-xy's CA in place of
  the real server, so pro-xy must check the server for it: decrypted requests use a client
  that trusts the system's roots plus the Mozilla roots in webpki-roots (the system store
  covers a company's own root CA). A certificate that isn't trusted gets a 502 that says why,
  never a valid padlock. Before this, decrypted traffic used the `secure: false` client, so a
  fake site showed as genuine. That client stays for plain requests, the composer and replay,
  and for decrypted requests that URL replace sent somewhere the user chose (dev servers with
  self-signed certificates). The roots load on the first decrypted request.
- **WebSockets work inside decrypted tunnels:** the inner connection is served with upgrades,
  and a 101 from the server joins the two sides (plain-HTTP upgrades are unchanged).
- **The CA's private key is created 0600, and its folder 0700**, from the start (it was
  written with default permissions, then narrowed).
Tested in `proxy/tests/tunnel.rs` (an untrusted server refused, a trusted one reached, URL
replace to an untrusted dev server allowed, a WebSocket echoed) and `proxy/src/tls.rs`; by hand
against expired.badssl.com, wrong.host.badssl.com, a self-signed server, and
wss://echo.websocket.org.

## ADR-022: Terminal commands and a background service
Status: accepted (2026-12-12)
Context: On a server, or over SSH, there is no screen for the window; the proxy ran only in the
foreground (`--headless`), and its traffic and rules could be seen and changed only in the
window or by editing JSON.
Decision:
- **A local control socket.** A running proxy (headless, the service, or the window's) serves
  a Unix socket under HOME (`~/.local/state/pro-xy-native/control.sock`, folder 0700, socket
  0600; `$XDG_RUNTIME_DIR/pro-xy-native-<hash of HOME>.sock` when HOME's path is too long for a
  socket). Nothing listens on the network, and other users can't connect; over SSH, logging in
  as the user is the authentication. One JSON command per connection: `status`, or `events`,
  which streams every traffic event as a JSON line (bodies in base64; a slow reader is told how
  many it missed). A second proxy can't take over a live socket; a stale file is replaced.
- **`pro-xy-native tail`** feeds those events into the window's own store, decoding, filters
  and search, and prints each finished request once, as a line (colored on a terminal) or
  JSON (`--json`, with `--bodies` the bodies as sent). It waits for a proxy, and follows it
  across restarts. A full-screen terminal UI can come later on the same socket.
- **`pro-xy-native rules`** lists, adds, removes and switches rules in `~/.pro-xyrc.json`,
  refusing (unless `--force`) a rule the proxy would skip (`plugins::check`, ADR-018); a running
  proxy reloads the file (ADR-019). `rules check` exits 1 on problems, for CI.
- **`pro-xy-native service`** writes and enables a systemd user unit running `--headless`
  (Restart=on-failure); `--at-boot` turns on lingering so it starts before anyone logs in.
  `--headless` now also stops cleanly on SIGTERM and removes its socket.
Consequences: No new dependencies (hand-written argument parsing and base64). Unix only.
Tested in `proxy/tests/control_socket.rs`, `app/src/cli/`, the live click test (the window's
proxy answers `status`), and by hand: headless with three `tail`s, `rules add` while running,
a restart under `tail`; and in a Fedora container with systemd, as an ordinary user: `service
install --at-boot`, traffic and `tail` through the service, `systemctl --user restart`, a
reboot (the proxy was running again before any login), `service uninstall`.

## ADR-023: X-Forwarded headers for replaced requests
Status: accepted (2026-12-12)
Context: A backend reached through URL replace sees the replaced address in Host. Spring
Security's OAuth2 login builds its `redirect_uri` from it (`http://localhost:8080/…/login/oauth2/
code/…`), so after the login the browser goes around the proxy, or the identity provider refuses
the URI. Header replace can't help: it only changes headers the request already has.
Decision: an option of the url-replace section, `"forwardedHeaders": true` (off by default, so
the plugin still matches Node's). When a replace applied, the request gets X-Forwarded-Host
(host and non-default port), X-Forwarded-Proto and X-Forwarded-Port of the URL before the first
replace, replacing any the client sent. Switched in the URL replace tab ("Send X-Forwarded
headers") and with `pro-xy-native rules forwarded-headers on|off`.
Consequences: The backend has to trust the headers (Spring Boot:
`server.forward-headers-strategy=framework`). X-Forwarded-For is not sent. Tested in
`proxy/tests/send.rs`, a click test, the rules tests, and by hand: the headless binary in front
of a server answering 302, with replaceBackHeaders rewriting its Location back.

## ADR-024: An MCP server for AI assistants
Status: accepted (2026-12-12)
Context: Debugging with an AI assistant meant screenshots of the window: the assistant couldn't
see the traffic, catch a request while the user reproduced a problem, check why a browser
refused the proxy's certificate, or change a rule itself.
Decision:
- **`pro-xy-native mcp`**: an MCP server on stdin/stdout (JSON-RPC 2.0 by hand, no new
  dependency). It reaches the running proxy through the control socket (ADR-022), so it works
  with the window, `--headless` and the service, and over SSH (`ssh host pro-xy-native mcp`
  as the MCP command). It follows the traffic into the window's own store (filters, search,
  decoding), and reconnects when the proxy restarts.
- **History in the proxy.** The hub keeps the last 500 requests' events (each body up to 1 MB,
  32 MB in all) and `{"cmd":"events","history":true}` replays them before the live ones, under
  one lock so nothing is missed or repeated. The window's proxy keeps it too.
- **Two more socket commands:** `send` (a request through the proxy's plugins, as the
  composer's) and `httpsCheck` (the CA's fingerprint, the certificate browsers get for a host,
  and a TLS handshake with the real server, checked as decrypted requests are).
- **Tools:** status, list_requests, get_request, wait_for_request, logs, https_check (read
  only); rules_list/add/remove/switch (the `rules` command's code and checks), set_option
  (forwardedHeaders, replaceBackHeaders, decryptHttps, listenAll, logLevel), send_request,
  replay, save_case (HAR).
- **Secrets masked by default.** What a tool returns goes into a model's context, so credential
  headers, cookie values, OAuth codes and tokens in URLs, forms and JSON, and JWTs are shown as
  `‹hidden: N chars …last4›`; `reveal: true` shows them for one call. save_case masks the HAR
  file unless told not to.
Consequences: up to 32 MB more memory in a busy proxy (the history). Unix only, like the
socket. Tested in `proxy/tests/control_socket.rs` (history, send, httpsCheck),
`app/src/mcp/tests.rs` (every tool against a real proxy, masking), and by hand over stdio with
a JSON-RPC client.
