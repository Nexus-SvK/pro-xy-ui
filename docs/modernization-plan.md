# pro-xy-ui modernization plan

**Decisions:** the new window is **Tauri 2 + TypeScript**. The proxy stays on **Node** (`pro-xy` and its plugins), and only the socket plugin `pro-xy-ws-api` gets upgraded.

## Where it stands today

| Part | Today | Problem |
| --- | --- | --- |
| Shell | NW.js 0.34 (2018) | bundles an old Chromium with known security holes; ~150–300 MB RAM |
| UI | Angular 4, rxjs 5, Material beta, SystemJS | all unmaintained; builds only with 2017-era tooling |
| Socket API | `pro-xy-ws-api` 0.1.11 on socket.io 1.5, log4js 0.6 | 2016 protocol. It refuses sockets that don't arrive on a loopback address (unless `allowRemoteConnect` is set), but it has **no token and no origin check**: any web page open in your browser can connect to `localhost:<port>`, read all traffic, change the config or kill the proxy |
| Memory | unlimited rows by default; every request keeps its raw chunks *and* its decoded text | grows without limit over a session |
| Rendering | header getters copy objects on every access; Angular calls them on every refresh | wasted work per row |

**The protocol is small**, which makes a clean swap realistic:
- **Proxy → UI:** `config`, `request`, `response`, `request-body-chunk`, `response-body-chunk`, `request-body-end`, `response-body-end`
- **UI → proxy:** `configupdate`, `configreplace`, `kill`

## Target architecture

```
┌──────────────── Tauri 2 app (one binary) ─────────────────┐
│ Frontend: TypeScript + Svelte 5 + Vite                     │
│   views · virtualized request list · socket.io-client 4    │
│   Web Worker for gunzip + JSON format of large bodies      │
│ Rust side (Tauri commands):                                │
│   start / kill / restart pro-xy (child process)            │
│   read / write ~/.pro-xyrc.json · tail ~/pro-xy-logs       │
│   composer requests through the proxy (reqwest)            │
│   open file in system editor · update check                │
└─────────────────────────┬─────────────────────────────────┘
                          │ socket.io 4 (127.0.0.1 + token)
┌─────────────────────────┴─────────────────────────────────┐
│ Node: pro-xy core + plugins (unchanged)                    │
│       pro-xy-ws-api 1.0 (upgraded)                         │
└────────────────────────────────────────────────────────────┘
```

**Why Svelte:** it has a small runtime and simple reactivity for a list that streams in constantly. React works too, if it's more familiar to you; the plan doesn't depend on which you pick.

**Memory rules, built in from the start:**
- Default row limit of 1,000, configurable.
- Free the raw chunks once a body is decoded.
- Keep at most the first 1 MB of each body in memory for display, with a "load full body" action.
- Format big JSON bodies in a worker, off the main thread.
- Target: under 150 MB with 1,000 captured requests.

## Phases

### Phase 0: groundwork (S) — done
Forks created, NW.js app moved to `legacy/`, the traffic tools are in `tools/traffic/` with a fixture recorded from a real pro-xy, and the parity checklist is tracked as issues #1–#15.

- **Personal forks** of `adros/pro-xy-ui` and `adros/pro-xy-ws-api` on your GitHub account. The upgraded ws-api is installed straight from the fork's git URL (`npm i -g github:<you>/pro-xy-ws-api#v1.0.0`), so nothing needs publishing to npm. Keep the original license and credit, and rename the app (for example "pro-xy-ui next") so it isn't confused with the upstream package.
- New repo layout: `app/` (Tauri), and `legacy/` (the current NW.js app, kept until reaching feature parity).
- **Traffic recorder:** a small Node script that connects to the current proxy and saves every socket event to a `.jsonl` file. Replaying those files lets the UI be developed and tested without a live proxy, and gives fixed test data (gzip, JSON, large bodies, binary, websockets).
- Write the feature-parity checklist below as issues.

