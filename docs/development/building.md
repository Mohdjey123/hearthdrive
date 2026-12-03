# Building HearthDrive

## Repository layout

```
apps/desktop/          React + TypeScript UI (Vite, Tailwind) and the Tauri 2 shell (src-tauri/)
crates/
  nexus-common/        Shared types, errors, events, runtime discovery
  nexus-database/      SQLite access (SQLx); one database per node
  nexus-storage/       Storage roots, safe path resolution, file operations, drive detection
  nexus-indexer/       Scanner, filesystem watcher, background hasher, availability monitor
  nexus-security/      Argon2id, tokens, signed tickets, role checks
  nexus-network/       Peer-to-peer endpoint (iroh): device-key addressing, relays, connection cache
  nexus-devices/       Device identity keys (DPAPI), signed peer requests, replay guard, pairing links
  nexus-vdrive/        The virtual drive: a Windows Cloud Files sync root backed by the node
  nexus-api/           Axum REST + WebSocket API under /api/v1
  nexus-core/          Node lifecycle and the `nexus-service` binary
migrations/            SQL migrations (embedded at build time)
scripts/               Android build script
docs/                  Architecture and development notes
site/                  The website (GitHub Pages): plain HTML and CSS, published by .github/workflows/pages.yml
```

## Running it locally

Prerequisites: Rust (stable), Node.js 20+, and the [Tauri Windows prerequisites](https://v2.tauri.app/start/prerequisites/) (WebView2 ships with Windows 11). End users need none of these.

```bash
npm install
```

Run the desktop app. This builds the service and starts Tauri with hot reload; the shell starts `nexus-service` automatically:

```bash
npm run desktop
```

Or run just the service and use a browser. The service serves the built UI at http://127.0.0.1:47100:

```bash
npm run build:ui
```

```bash
npm run service
```

Tests:

```bash
cargo test
```

Service options: `--data-dir`, `--port`, `--ui-dir` (or `NEXUS_DATA_DIR`, `NEXUS_PORT`, `NEXUS_UI_DIR`). Data defaults to `%LOCALAPPDATA%\HearthDrive` (`%LOCALAPPDATA%\NEXUS Cloud` on a computer that ran NEXUS Cloud before the rename, which keeps using it). It holds the database, logs, `runtime.json` and the encrypted device key (`identity.key`), never your files.

Networking options:

| Variable | Effect |
| --- | --- |
| `NEXUS_RELAY` | `default` (public relays run by the iroh project), `off` (direct connections only), or a comma-separated list of your own relay URLs |
| `NEXUS_P2P_PORT` | UDP port for peer-to-peer traffic (defaults to the API port, 47100; a random port is used if it is taken) |
| `NEXUS_NETWORK=local` | Development: the endpoint binds loopback only with no relay, so only nodes on this computer can connect (two nodes with different `--port` and `--data-dir` can pair) |
| `NEXUS_RELAY_ONLY=1` | Diagnostics: never use direct paths, to see what a device on a far-away network experiences |

## Windows installer

```bash
npm run desktop:build
```

builds the service and the app in release mode and produces the installer (`.exe`) under `target/release/bundle/nsis/`. There is no MSI package any more: an MSI install cannot update itself. Ready-made builds are attached to the [GitHub releases](https://github.com/Mohdjey123/hearthdrive/releases). The installer puts `nexus-service.exe` and the web interface next to the app. It is not code-signed, so Windows SmartScreen will warn on first run.

## Android app

The Android app is the same node and the same interface, packaged with Tauri. The node runs inside the app, so the phone pairs and connects exactly like a computer does. A phone holds no storage of its own: it opens on the files of the computers it is paired with.

1. Build the APK (Android SDK and NDK, a JDK, and the Rust Android targets are required):

   ```bash
   scripts/build-android.sh aarch64 release
   ```

   `x86_64 debug` builds for the emulator. The script prints the APK's path. Release builds are signed with the key in `NEXUS_ANDROID_KEYSTORE` (see [Releasing](releasing.md)), or else with the local Android debug key so they install directly. Ready-made APKs are attached to the [GitHub releases](https://github.com/Mohdjey123/hearthdrive/releases).
2. Install it (`adb install -r <apk>`, or copy the file to the phone and open it).
3. Open the app, name the phone, and choose **Scan QR code**. On the computer, open **Devices** → **Add device** and approve the phone after comparing fingerprints.

Tap opens a file or folder; press and hold selects. Downloads are saved to the phone's `Download/HearthDrive` folder. The node runs while the app is open; the computers keep running on their own. Phone backup and sharing to HearthDrive are described in the [user guide](../guide.md).

The script exists because the Tauri CLI links the compiled library with a symbolic link, which Windows only allows in Developer Mode. The script copies the library instead.

## Error codes

[Error codes](../error-codes.md): what each code (`HD-2001`) means and what to do. They come from `crates/nexus-common/errors.json`, which the service and the app both use. To add one, put it there and in `catalog.rs`, then run `UPDATE_ERROR_DOCS=1 cargo test -p nexus-common`. Never change what a published code means.
