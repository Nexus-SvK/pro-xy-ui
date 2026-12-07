# Bundled pro-xy

The app packages (`.deb`, `.rpm`, AppImage) ship pro-xy and its plugins from this folder, so only Node.js 22.12+ has to be installed (pro-xy loads its ES-module dependency `httpxy` with `require()`, which older Node refuses). `npm ci` here before `npm run tauri build`; the release workflow does that.

The app uses, in this order: the path set in the connection settings, this bundled pro-xy, a `pro-xy` on `PATH`. To change versions, edit `package.json`, run `npm install`, and commit the lockfile.