### Phase 1: socket API (S–M) — done
`pro-xy-ws-api` 1.0.0 is on the `v1` branch of the fork, with 13 tests, and was checked against a real pro-xy 0.2.1. Two choices differ from the list below:
- **The token is optional for local use and required for remote access.** Any program running as you can read `~/.pro-xyrc.json` anyway, so locally the origin check is what blocks web pages. With `allowRemoteConnect` and no token, the plugin stays local-only and logs why.
- **socket.io 2 clients are still accepted,** so the legacy app keeps working next to the new one until the cut-over.

The fixture in `tools/traffic/` is now recorded from 1.0.0 over socket.io 4.

Original list:
`pro-xy-ws-api` → 1.0:
- socket.io 1.5 → 4.x; log4js 0.6 → 6.
- Accept local connections only by default, with an opt-in setting for remote access.
- A token read from the config file and checked on connect, plus an origin check, so web pages in a browser can't connect.
- **Fix: IPv4 connections are refused on modern Node.** The loopback check compares the socket's local address to `127.0.0.1` or `::1` exactly, but pro-xy listens on both IPv4 and IPv6, so IPv4 shows up as `::ffff:127.0.0.1`. Today only `localhost` (which resolves to `::1`) works. Found while recording in Phase 0.
- **Fix: responses sent with `res.end(body)` are missing their body and headers**, for example pro-xy's own 502 error message. The plugin hooks `writeHead` and `write` but not `end`, and it reads headers from the deprecated `res._headers`. Use `getHeaders()` and hook `end` too.
- A `hello` event with the protocol version, so the UI can show "proxy too old" instead of failing silently.
- Optional server-side body cap: send at most N bytes of each body, plus a `truncated` flag.
- Test it against the current `pro-xy` 0.2.x with the recorder from phase 0.

### Phase 1b: the other old plugins (S) — done
Forked `pro-xy-url-replace` and `pro-xy-delay`, each now 1.0.0 with no dependencies and tests. The other plugins (`header-replace`, `cookie-replace`, `auto-responder`) have no dependencies and use no deprecated APIs, and the `pro-xy` core is already current, so they stay upstream.
- **url-replace:** the unused `log4js` 0.6 and `diff` 3 are removed (they caused the deprecation warnings at startup), and `url.parse` is replaced by `URL`. Bugs fixed:
  - An invalid pattern made every request fail with a 502.
  - A replace that only removed text corrupted the replaced-back headers.
  - Headers passed to `writeHead` were not replaced back.
  - Only the first URL in a `Link` header was replaced back.
- **delay:** `bluebird` is replaced by Node's own timers. Delays written as strings used to be joined as text; an invalid pattern made every request fail with a 502.
- Checked in a real pro-xy 0.2.1: replace, replace-back and delay work, and nothing is printed on stderr at startup.
- Found while doing this: the new app's default config wrote `"delays"` for pro-xy-delay instead of `"rules"`. Fixed.

### Phase 2: Tauri skeleton and connection (M) — built, awaiting a manual click-through
The app is in `app/`: Tauri 2 + Svelte 5, with a Tauri-free Rust crate (`app/core`) for the config, starting pro-xy and the log. Checked so far:
- the built app (production origin `tauri://localhost`) connects to a real pro-xy with pro-xy-ws-api 1.0 and its default access rules;
- starting a real pro-xy works and its deprecation warnings no longer count as a failure;
- the window, against the replay server in a browser: status, kill, title, switching to the logs on disconnect.

Clicked in the native window so far: Start (it created the default config and connected). Not yet: Kill, Restart, the pro-xy log view.

- `create-tauri-app` with Svelte + TypeScript; Rust commands for config read/write, starting and stopping the proxy, and tailing the log.
- **Connection** view: connect, start, kill and restart the proxy, connect to a remote proxy, status indicator.
- **Logs** view: tail the log, with line count and refresh interval settings.
- The window title lists active URL replaces, as today.
- **Done when:** the app starts the proxy, connects and shows its log on Linux.

### Phase 3: traffic (L), the core of the app — built, awaiting a click-through in the native window
The layout follows the legacy app: the request list on the left, Inspector and Logs tabs on the right, with a draggable divider. Code: `app/src/lib/traffic/` (store, decoding, filters, find) and `app/src/lib/components/` (list, inspector, find bar, menus).

