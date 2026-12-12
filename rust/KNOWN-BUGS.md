# Known bugs from pro-xy and its plugins

The Rust port first kept these on purpose: a port keeps behaviour (DECISIONS.md, ADR-005),
and each is pinned by a recorded case. All are now fixed, each with the user's yes. A fixed
case keeps Node's recording in `equivalence/cases/` and is checked against
`equivalence/fixed/` (equivalence/README.md). A new Node bug found later goes in a table here
and is kept until the user says to fix it.

None are kept now.

Fixed:
- #1, 2026-12-12: header-replace looked up a request header by the name as written in the
  config, but Node's names are lowercase, so `"header": "X-Env"` never matched. Now found
  whatever the case. Case `header-replace-request-mixed-case` is checked against
  `equivalence/fixed/` instead of Node's recording.
- #2, 2026-12-12: header-replace and cookie-replace tested a missing request header or
  cookie header as `""`, so a pattern matching `""` (like `^$`) added it. A missing one is now
  left alone; one present with an empty value is still tested. Cases
  `header-replace-request-missing` and `cookie-replace-no-cookie` are checked against
  `equivalence/fixed/`.
- #3, 2026-12-12: an invalid pattern in header-replace, cookie-replace or auto-responder
  answered 502 to every matching request. The rule is now skipped and a warning logged once,
  as URL replace and delay already did; the other rules still apply. Cases
  `header-replace-invalid-pattern-502`, `cookie-replace-invalid-pattern-502` and
  `auto-invalid-pattern-502` keep Node's 502 in `cases/` and are checked against `fixed/`.
- #4, 2026-12-12: an auto-responder rule without a string `"target"` answered 502 to every
  matching request. It is now skipped and a warning logged once (per URL pattern); the rules
  after it still apply. Case `auto-no-target-502` is checked against `fixed/`.
- #5, 2026-12-12: pro-xy listened on every network interface (ADR-015).

Not bugs, but differences from Node to know about:
- The proxy listens on this machine only unless `"listenAll": true` (ADR-015).
- HTTPS (CONNECT) is tunnelled; Node pro-xy dropped it (ADR-016).
- Regular expressions run on UTF-8 text, not UTF-16 code units: patterns that count or split
  characters outside the Basic Multilingual Plane (emoji) can match differently.
- Unknown plugin names are logged and skipped; Node pro-xy failed to start.
- 502 bodies say what went wrong in similar words (`connect ECONNREFUSED 127.0.0.1:1`), not
  always Node's exact text.
