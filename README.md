<div align="center">

# HearthDrive

**Your devices. Your storage. One cloud.**

![License: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-F5CB5C?labelColor=242423)
![Platforms: Windows | Android](https://img.shields.io/badge/platforms-Windows%20%7C%20Android-F5CB5C?labelColor=242423)
![Rust](https://img.shields.io/badge/backend-Rust%20%2B%20Axum-F5CB5C?labelColor=242423)
![Tauri 2](https://img.shields.io/badge/app-Tauri%202%20%2B%20React-F5CB5C?labelColor=242423)

**[Website](https://mohdjey123.github.io/hearthdrive/)** · **[Download](../../releases/latest)** · [Microsoft Store](https://apps.microsoft.com/detail/9n38f05grtpd) · [Release notes](docs/releases)

</div>

HearthDrive turns the computers you already own into one private cloud. Install it on each one, pick the folders and drives you want, and pair them with a link or a QR code. From then on you can open any file on any of them from the others, or from your Android phone, on any network.

Your files stay on your own machines, right where they are, and devices talk to each other over end-to-end encrypted connections. Free and open source, with no account and no subscription.

![The Globe page: this computer and four connected devices on a dark Earth, with a file on its way to one of them](site/img/globe.webp)

<table>
<tr>
<td width="50%"><img src="site/img/photos.webp" alt="The Photos page: pictures grouped by month"></td>
<td width="50%"><img src="site/img/devices.webp" alt="The Devices page with two paired computers, both online"></td>
</tr>
<tr>
<td>Photos from every folder you added, by month</td>
<td>Paired devices, whether they are online and how they connect</td>
</tr>
<tr>
<td><img src="site/img/overview.webp" alt="The Overview page: storage across two devices and recent files"></td>
<td align="center"><img src="site/img/phone.webp" width="200" alt="The Android app showing photos kept on another computer"></td>
</tr>
<tr>
<td>Storage across all your devices, and recent files</td>
<td>The Android app, browsing photos kept on the laptop</td>
</tr>
</table>

The screenshots show demo devices with sample files.

## What it does

- Browse, search, preview and stream files on all your devices from one window
- See the free space on every computer and use it: back up one to another, keep extra copies, move files off a full drive
- Sync folders one way or both ways, with conflict copies and version history
- Encrypted backups with snapshots you can restore from any paired computer
- Your devices show up in File Explorer, and files download when you open them, like OneDrive
- Android app: browse your computers, back up photos, send files from the Share menu
- Share links served straight from your computer, or an encrypted upload through Send for when it's off
- Review links: people watch a video or view a file in their browser and comment on it, without an account
- Accounts with roles, per-person and per-device limits, shared folders, private comments, passkeys, and two-step sign-in you can require of everyone
- One searchable history of what happened on all your devices, to save as a spreadsheet
- A photo timeline with a map, music and films that resume on any device, search inside PDFs and Office files
- Rules that sort files for you, a duplicate finder, encrypted folders and plugins
- WebDAV and S3, so rclone and backup programs can use it too
- Signed updates that spread between your own devices

The [user guide](docs/guide.md) covers each of these properly.

## Getting started

Download the Windows installer (`.exe`) or the Android app (`.apk`) from the [latest release](../../releases/latest). The installer isn't code-signed yet, so SmartScreen will warn you the first time. On Windows you can also get HearthDrive from the [Microsoft Store](https://apps.microsoft.com/detail/9n38f05grtpd), which installs without the warning; new versions can reach it a few days later.

1. On your first computer, open **Devices** → **Add device**.
2. On the next one, choose **Join a cloud** and paste the link. On a phone, scan the QR code.
3. Check that the fingerprints match, then approve.

Pair new devices with that first computer and it introduces them to the rest. If Windows asks whether to let `nexus-service` through the firewall, allow it on private networks.

## How it works

Each computer runs a small background service, written in Rust, that indexes the folders you add in place and serves them on a local-only API. The app is a Tauri + React window on top of it; on Android the same service runs inside the app.

Devices connect with [iroh](https://iroh.computer): QUIC, addressed by each device's own key, direct when possible and through a relay when not. The relay only passes along encrypted packets. The free public relays are rate-limited, so if big transfers over a relay are slow you can [run your own](https://docs.iroh.computer/relays).

More in the [architecture overview](docs/architecture/overview.md).

## Building from source

You need Rust, Node.js 20+ and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/).

```bash
npm install
npm run desktop   # the app, with hot reload
npm test
```

The installer, the Android build and the service's options are in [building.md](docs/development/building.md). Publishing a release is in [releasing.md](docs/development/releasing.md).

## Status

Everything listed above works today on Windows and Android. The main thing left is a store-signed Android build.

## License

[Apache 2.0](LICENSE). Use it, change it and share it, commercially too, as long as you keep the license and [NOTICE](NOTICE). The license doesn't cover the HearthDrive name or logo, so forks are welcome under another name. Versions up to 0.1.7 were under FSL-1.1-ALv2.
