pro-xy-native: pro-xy and its window in one Rust binary (the rust-native branch of
github.com/Nexus-SvK/pro-xy-ui; experimental, not the released app).

No Node.js and no WebKit needed. Same ~/.pro-xyrc.json, same plugins (built in), same log file.

Install:     ./install.sh          (to ~/.local, no sudo)
Uninstall:   ./uninstall.sh

Runs on Ubuntu 22.04 or newer, Fedora and other x86_64 Linux with OpenGL (Mesa or a GPU
driver). The Node pro-xy and this app use the same port: stop one before starting the other.
Closing the window stops the proxy; `pro-xy-native --headless` runs only the proxy.
