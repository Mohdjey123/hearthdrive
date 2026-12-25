# Link page

The page that **Link from this PC** share links open, to download a file or
to review it (watch or view it, and comment). It runs
[iroh](https://iroh.computer) compiled to WebAssembly, so a browser can
download a shared file straight from the computer that has it: nothing is
uploaded anywhere.

- `src/lib.rs`: the browser side of the link protocol (see
  `crates/nexus-api/src/links.rs` for the computer's side).
- `web/index.html`, `web/link.js`: the page.
- `web/review.js`: review links. Videos play from the pieces ffmpeg makes on
  the computer, with [hls.js](https://github.com/video-dev/hls.js)
  (`web/hls.light.min.mjs`, version 1.7.5, unchanged; its licence is beside
  it), which loads only for them.
- `web/sw.js`: a service worker that turns what arrives into an ordinary
  browser download without holding the whole file in memory. Chrome and Edge
  on computers write straight to a file the person picks instead; iPhones and
  browsers without service workers keep the file in memory. It also lets the
  browser's player ask for parts of a song.

Everything the link needs is after the `#`, which browsers never send to the
page's server. The page is static and can be hosted anywhere over HTTPS.

## Building

```sh
scripts/build-link-page.sh dist/link-page
```

Needs the `wasm32-unknown-unknown` Rust target, `wasm-pack`, and clang for
ring's C code. On Windows, set `CC_wasm32_unknown_unknown` and
`AR_wasm32_unknown_unknown` to Visual Studio's `clang.exe` and
`llvm-ar.exe` (under `VC\Tools\Llvm\x64\bin`).

The website workflow publishes it at
<https://mohdjey123.github.io/hearthdrive/link/>, the page links use unless
another is set under **Sharing** → **Link settings**. Each release also
carries it as `hearthdrive-link-page.zip` for people who host their own copy.

Keep the `iroh` version here the same as the node's (`Cargo.toml` at the
repository root).

## Speed

Browsers cannot send UDP, so every download goes through a relay. The free
public relays run by n0 hold each computer to 0.4 to 1 Mbit/s (measured at
48 to 125 KB/s). Review links offer videos in 240p at about 300 kbit/s for that
reason, start with it, and move up when the connection carries more. A computer that uses its own relay (`NEXUS_RELAY`) is
limited only by that relay.
