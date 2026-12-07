// Prepares proxy-bundle/node_modules (pro-xy and its plugins) for the app packages.
// Runs before `tauri build`; installs only when the folder is missing or out of date.

import {execFileSync} from "node:child_process";
import {existsSync, readFileSync, statSync} from "node:fs";
import path from "node:path";
import {fileURLToPath} from "node:url";

const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), "../proxy-bundle");
const marker = path.join(dir, "node_modules/.package-lock.json");
const lock = path.join(dir, "package-lock.json");

const fresh = existsSync(marker) && statSync(marker).mtimeMs >= statSync(lock).mtimeMs;
if (!fresh) {
  console.log("bundle-proxy: installing pro-xy and plugins into proxy-bundle/");
  const npm = process.platform === "win32" ? "npm.cmd" : "npm";
  // No bin links: packages can't hold symlinks everywhere, and the app runs pro-xy's script itself.
  execFileSync(npm, ["ci", "--no-bin-links", "--no-audit", "--no-fund", "--omit=dev"], {cwd: dir, stdio: "inherit"});
}
const version = JSON.parse(readFileSync(path.join(dir, "node_modules/pro-xy/package.json"), "utf8")).version;
const wsApi = JSON.parse(readFileSync(path.join(dir, "node_modules/pro-xy-ws-api/package.json"), "utf8")).version;
console.log(`bundle-proxy: pro-xy ${version}, pro-xy-ws-api ${wsApi}`);