Checked (37 tests, plus the window in a browser against the replay server):
- **10,000 requests:** published in 2 ms; the list renders about 57 rows at a time. A wheel-sized scroll step costs 1.4 ms (median) and 4.8 ms (95th percentile); jumping 100 rows costs 12 ms (median). Filtering 10,000 rows takes 3–14 ms per keystroke.
- **Memory:** 1,000 exchanges with ~50 KB of formatted JSON each take about 50 MB of heap (target: under 150 MB).
- Gzip and JSON decoding, binary bodies, cut bodies, find with 4,000+ matches, the copy menu, the column menu, the remembered split, columns and filters.

Changes from the plan and from the legacy app:
- **No "load full body" action:** bytes past the limit are never kept, so there's nothing to load later. Instead the body limit is a setting in the toolbar (default 1 MB), and a cut body says how much was kept.
- **The filters apply to the whole list, including requests already captured** (the legacy app applied them only to new requests).
- **Find searches the inspector only,** not the whole window.
- **A selected request stays in the inspector** after the row limit drops it from the list, with a note.
- **The list stays in place while you read:** when old rows drop off the top, the rows in view don't move.
- **pro-xy restarting** (its ids start again at 1) no longer mixes up requests.
- New optional columns, Size and Time, are off by default. Compose, Replay and "Save as auto response" are in the menu but disabled until Phases 4 and 5.

