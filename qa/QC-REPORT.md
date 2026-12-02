# HearthDrive quality check — 1 December 2026

Version under test: 0.1.23 plus the fixes below (not released yet).

## Result

| Suite | Result |
| --- | --- |
| Rust tests (`cargo test --workspace`) | 193 passed, 0 failed |
| API end to end (`qa/api_e2e.py`), two paired nodes | 126 / 126 (last full run 125 / 126: a check-side race, fixed and re-run: 99 / 99 for devices, transfers, sync and speed) |
| UI sweep (`qa/ui_sweep.py`), 3 browser engines × 5 sizes × light/dark | 272 / 272 |
| Android (`qa/android.py`), Pixel emulator, Android 17, x86_64 | 10 / 10 |
| Restart reconnect (`qa/repro_restart.py`) | reachable again in 33–53 s, 5 of 5 runs (before the fix: 1 of 3) |

## Bugs found and fixed

1. **The virtual drive was being indexed (high CPU and a very large database).**
   Adding a storage location that *contains* the HearthDrive virtual drive folder
   indexed every file the drive shows from other devices, and reading them
   would download them. Now the drive folder is never indexed, wherever it is,
   and files kept online only by a cloud service (OneDrive and the like) are
   never read for hashes, text or previews. The next full scan after updating
   removes the phantom entries.
2. **A paired device that restarted could stay unreachable until the other side
   restarted too.** If the restarted device connected first, the other side kept
   dialling a dead address. Now a failed dial closes all connections with that
   device and the next dial tries every known address. It reproduced in 2 of 3
   runs before the fix and 0 of 5 after it.
3. **Two-way sync could silently keep two different files.** If two edits had the same size
   and the same time to the millisecond, and one side hadn't hashed its file yet,
   sync recorded them as identical and never looked again. Now it hashes such
   look-alikes first, so the difference becomes a normal conflict copy.
4. **Two renames of one file at once could both succeed** and leave the index out of step
   with the disk. Moves, renames and trash are now one at a time and check that
   the file is still where the request thinks it is (the loser gets "was just
   moved or renamed. Refresh and try again").
5. **Copying a folder to a path that did not exist yet failed** with the misleading
   "The item no longer exists on disk". Missing parent folders are now created.
6. **Errors from another device read "Folder not found not found".** Now
   "Laptop: Folder not found".
7. **Phones could not see folders shared with them on a computer.** The Files page
   asks the computer which folders are shared with the device, but the
   computer refused that one call from other devices. It is now allowed (only
   that call; making and changing shares stays local).
8. **A terminal left open when the window closed held one of the 6 places for
   30 minutes.** The page now closes its terminal as the window closes, and when
   all places are taken one nobody has read from for 2 minutes is reclaimed.
9. **Two copies of the service starting together (an update and autostart) both
   migrated the database**, which could fail on the second one. The service now claims its port before
   it opens the database, so a second copy stops in 0.04 s without touching it.
10. **The database write-ahead log could grow to gigabytes.** It is now trimmed to 64 MB
    after checkpoints.

## Checked and working (highlights)

- Setup, sign-in, wrong passwords, throttling after repeated failures (429),
  sessions surviving a restart, a removed person signed out at once.
- Roles: viewers cannot write, editors cannot reach the home network through
  "fetch from URL", nested and overlapping storage locations refused.
- Files: upload (including resume after a crash mid-upload), download with
  ranges, rename, move, copy, trash and restore, 25-level deep folders, names in
  Arabic, Japanese, emoji, reserved and over-long names, zip listing, zip-slip
  archives (the bad entry is refused, the rest extracted).
- Added since: whole folders download as a zip (also from another device), and
  search text with a slash searches paths (`Photos/2024/*.jpg`).
- Photos with EXIF dates and places, broken images (a clear "no preview"),
  music, PDFs and text search.
- Sharing links with passwords and download limits, WebDAV and the S3 API
  (signed requests), shared folders.
- Pairing, transfers between devices (64 MB at about 18 MB/s on loopback),
  a device killed mid-copy (the copy resumes), unplugging and re-plugging a
  drive, two-way sync (adds, deletes, conflicts), snapshots, commands and the
  terminal on paired devices.
- UI: no crashes, no "undefined"/"NaN" on screen, no sideways scrolling at
  360 px to 1920 px, in Edge, Firefox and WebKit, light and dark. Android: start,
  rotation, background and back, large text, dark mode, no crashes in logcat.

## Speed (debug build, this PC)

| What | Result |
| --- | --- |
| Index 5,000 files | 1–2 s |
| List a 5,000-file folder / search | 15 ms / 5–18 ms (median) |
| Upload 64 MB in one request | 51–104 MB/s |
| Copy 64 MB to another device | 18–21 MB/s |
| Service memory | 82–89 MB, ~440 handles |
| Page load in the UI | 0.8 s median, 1.5 s at the 95th percentile (Overview slowest, ~2 s) |
| Android app | 58.5 MB APK, 14 s cold start on the emulator, 114 MB memory |

## Not done or not possible here

- Links from this PC need relays; the demo nodes run without them, so those
  links were not checked end to end.
- Real phones, macOS and Linux were not available; Android ran on the emulator
  only, and only the first-run screen there (the deeper pages were covered by
  the UI sweep at phone sizes).
- The virtual drive itself (Windows Cloud Files) was not driven by the checks.

## Advice

- After updating, let the next full scan finish: it removes the phantom entries
  from the virtual drive. SQLite reuses the freed space rather than shrinking
  the file.
- Add specific folders as storage locations rather than a whole home folder,
  which also pulls in application data, caches and build folders.

## Smaller observations

- When the service stops, the app only says "Connecting…" in the corner; the
  file list stays clickable and actions fail with "not reachable". A banner
  would be clearer.
- Expected refusals (a 507 for an impossible upload, a 503 for a broken image)
  are logged at ERROR level, which makes real errors harder to spot in logs.
- Listing storage locations with very many files takes about 2.5 s for the
  per-location totals.
