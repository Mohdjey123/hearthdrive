# HearthDrive quality checks

End-to-end checks that run the real service, not mocks. Demo nodes use their
own data folders, ports and a loopback-only network, so they never touch the
HearthDrive installed on this computer or the internet (`review_real.py` is
the exception).

Build first: `cargo build -p nexus-core` (and `npm run build` in
`apps/desktop` for the UI). The checks run a copy of the service from
`qa/out/bin`, so cargo can rebuild while they run.

| Script | What it checks | Time |
| --- | --- | --- |
| `python -P qa/api_e2e.py` | 129 checks over the API with two paired nodes: setup and sign-in, storage, files, photos, music and documents, people and roles, sharing, WebDAV and S3, devices, transfers, sync, snapshots, commands, terminal, broken input, unplugged storage, crashes and restarts, speed. `--only files,sync` runs some areas. | ~20 min |
| `python -P qa/ui_sweep.py` | Every page in Edge, Firefox and WebKit, phone to desktop sizes, light and dark: console errors, crashes, failed API calls, sideways scrolling, "undefined"/"NaN" on screen, sign-in, clicks, the service going away. `--quick` for two sizes in one browser; `--only together` for review links, private comments, history, required two-step sign-in and a globe with three devices in one city. | ~25 min |
| `python -P qa/link_page.py [chromium\|firefox\|webkit]` | The page that links open, with a stand-in for the connection: a review link with video, sound, pictures, PDF and text, comments, a password, a link that ended, plain downloads. Needs ffmpeg. | ~1 min |
| `python -P qa/review_real.py` | A review link and a download link the whole way: the real service, page and browser, through iroh's public relay. The only check that uses the internet; it sends only files made on the spot. Needs ffmpeg and a page built with `scripts/build-link-page.sh`. | ~1 min |
| `python -P qa/android.py <apk>` | Installs on the running emulator or phone: start, the service inside the app, setup refused without the app's token, rotation, background, large text, dark mode, memory, crashes in logcat. | ~2 min |
| `python -P qa/repro_restart.py` | A paired device killed mid-copy and started again must be reachable again (it once stayed unreachable until the other side restarted). | ~1 min |

Each run writes `qa/out/<run>/…-results.json`, screenshots, and the service
log lines at WARN or above. Checks are marked `happy`, `edge` (unusual
input), `break` (broken on purpose), `env` (devices and browsers) or `perf`.