Not yet checked in the native window: copying to the clipboard (WebKitGTK may refuse it, see risk 2) and gzip decoding there (it relies on WebKit's `DecompressionStream`; without it the body says so).

Original list:
- **Request list:** virtualized rows, configurable columns, row limit, "replaced only" filter, URL regex filter, clear, column widths remembered.
- **Inspector:** request and response headers and bodies, gzip decoding, JSON pretty-print with sorted keys (in a worker), flags such as `[GZIP decoded]` and `[UNPARSABLE JSON]`.
- **Context menus:** copy URL, headers, body, or the whole request (today's head and body menus).
- **Find** in the inspector, replacing the rangy library with a modern text search plus highlight.
- **Done when:** a recorded session of 10,000 requests scrolls smoothly and stays under the memory target.

### Phase 4: configuration (M) — built, awaiting a click-through in the native window
New tabs next to the inspector: **URL replace**, **Auto responder**, **Delay** and **Config**. Code: `app/src/lib/config/` and `app/src/lib/components/ConfigList.svelte`, `RawConfig.svelte`.

What they do:
- **The three lists** switch the section and each rule on and off, like the legacy views. New: add, edit, duplicate, reorder (right-click; order matters for URL replace and the auto responder) and delete with Undo. The form checks regular expressions, numbers and header JSON before saving.
- **Every change is sent to pro-xy as the whole config** (`configreplace`), built on the latest config, and counts as saved only when pro-xy sends it back. If pro-xy doesn't confirm within 4 seconds, the view says so.
- **Auto responder:** the target file opens in the system editor (created empty if missing, as before). "Delete with response file" only deletes inside `~/.auto-respond`; files kept elsewhere are left alone.
- **Save as auto response** (traffic menu) writes the decoded body to `~/.auto-respond` (never overwriting an existing file) and adds a rule matching exactly that URL and method. It drops transfer headers (`content-length`, `content-encoding`, `transfer-encoding`…), since the saved body is decoded. The new rule goes **first**, so it wins over broader rules. Binary or cut bodies can't be saved: the app doesn't have them in full. As in the legacy app, a JSON body is saved formatted.
- **Config:** the whole config as JSON, with the error position for invalid JSON. **Save shows a diff first** (the legacy app had it as a separate button). If plugins changed, it offers to restart pro-xy, since plugins load only at start. If the port changed, the app follows pro-xy to the new port. If the config changes elsewhere while you edit, a banner says so. Unsaved edits survive switching tabs.
- **Plugins check:** a banner, not a pop-up at start as before, when the plugins differ from the recommended list. "Compare…" shows both lists and offers "Use recommended" (with a restart), or "Keep mine", which is remembered.

Checked: 21 new tests, including the saver against the replay server. An optional test checks that a real pro-xy with pro-xy-auto-responder serves a saved response with the right status, body and headers (passes). In a browser against the replay server: add with validation, toggle, delete and undo, the window title following the replaces, the diff before saving, the outside-change banner and the plugins dialog.

Found and fixed while testing:
- The dialog started on its close button, so typing went into the wrong fields.
- Switching tabs threw away unsaved edits in the Config tab.

Not yet checked in the native window: Save as auto response, opening and deleting response files, restarting after a plugins change, following a port change.

Also done: the `ws` package (used by socket.io) is now 8.23.1 everywhere, for a memory-exhaustion advisory (GHSA-37g9-w4hg-h9qr). Your installed pro-xy already had it. `npm audit` still lists SvelteKit advisories; they concern server features this static app doesn't use, and fixing them needs SvelteKit 3.

Original list:
- Views for **URL replace**, **delay** and **auto-responder**, using the same list editor as today's shared list base.
- **Raw config editor** with the diff dialog before saving (`diff` v5+) and the **plugins** dialog.
- Header and cookie replace are edited in the raw config today; keep that, or add small views if wanted.

### Phase 5: composer and extras (S–M) — built, awaiting a click-through in the native window
- **Composer tab:** the legacy text format (`METHOD URL`, headers, blank line, body), kept between runs, with parse errors by line. Send (Ctrl+Enter) goes from Rust (`reqwest`) through pro-xy, so the request also shows in the list. The composer shows the response: status, time, headers, and the body decoded like in the inspector. Only `http://` URLs, as before: pro-xy doesn't tunnel HTTPS. Redirects are shown, not followed.
- **Compose** (traffic menu) opens it prefilled with the captured request. It uses the original URL when pro-xy replaced it, and leaves out headers the client sets itself (`host`, `content-length`, `connection`…), since a captured Host would be wrong once the URL is edited.
- **Replay** (traffic menu) sends the captured request again at once; the result shows as a new row and a short notice. Like the legacy app, a JSON body goes out as shown (formatted). Binary and cut request bodies can't be replayed.
- **Open ▾** in the top bar: the config file, the log file and the auto-response folder in the system's apps (the legacy right-click "Open" menu).
- **Update notice:** once a day, the app asks GitHub for the latest release of the fork and shows a dismissible banner if it's newer. It can be switched off in the connection settings. There are no releases yet, so it stays quiet; the full Tauri updater (signed downloads) belongs with the packaging in Phase 6.

Checked: 12 new tests; Rust tests with a stand-in proxy; and, against a real pro-xy, a composed POST reaching the target server with its body and the answer coming back. In a browser: Compose prefill, parse errors, the Open menu. Fixed on the way: starting pro-xy now sets HOME on the process itself instead of relying on the inherited one (two tests changing HOME at once made one fail).

Not yet checked in the native window: sending and replaying, the Open menu, the update banner.

Original list:
- **Composer:** edit and send a request, prefilled from a captured one. Send it from Rust with `reqwest` through the proxy. That replaces today's hack of switching NW.js's own proxy setting.
- App menu: open the config or log file in the system editor (Tauri opener plugin).
- Update check: GitHub releases with the Tauri updater, replacing the npm registry check.

### Phase 6: packaging and cut-over (S–M) — packages and workflows built; cut-over pending
- **Packages:** `.deb`, `.rpm` and AppImage, built on Ubuntu 22.04 (glibc 2.35), so they run on Ubuntu 22.04+ and Fedora. **pro-xy and its plugins are bundled** (pinned in `app/proxy-bundle/`, 7 MB), so only Node 22.12+ must be installed (not 22.0: pro-xy `require()`s the ES-module-only `httpxy`). The app checks the version of each Node it finds and explains when all are too old; Ubuntu 24.04's packaged Node 18 was the first report. Deb dependencies: WebKitGTK 4.1 and GTK 3.
- **Starting pro-xy:** the path from the connection settings, else the bundled copy, else `pro-xy` on PATH (the settings show which). Node scripts run as `node <script>` with a Node the app finds itself: PATH, nvm (newest), volta, or the usual folders. Started from the app menu, PATH doesn't include nvm's Node.
- **GitHub Actions:** `ci.yml` runs on every push to `master` and `modernize` and on pull requests: types, Vitest, fmt, clippy, Rust tests, the traffic tools, and the tests against the bundled real pro-xy. `release.yml` builds the packages on `v*` tags into a draft release, after checking that the tag matches the app version.
- **Checked:** all three packages built in an Ubuntu 22.04 container. The `.deb` installed on a clean Ubuntu 22.04 with Node only under `~/.nvm`; the bundled pro-xy started there with all six plugins and nothing on stderr; the installed app and the AppImage ran and connected. All CI steps passed in a clean container (the workflow itself runs once pushed).
- **Not done:** the signed Tauri updater needs a key pair and repository secrets, which you have to create (steps in the root readme). Until then the update notice links to the release. Windows and macOS builds are not set up.
- **Cut-over:** the NW.js app was removed from `legacy/` after v0.1.0; it stays in the history (0.6.1, commit `e4edb4a`).

Original list:
- Builds: `.deb` and AppImage for Ubuntu (the work laptop), `.rpm` for Fedora; Windows and macOS optional.
- GitHub Actions: lint, tests, build on every push; release artifacts on tags.
- **Node stays a requirement** for the proxy. The app looks for `pro-xy` on `PATH` or in a configured path, and shows the install command if it's missing. Bundling Node as a Tauri sidecar is a later option.
- Run the old and new apps side by side for a week of real use, then move NW.js to `legacy/` and stop shipping it.

## Feature parity checklist

Each item was a GitHub issue labeled `parity`; all were closed with the v0.1.0 release. Still to do: a click-through in the native window (only Start was checked there).

- [x] #1 Connect, start, kill and restart the proxy; connect to a remote proxy
- [x] #2 Logs view
- [x] #3 Request list: columns, row limit, replaced-only, URL filter, clear
- [x] #4 Inspector: headers, bodies, gzip, JSON formatting, flags
- [x] #5 Context menu: copy, compose, replay, save as auto response
- [x] #6 Find with highlight and next
- [x] #7 URL replace editor
- [x] #8 Delay editor
- [x] #9 Auto-responder editor
- [x] #10 Raw config editor + diff dialog + plugins dialog
- [x] #11 Composer
- [x] #12 Window title shows active replaces
- [x] #13 Open config and log file from the menu
- [x] #14 Update notice
- [x] #15 Remembered layout (split width, columns, filters)

## Testing

- **Unit (Vitest):** composer parsing, body decoding and formatting, filters.
- **Rust (`cargo test`):** config read/write, proxy process handling.
- **Replay tests:** feed recorded `.jsonl` sessions to the UI and check the list and inspector.
- **End to end:** `tauri-driver` (WebDriver) on Linux against a real proxy, covering start, capture, inspect, edit config, kill.
- **Memory check in CI:** replay 10,000 requests and fail the build if memory exceeds the target.

## Risks and open questions

1. **Ownership (decided: personal fork):** both `pro-xy-ui` and `pro-xy-ws-api` are ISC-licensed, so forking and modifying them is fine as long as the license notice stays. Upstream can still receive the ws-api changes later as a pull request, if wanted.
2. **WebKitGTK differences:** Tauri on Linux uses WebKitGTK, not Chromium. Test the rendering and the clipboard early, in phase 2.
3. **Large bodies:** the old app shows full bodies. The new one caps display at 1 MB per body by default. Is that acceptable?
4. **Remote connection:** with the token and `127.0.0.1` defaults, remote use needs an explicit opt-in. Is anyone using it today?
5. **Node requirement:** fine for developers, but a sidecar would be needed later for a true single install.

## Order of work

Phase 0 → 1 → 2 → 3 → 4 and 5 (either order) → 6. Phases 2 and 3 are most of the effort. After phase 3 the new app is already usable day to day for watching traffic, with config still edited in the old app or the raw JSON.
