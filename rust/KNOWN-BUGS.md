# Known bugs kept from pro-xy and its plugins

The Rust proxy keeps these on purpose: a port keeps behaviour (DECISIONS.md, ADR-005), and
each is pinned by a recorded case. Fix one only with the user's yes, as its own change, and
update its case.

| # | Behaviour | Where | Case |
| --- | --- | --- | --- |
| 1 | header-replace looks up a **request** header by the name as written in the config, but Node's names are lowercase: `"header": "X-Env"` never matches. | `plugins/header_replace.rs` | `header-replace-request-mixed-case` |
| 2 | header-replace and cookie-replace test an empty value too, so a pattern that matches `""` (like `^$`) **adds** the header or cookie. | `plugins/header_replace.rs`, `plugins/cookie_replace.rs` | `header-replace-request-missing`, `cookie-replace-no-cookie` |
| 3 | An invalid pattern in header-replace, cookie-replace or auto-responder fails **every** matching request with a 502 (URL replace and delay 1.0 skip the rule and warn once instead). | the three plugins | `header-replace-invalid-pattern-502` |
| 4 | An auto-responder rule without `"target"` fails matching requests with a 502. | `plugins/auto_responder.rs` | `auto-no-target-502` |

Fixed: #5, pro-xy listening on every network interface (ADR-015, 2026-12-12).

Not bugs, but differences from Node to know about:
- The proxy listens on this machine only unless `"listenAll": true` (ADR-015).
- HTTPS (CONNECT) is tunnelled; Node pro-xy dropped it (ADR-016).
- Regular expressions run on UTF-8 text, not UTF-16 code units: patterns that count or split
  characters outside the Basic Multilingual Plane (emoji) can match differently.
- Unknown plugin names are logged and skipped; Node pro-xy failed to start.
- 502 bodies say what went wrong in similar words (`connect ECONNREFUSED 127.0.0.1:1`), not
  always Node's exact text.
