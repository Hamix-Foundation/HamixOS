<img src="../docs/images/nook-browser.svg" width="96" alt="Nook Browser logo">

# Nook Browser

A web browser written from scratch in Rust: its own TLS, HTTP, HTML, CSS, JavaScript, images and layout.
Everything that belongs only to the browser lives in this directory, so it can move to a repository of its own.

Names: `nook-browser*` is the application a person sees, `hxweb*` is the engine and its parts.

| Directory | Crate | Contents |
|---|---|---|
| `app`, `app/core` | `nook-browser`, `nook-browser-core` | the window on HamixOS: tabs, address bar, history |
| `wayland` | `nook-browser-wayland` | the Wayland window shared by Linux and HamixOS (`nook-browser --wayland`) |
| `linux` | `nook-browser-linux` | the Linux program: that window, the sandboxed processes and rustls (`cargo xtask nook-browser-linux`) |
| `processes` | `hxweb-processes` | HamixOS programs: `hxweb-page` (one per tab), `hxweb-fetch` (network), `nook-browser-wayland` |
| `engine` | `hxweb` | HTML, CSS, layout, SVG, forms, DOM bindings |
| `js` | `hxweb-js` | JavaScript |
| `net` | `hxweb-net` | HTTP, cookies, cache, origin rules |
| `tls` | `hxweb-tls` | TLS and X.509 |
| `brotli` | `hxweb-brotli` | compression; pictures and gzip come from `userland/image` and `userland/inflate` |
| `scene` | `hxweb-scene` | the page as a list of things to draw, and its painter |
| `webgl`, `gpu` | `hxweb-gl`, `hxweb-gpu` | WebGL on the processor and on a GPU |
| `media` | `hxweb-media` | video and sound through FFmpeg |
| `sandbox` | `hxweb-sandbox` | process confinement on Linux |
| `wire` | `hxweb-wire` | messages between the processes |
| `fuzz` | `hxweb-fuzz` | damaged input for everything that reads foreign bytes |
| `roots` | | trusted certificate authorities |

What it still takes from HamixOS: `hxdraw`, `hxfont`, `hxsign` and, on HamixOS itself, `hxposix`, `hxrt`, `hxproto`,
`hxdisplay` and the Nook toolkit.

Documentation (in Ukrainian): [docs/BROWSER.md](docs/BROWSER.md).
