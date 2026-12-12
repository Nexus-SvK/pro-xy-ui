# Map: pro-xy-ui as one Rust binary

**Goal:** one binary, `pro-xy-native`, that does what the Tauri app plus Node pro-xy do, in a
fraction of the memory (ADR-001, ADR-009). Decisions: [DECISIONS.md](DECISIONS.md). Terms:
[GLOSSARY.md](GLOSSARY.md). Reference: `app/` (Tauri window) and `app/proxy-bundle/` (pro-xy and
plugins).

| Wave | Unit | State |
| --- | --- | --- |
| 0 | Comparison harness and recorded cases (`equivalence/`) | done: 56 cases, Node recorded twice with no noise |
| 1 | Config file: read, write with tabs, defaults (`proxy/src/config.rs`) | done |
| 1 | JavaScript regexes and replacements (`proxy/src/jsregex.rs`) | done |
| 1 | Proxy server: forward HTTP, buffer bodies, 502 on errors (`proxy/src/server.rs`) | done |
| 1 | Plugins: url-replace, header-replace, cookie-replace, delay, auto-responder | done |
| 1 | Traffic events and capture limits (`proxy/src/events.rs`) | done |
| 1 | Headless mode and log file (`app/src/main.rs`) | done |
| 2 | Window: request list, inspector, find, copy | done |
| 3 | Config views: URL replace, auto responder, delay, raw config with diff | done |
| 4 | Composer, replay, logs, start/stop, title | done |
| 5 | Memory check, packaging, CI | done |
| 6 | Watch a remote Node pro-xy (ADR-014) | done |
| 7 | Listen on this machine only (ADR-015), tunnel HTTPS (ADR-016) | done |
| 8 | Copy as curl, HAR export (ADR-017) | done |
| 9 | Rule checks while editing (ADR-018) | done |
| 10 | Reload the config file when it changes (ADR-019) | done |
| 11 | Pause capture; status and method filters | done |
| 12 | Setup dialog: proxy address and how to use it | done |
| 13 | Compare two responses | done |
| 14 | Import HAR (dialog, drag and drop, command line) | done |
| 15 | Search requests (URLs, headers, bodies) | done |
| 16 | Click-through tests of the window (ADR-020) | done |
| 17 | HTTPS decryption with local Root CA and Export HAR file-save dialog (ADR-021) | done |
| 18 | Terminal commands (tail, status, rules) and a systemd user service (ADR-022) | done |
| 19 | X-Forwarded headers for replaced requests, for OAuth2 logins (ADR-023) | done |
| 20 | MCP server for AI assistants, proxy history (ADR-024) | done |

Status (2026-12-12): all waves done. Window checked by screenshots on Fedora and on a clean Ubuntu 22.04 (Mesa). Memory: ~95 MB idle, ~102 MB with 1,000 requests kept, against ~245/~357 MB before (README.md). The Rust proxy matches all 58 cases (`node equivalence/run.mjs check target/debug/pro-xy-native`), 7 of them against a fixed Node bug instead of Node's recording (2026-12-12). Kept and fixed bugs: [KNOWN-BUGS.md](KNOWN-BUGS.md).

Out of scope (ADR-003, ADR-014): Node plugins, watching pro-xy-native --headless remotely.
