# Equivalence harness

Holds the Rust proxy to Node pro-xy's behaviour (DECISIONS.md, ADR-005 and ADR-007).

```bash
node run.mjs record                                   # cases/*.json from Node pro-xy (app/proxy-bundle)
node run.mjs check ../target/debug/pro-xy-native      # the Rust build against them
node run.mjs check ../target/debug/pro-xy-native --case url-replace-basic
```

Each case gets its own HOME (config, `.auto-respond` files), a target server (`target.mjs`,
HTTPS for `tls` cases), and one request through the proxy. Compared: what the client gets
(status, reason, headers, body) and what the target receives (method, path, headers, body).
Ignored: `date`, hop-by-hop headers, `content-length` when it only restates the body length,
and the text of 502 bodies. Needs `npm ci` in `app/proxy-bundle` and `openssl`.

**Fixed Node bugs:** when a bug listed in `../KNOWN-BUGS.md` is fixed in Rust (only with the
user's yes), its case keeps Node's recording in `cases/` and the fixed result, with a `reason`,
goes in `fixed/<name>.json`. `check` compares against the fixed file and names those cases in
its summary. `record` never writes `fixed/`.
