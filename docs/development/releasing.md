# Releasing

Updates are built and published by GitHub Actions, not on anyone's computer, and reach every device two ways: from GitHub, and from your own paired devices over the encrypted connections they already use. A device that cannot reach any of your other devices still updates, and one with no internet gets the update from a device that has it.

* **Releasing.** From a clean working tree on the branch to release:

  ```bash
  scripts/release.sh 1.2.3 notes.md          # everyone gets it
  scripts/release.sh 1.2.3 notes.md --beta   # only devices taking betas
  ```

  The script sets the version everywhere (Android's `versionCode` follows it), keeps the notes as `docs/releases/1.2.3.md`, commits "Release 1.2.3", tags it `v1.2.3` (a beta: `v1.2.3-beta`) and pushes the branch and the tag. The tag starts the **Release** workflow, which builds the Windows installer and the Android app at the same time, signs a description of each with the update key, and publishes the GitHub release: the packages, a `.sha256` of each, and `nexus-update-<platform>.json`. You can also push a tag yourself, or start the workflow from the Actions tab for an existing tag.
* **Betas.** A beta is published as a GitHub pre-release, and its signed descriptions are also put on the fixed `beta` release. Only devices with **Settings** → **Updates** → **Get beta versions** on look there, and they never pass a beta on to their paired devices, so the rest of your devices keep the stable version. When the beta is good, run the **Promote a beta** workflow (`gh workflow run promote.yml -f version=1.2.3`): it signs the very same packages as stable and publishes them as `v1.2.3`, the latest release, which every device then gets.
* **The update key** is at `~/.nexus-signing/update-key`; the release workflow uses a copy in the repository's secrets. Anyone with it can publish updates to all your devices, so keep it private.
* **The spare key.** The app trusts a second key, `~/.nexus-signing/update-key-spare`, which has never signed anything. Move it off this computer (a USB stick in a drawer, a password manager) and delete it here. If the main key is ever lost or leaks: put the spare in the `NEXUS_UPDATE_KEY` secret, take the old key out of `TRUSTED_KEYS` (`crates/nexus-devices/src/release.rs`), add a new spare there, and release. Every device takes that release, because it trusts the spare, and from then on no longer trusts the old key. Without a spare, every device would have to be updated by hand.

**Setting up the release workflow.** In the repository's **Settings** → **Environments**, make an environment named `release`. Under **Deployment branches and tags** choose **Selected branches and tags** and allow the branch `main` (promoting a beta runs from it) and tags matching `v*`, so the keys are handed only to real releases. Add these as its **Environment secrets**:

| Secret | What |
|---|---|
| `NEXUS_UPDATE_KEY` | The contents of `~/.nexus-signing/update-key`. |
| `ANDROID_KEYSTORE_BASE64` | The keystore that signs the APK, base64-encoded. To keep updating the app already on your phones, use the key that signed it (builds from `build-android.sh` so far: `~/.android/debug.keystore`). |
| `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS` | Its password and the key's alias (for the debug keystore: `android` and `androiddebugkey`). |
| `ANDROID_KEY_PASSWORD` | The key's password, only if it differs from the keystore's; otherwise leave it out. |

The workflows publish with the repository's own token, so no other token is needed.

**Without GitHub.** `scripts/release.sh 1.2.3 notes.md --local` builds both on this computer, signs them with the update key there and adds them to this computer's HearthDrive, from where your paired devices fetch them. Nothing is committed or published.
