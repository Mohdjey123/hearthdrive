# Microsoft Store

The Store takes an MSIX package and signs it itself, so no certificate is
needed. `pwsh scripts/build-msix.ps1` makes it; the version from the website
keeps its own installer and updater.

## Submitting

1. Register at <https://storedeveloper.microsoft.com> as an individual. Start
   there: other ways in still ask for a fee.
2. In Partner Center: **New product** › **MSIX or PWA app**, and reserve the
   name **HearthDrive**.
3. Open **Product identity** and copy three values into `identity.json`:

   | Partner Center | `identity.json` |
   | --- | --- |
   | Package/Identity/Name | `name` |
   | Package/Identity/Publisher (`CN=…`) | `publisher` |
   | Package/Properties/PublisherDisplayName | `publisherDisplayName` |

4. Run `pwsh scripts/build-msix.ps1` and upload
   `dist/store/HearthDrive_<version>_x64.msix`.
5. Fill in the listing with the text below. Privacy policy:
   `https://mohdjey123.github.io/hearthdrive/privacy.html`.
6. Partner Center asks why the app needs `runFullTrust`; the answer is below.

The package's version is the app's with 1 added in front (0.1.24 is
1.1.24.0), because the Store refuses versions that start with 0. Every upload
needs a higher version than the last.

## How it differs from the website's version

- **Data** is in `%LOCALAPPDATA%\Packages\<package>\LocalState\HearthDrive`,
  not `%LOCALAPPDATA%\HearthDrive`. Windows deletes it when the app is
  uninstalled. The files in storage locations are never touched.
- **It does not take over** an install made with the setup program: it starts
  fresh and has to be paired again. Both use port 47100, so only one can run.
- **Starting at sign-in** is the manifest's start-up task, not the registry.
- **Updates** come from the Store. It does not look on GitHub, and does not
  pass updates on to paired devices. Phones then need GitHub or another
  computer for theirs.

## Trying it

`pwsh scripts/build-msix.ps1 -Test` builds it with a made-up identity.
Windows only runs an unsigned package with Developer Mode on (Settings ›
System › Advanced). Then, with the website's HearthDrive closed and its
service stopped:

```powershell
Add-AppxPackage -Register dist\store\layout\AppxManifest.xml
```

Remove it again with `Get-AppxPackage HearthDrive.Test | Remove-AppxPackage`.

## Listing

**Short description**

Storage scattered across several devices? Connect your computers and phone
into one private cloud, reach every file, and put unused gigabytes and
terabytes to work. No account, no subscription.

**Description**

You have several devices, with files and free space scattered across all of
them. HearthDrive connects them into one private cloud, so you can reach every
file and put those unused gigabytes and terabytes to work. From your phone or
any of your computers you can open, search and copy the files on all of them,
at home or away. Everything stays on your own drives.

- Put free space to work. See the room left on each computer and on all of
  them together. Back up one computer to another, keep extra copies, or move
  files off a drive that is nearly full.
- Files stay where they are. Add a folder or a whole drive; nothing is moved
  or uploaded.
- Every device in one place. Browse and search all your computers, view
  photos, play music and videos, and download files or whole folders.
- Pair with a code, not an account. Scan a QR code and compare a short
  fingerprint.
- Encrypted from end to end. Devices connect directly when they can, and
  through a relay that cannot read anything when they can't.
- Copies, two-way sync and encrypted backups between your own devices.
- Photos by month, with albums, places and memories.
- Your other devices in File Explorer.
- Share links that come straight from your computer.

Your drives are not merged into one: you choose which computer each file or
copy goes to. A computer has to be on for its files to be reachable.
HearthDrive is at version 0.1: keep a separate backup of anything you could not
bear to lose.
Playing some video formats needs ffmpeg, which is not included.

HearthDrive is free and open source (Apache License 2.0).

**Category** Utilities & tools. **Price** Free.

**Keywords** private cloud, file sync, file sharing, remote files, backup,
home server, photos

## Why runFullTrust

> HearthDrive is a desktop (Win32) app. It reads the folders and drives the
> user adds, watches them for changes, runs a background process that serves
> them to the user's own paired devices, and shows those devices in File
> Explorer through the Windows Cloud Files API. These need full trust. It
> never asks for administrator rights.

## Notes for certification

> No account is needed. On first start, choose any user name and password;
> they are kept only on that computer. Then add any folder as a storage
> location to browse it.
>
> HearthDrive is one window (nexus-desktop.exe) and one background process
> (nexus-service.exe). Closing the window keeps it in the system tray, and the
> background process keeps running so the user's other devices can reach their
> files. It listens on 127.0.0.1:47100 for the app, and on UDP for encrypted
> connections from paired devices; the firewall rule is for those.
>
> Most features work on one computer. Pairing needs a second device: install
> HearthDrive there, choose Devices > Add device here, open the link there, and
> approve after comparing the fingerprints.
>
> The owner can open a terminal on their own paired devices. Only the owner
> can, only on devices they paired and approved, each device can turn it off in
> Settings, and opening one is recorded in that device's activity log. Owners
> and administrators can also run five fixed commands on paired devices: look
> for changes, check for updates, pause or resume transfers, and sleep.
>
> Plugins come with the app and run in a sandbox that only allows what the
> owner approved; nothing is downloaded. The owner can also add their own
> programs as plugins, each turned on after seeing what it runs.
>
> The app does not update itself; the Store does.
