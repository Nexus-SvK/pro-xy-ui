# pro-xy-ui

User interface for [pro-xy](https://github.com/adros/pro-xy), an HTTP debugging proxy. This is a personal fork of [adros/pro-xy-ui](https://github.com/adros/pro-xy-ui), rebuilt on Tauri 2 + TypeScript. The original NW.js + Angular 4 app (0.6.1) is in the history at commit `e4edb4a`, and upstream.

| Folder | What |
| --- | --- |
| [`docs/modernization-plan.md`](docs/modernization-plan.md) | the plan and its phases |
| [`tools/traffic/`](tools/traffic/) | record and replay proxy traffic, for development and tests without a live proxy |
| [`app/`](app/) | the new Tauri app ([developing it](app/README.md)) |
| [`app/proxy-bundle/`](app/proxy-bundle/) | the pro-xy and plugin versions shipped inside the packages |

## Install

Download the `.deb` (Ubuntu, Debian), `.rpm` (Fedora) or AppImage from the [releases](https://github.com/Nexus-SvK/pro-xy-ui/releases). pro-xy and its plugins are included; you need **Node.js 22.12 or newer**. Some distributions ship an older one (Ubuntu 24.04 has 18.19), so install it from nodejs.org, NodeSource or nvm (`nvm install 22`). The app finds nvm's Node even when started from the app menu, and skips a Node that is too old.

```bash
sudo apt install ./pro-xy-ui_*_amd64.deb      # Ubuntu 22.04 or newer
sudo dnf install ./pro-xy-ui-*.x86_64.rpm      # Fedora
```

Start **PRO-XY UI** from the app menu and click Start. If `~/.pro-xyrc.json` doesn't exist, the app offers to create a default one. A config from the old app works too: it needs `"pro-xy-ws-api"` in `"plugins"`.

## Releasing

1. Set the new version in `app/src-tauri/tauri.conf.json` and `app/package.json`.
2. Commit, then tag and push: `git tag v0.2.0 && git push origin v0.2.0`.
3. The [release workflow](.github/workflows/release.yml) builds the packages on Ubuntu 22.04 and attaches them to a **draft** release. Check it, then publish it; the app's update notice then points users to it.

**Signed auto-updates** (optional, later): generate a key pair with `npx tauri signer generate`, add the private key and its password as the repository secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, put the public key in `tauri.conf.json` under `plugins.updater.pubkey`, and add the updater plugin. Until then the app shows a notice with a link to the release.

## License

ISC, as the original (see [LICENSE](LICENSE)). Original work by Adrian Rakovsky.
