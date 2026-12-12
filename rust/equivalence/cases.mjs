// The recorded cases: a config (plugins and their sections) and one request each.
// {target} is the target server (127.0.0.1:port), {home} the case's HOME folder.

const ALL = ["pro-xy-header-replace", "pro-xy-cookie-replace", "pro-xy-url-replace", "pro-xy-ws-api", "pro-xy-delay", "pro-xy-auto-responder"];

const get = (url, headers = {}) => ({method: "GET", url, headers, body: ""});
const urlReplace = (replaces, extra = {}) => ({"pro-xy-url-replace": {disabled: false, replaces, replaceBackHeaders: ["location", "link"], ...extra}});
const toTarget = {name: "to-target", pattern: "//replace-me\\.test/", replacement: "//{target}/"};

export const CASES = [
  // Core forwarding
  {name: "core-get-text", request: get("http://{target}/hello?x=1&y=%20z")},
  {name: "core-get-json", request: get("http://{target}/json", {accept: "application/json", "X-Custom-Case": "Keep"})},
  {name: "core-post-json", request: {method: "POST", url: "http://{target}/echo", headers: {"content-type": "application/json"}, body: '{"a":1,"ü":"✓"}'}},
  {name: "core-put-chunked", request: {method: "PUT", url: "http://{target}/echo", headers: {"content-type": "text/plain"}, body: "chunked body", chunked: true}},
  {name: "core-delete", request: {method: "DELETE", url: "http://{target}/item/7", headers: {}, body: ""}},
  {name: "core-head", request: {method: "HEAD", url: "http://{target}/json", headers: {}, body: ""}},
  {name: "core-options", request: {method: "OPTIONS", url: "http://{target}/json", headers: {origin: "http://x.test"}, body: ""}},
  {name: "core-gzip-passthrough", request: get("http://{target}/gzip", {"accept-encoding": "gzip"})},
  {name: "core-redirect", request: get("http://{target}/redirect")},
  {name: "core-set-cookies", request: get("http://{target}/cookies", {cookie: "s=1; t=2"})},
  {name: "core-204", request: get("http://{target}/empty")},
  {name: "core-304", request: get("http://{target}/not-modified", {"if-none-match": '"x"'})},
  {name: "core-418-message", request: get("http://{target}/teapot")},
  {name: "core-500", request: get("http://{target}/error")},
  {name: "core-big-body", request: get("http://{target}/big")},
  {name: "core-chunked-response", request: get("http://{target}/chunked")},
  {name: "core-binary", request: get("http://{target}/binary")},
  {name: "core-connection-close", request: get("http://{target}/json", {connection: "close"})},
  {name: "core-unreachable-502", request: get("http://127.0.0.1:1/nothing")},
  {name: "core-no-plugins", plugins: [], request: get("http://{target}/plain")},

  // URL replace
  {name: "url-replace-basic", config: urlReplace([toTarget]), request: get("http://replace-me.test/json")},
  {name: "url-replace-groups", config: urlReplace([{name: "g", pattern: "//replace-me\\.test/v(\\d)/(\\w+)", replacement: "//{target}/api$1-$2"}]), request: get("http://replace-me.test/v2/users?id=3")},
  {name: "url-replace-chain", config: urlReplace([toTarget, {name: "path", pattern: "/old/", replacement: "/new/"}]), request: get("http://replace-me.test/old/x")},
  {name: "url-replace-back-location", config: urlReplace([toTarget]), request: get("http://replace-me.test/redirect")},
  {name: "url-replace-back-links", config: urlReplace([toTarget]), request: get("http://replace-me.test/links")},
  {name: "url-replace-disabled-item", config: urlReplace([{...toTarget, disabled: true}, {name: "other", pattern: "/json", replacement: "/plain"}]), request: get("http://{target}/json")},
  {name: "url-replace-disabled-section", config: urlReplace([{name: "p", pattern: "/json", replacement: "/plain"}], {disabled: true}), request: get("http://{target}/json")},
  {name: "url-replace-invalid-pattern", config: urlReplace([{name: "bad", pattern: "([unclosed", replacement: "x"}, {name: "p", pattern: "/json", replacement: "/plain"}]), request: get("http://{target}/json")},
  {name: "url-replace-no-match", config: urlReplace([{name: "p", pattern: "nomatch", replacement: "x"}]), request: get("http://{target}/json")},
  {name: "url-replace-dollar-amp", config: urlReplace([{name: "p", pattern: "/json", replacement: "$&-copy$$"}]), request: get("http://{target}/json")},
  {name: "url-replace-unicode", config: urlReplace([{name: "u", pattern: "caf%C3%A9", replacement: "cafe"}]), request: get("http://{target}/caf%C3%A9")},

  {name: "url-replace-to-https", tls: true, config: urlReplace([{name: "tls", pattern: "^http://replace-me\\.test/", replacement: "https://{tlsTarget}/"}]), request: get("http://replace-me.test/json")},

  // Header replace
  {name: "header-replace-response", config: {"pro-xy-header-replace": {disabled: false, replaces: [{urlPattern: "json", request: false, response: true, header: "Content-Type", pattern: "application/json", replacement: "text/plain"}]}}, request: get("http://{target}/json")},
  {name: "header-replace-response-multi", config: {"pro-xy-header-replace": {disabled: false, replaces: [{urlPattern: ".*", response: true, header: "set-cookie", pattern: "Path=/", replacement: "Path=/app"}]}}, request: get("http://{target}/cookies")},
  {name: "header-replace-request-lower", config: {"pro-xy-header-replace": {disabled: false, replaces: [{urlPattern: ".*", request: true, header: "x-env", pattern: "prod", replacement: "test"}]}}, request: get("http://{target}/hello", {"X-Env": "prod-1 prod-2"})},
  {name: "header-replace-request-mixed-case", config: {"pro-xy-header-replace": {disabled: false, replaces: [{urlPattern: ".*", request: true, header: "X-Env", pattern: "prod", replacement: "test"}]}}, request: get("http://{target}/hello", {"X-Env": "prod"})},
  {name: "header-replace-request-missing", config: {"pro-xy-header-replace": {disabled: false, replaces: [{urlPattern: ".*", request: true, header: "x-none", pattern: "^$", replacement: "added"}]}}, request: get("http://{target}/hello")},
  {name: "header-replace-url-no-match", config: {"pro-xy-header-replace": {disabled: false, replaces: [{urlPattern: "nomatch", response: true, header: "content-type", pattern: ".*", replacement: "x"}]}}, request: get("http://{target}/json")},
  {name: "header-replace-disabled", config: {"pro-xy-header-replace": {disabled: true, replaces: [{urlPattern: ".*", response: true, header: "content-type", pattern: ".*", replacement: "x"}]}}, request: get("http://{target}/json")},

  {name: "header-replace-invalid-pattern-502", config: {"pro-xy-header-replace": {disabled: false, replaces: [{urlPattern: "([", response: true, header: "x", pattern: "a", replacement: "b"}]}}, request: get("http://{target}/json")},

  // Cookie replace
  {name: "cookie-replace", config: {"pro-xy-cookie-replace": {disabled: false, replaces: [{urlPattern: ".*", pattern: "s=1", replacement: "s=99"}]}}, request: get("http://{target}/hello", {cookie: "s=1; t=s=1"})},
  {name: "cookie-replace-no-cookie", config: {"pro-xy-cookie-replace": {disabled: false, replaces: [{urlPattern: ".*", pattern: "^$", replacement: "added=1"}]}}, request: get("http://{target}/hello")},
  {name: "cookie-replace-invalid-pattern-502", config: {"pro-xy-cookie-replace": {disabled: false, replaces: [{urlPattern: "([", pattern: "s=1", replacement: "s=2"}]}}, request: get("http://{target}/hello", {cookie: "s=1"})},
  {name: "cookie-replace-url-no-match", config: {"pro-xy-cookie-replace": {disabled: false, replaces: [{urlPattern: "nomatch", pattern: "s=1", replacement: "s=2"}]}}, request: get("http://{target}/hello", {cookie: "s=1"})},

  // Delay
  {name: "delay-two-rules", config: {"pro-xy-delay": {disabled: false, rules: [{urlPattern: "hello", delay: 150}, {urlPattern: ".*", delay: "100"}]}}, request: get("http://{target}/hello"), minMs: 250},
  {name: "delay-no-match", config: {"pro-xy-delay": {disabled: false, rules: [{urlPattern: "nomatch", delay: 500}]}}, request: get("http://{target}/hello")},
  {name: "delay-after-url-replace", config: {...urlReplace([toTarget]), "pro-xy-delay": {disabled: false, rules: [{urlPattern: "127\\.0\\.0\\.1", delay: 100}]}}, request: get("http://replace-me.test/json"), minMs: 100},

  // Auto-responder
  {name: "auto-relative", files: {"users.json": '{"users":[]}'}, config: {"pro-xy-auto-responder": {disabled: false, responses: [{urlPattern: "/users$", status: 201, headers: {"content-type": "application/json", "x-a": ["1", "2"]}, target: "users.json"}]}}, request: get("http://{target}/users")},
  {name: "auto-absolute", files: {"{home}/abs.txt": "absolute"}, config: {"pro-xy-auto-responder": {disabled: false, responses: [{urlPattern: "abs", target: "{home}/abs.txt"}]}}, request: get("http://{target}/abs")},
  {name: "auto-method-match", files: {"post.txt": "posted"}, config: {"pro-xy-auto-responder": {disabled: false, responses: [{urlPattern: "/form", method: "post", target: "post.txt"}]}}, request: {method: "POST", url: "http://{target}/form", headers: {"content-type": "text/plain"}, body: "data"}},
  {name: "auto-method-mismatch", files: {"post.txt": "posted"}, config: {"pro-xy-auto-responder": {disabled: false, responses: [{urlPattern: "/form", method: "POST", target: "post.txt"}]}}, request: get("http://{target}/form")},
  {name: "auto-missing-file", config: {"pro-xy-auto-responder": {disabled: false, responses: [{urlPattern: "/json", target: "missing.json"}]}}, request: get("http://{target}/json")},
  {name: "auto-first-wins", files: {"one.txt": "one", "two.txt": "two"}, config: {"pro-xy-auto-responder": {disabled: false, responses: [{urlPattern: "/x", target: "one.txt", disabled: true}, {urlPattern: "/x", target: "two.txt"}, {urlPattern: ".*", target: "one.txt"}]}}, request: get("http://{target}/x")},
  {name: "auto-invalid-pattern-502", config: {"pro-xy-auto-responder": {disabled: false, responses: [{urlPattern: "([", target: "x.json"}]}}, request: get("http://{target}/json")},
  {name: "auto-no-target-502", config: {"pro-xy-auto-responder": {disabled: false, responses: [{urlPattern: "/json"}]}}, request: get("http://{target}/json")},
  {name: "auto-disabled-section", files: {"one.txt": "one"}, config: {"pro-xy-auto-responder": {disabled: true, responses: [{urlPattern: ".*", target: "one.txt"}]}}, request: get("http://{target}/json")},
  {name: "auto-after-url-replace", files: {"r.txt": "replaced then answered"}, config: {...urlReplace([toTarget]), "pro-xy-auto-responder": {disabled: false, responses: [{urlPattern: "^http://127", target: "r.txt"}]}}, request: get("http://replace-me.test/json")},
  {name: "auto-with-delay", files: {"d.txt": "late"}, config: {"pro-xy-delay": {disabled: false, rules: [{urlPattern: ".*", delay: 100}]}, "pro-xy-auto-responder": {disabled: false, responses: [{urlPattern: ".*", target: "d.txt"}]}}, request: get("http://{target}/json"), minMs: 100},
];

/** The plugins list for a case: all six by default, as the default config has them. */
export const pluginsOf = (c) => c.plugins ?? ALL;
