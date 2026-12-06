# pro-xy-ui

User interface for [pro-xy](https://github.com/adros/pro-xy), an HTTP debugging proxy. This is a personal fork of [adros/pro-xy-ui](https://github.com/adros/pro-xy-ui), being rebuilt on Tauri 2 + TypeScript.

| Folder | What |
| --- | --- |
| [`docs/modernization-plan.md`](docs/modernization-plan.md) | the plan and its phases |
| [`legacy/`](legacy/) | the original NW.js + Angular 4 app, kept until the new one reaches feature parity |
| [`tools/traffic/`](tools/traffic/) | record and replay proxy traffic, for development and tests without a live proxy |
| `app/` | the new Tauri app (from Phase 2) |

## License

ISC, as the original. Original work by Adrian Rakovsky.
