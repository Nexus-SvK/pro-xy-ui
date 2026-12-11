# Glossary

| Term (original) | Meaning | In Rust |
| --- | --- | --- |
| pro-xy | the Node HTTP forward proxy | `pro_xy::server::Proxy` |
| config (`~/.pro-xyrc.json`) | port, logLevel, plugins and one section per plugin | `pro_xy::config::Config` (wraps `serde_json::Value`) |
| plugin | runs for each request in `plugins` order; may change the request, hook the response, or answer | `pro_xy::plugins::Plugin` |
| end processing | a plugin answered the request itself (auto-responder) | `Outcome::Answered` |
| replace back headers | url-replace undoing its change in response headers like `location` | `UrlReplace::replace_back` |
| exchange | one request and its response, as the window lists it | `pro_xy::events::Exchange` (window side) |
| traffic event | request, response, body chunk, body end | `pro_xy::events::Event` |
| remote proxy | a Node pro-xy on another machine, watched through pro-xy-ws-api's socket | `app::remote::Remote` |
