# Stash

[![CI](https://github.com/Vanthys/stash/actions/workflows/ci.yml/badge.svg?branch=dev)](https://github.com/Vanthys/stash/actions/workflows/ci.yml)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue.svg)](LICENSE)
![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)
![Flutter](https://img.shields.io/badge/Flutter-stable-02569B?logo=flutter)

End-to-end encrypted sync for notes, links and files across your own devices. Devices on the same network sync directly; apart, they sync through a relay that only ever sees ciphertext. The relay is optional. 

**Status:** Work-in-Progress. Storage and wire formats can still change between versions.

## Features

- Notes in Markdown (with math), links, images, videos, audio, PDFs and other files
- Search, filters and grouping on the dashboard
- Notes are edited in place, with a warning if another device changed them
- Sync over the local network, no internet needed
- Pair a device nearby or with a QR or text code, checked by comparing a 6-digit code when both are on the network or the same relay; removing a device rotates the group key
- Optional relay, private behind a passphrase if you like
- Local data is encrypted at rest

## Platforms

| Platform | Status |
|---|---|
| Linux | Supported |
| Windows | Supported |
| Android | Supported |
| macOS | Supported, less tested |
| iOS | Planned |
| Web | Not a target |

## Install on Arch

Stash has its own pacman repository. Trust its key:

```sh
curl -fLO https://github.com/Vanthys/stash/releases/download/pacman/stash.asc
sudo pacman-key --add stash.asc
sudo pacman-key --lsign-key 8CB7CA634F6B5FB640932CB90A9DA6B672B3FC15
```

Add the repository to the end of `/etc/pacman.conf`:

```ini
[stash]
SigLevel = Required
Server = https://github.com/Vanthys/stash/releases/download/pacman
```

Then `sudo pacman -Syu stash-notes-bin`. Updates come with the rest of the system.

## How it works

Each device keeps its own log of items (a CRDT), so edits merge without a server deciding. Devices exchange signed, encrypted envelopes: directly when they find each other on the network, otherwise through a blind relay, a mailbox and a blob store that drop what they hold after a set time (7 days by default). The relay can't read anything it stores, and devices compare digests to fetch what it lost. Details are in [docs/technical.md](docs/technical.md); what's missing or deliberately left out is in [docs/roadmap.md](docs/roadmap.md).

## Run a relay

Every device in a stash uses the same relay. To run your own:

```sh
cd server
mkdir -p data && sudo chown 10001:10001 data
docker compose up -d
```

It listens on `127.0.0.1:7420`; put a reverse proxy with TLS in front of it. [server/DEPLOY.md](server/DEPLOY.md) covers logging in to the image registry, making the relay private, and troubleshooting. For local development, `just run-server` runs it without Docker.

## Development

Prerequisites:

- Rust (stable) and [`just`](https://github.com/casey/just)
- Flutter (stable) with `flutter` and `dart` on your `PATH`
- A C compiler: thumbnails use libwebp, built from source
- `flutter_rust_bridge_codegen` **2.13.0**, matching the pinned runtime: `cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked` (codegen also installs `cargo-expand` on first run)
- macOS only: Xcode and CocoaPods (`brew install cocoapods`), which Flutter uses for the plugins
- Linux only: libmpv for video and audio playback (`sudo apt install libmpv-dev`), also needed at runtime
- Android only: an Android NDK, `cargo install cargo-ndk`, and `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android`

Then:

```sh
just setup   # checks the tools above, flutter pub get, generates FFI bindings
just run     # build and launch the app
just test    # Rust tests (just test-app for Flutter tests, just lint for both linters)
```

The FFI bindings (`bridge/src/frb_generated.rs`, `app/lib/src/rust/`) are generated and gitignored; `build`/`test`/`run` regenerate them automatically when missing or when anything in `bridge/src/api/` changed. App code imports them through `app/lib/src/rust_api.dart`.

Android release builds are signed with the key in `app/android/key.properties` (gitignored), and fall back to the debug key without it:

```properties
storeFile=C:/path/to/stash-release.jks
storePassword=...
keyAlias=stash
keyPassword=...
```

Android only installs updates signed with the same key, so keep the keystore and its passwords backed up outside the repo.

Official builds check for updates on a stable or dev channel: `<update url>/<channel>/latest.json`, a manifest signed with the release key. CI publishes them ([app-builds.yml](.github/workflows/app-builds.yml)): each push to `dev` is a dev build, in the rolling `dev-builds` prerelease, and each release tag a stable build, in that release. The manifests are on the `gh-pages` branch, served by GitHub Pages along with a download page. Build numbers are the workflow's run number plus 1000, so they only go up.

`just` loads `.env` (gitignored, see `.env.example`), and `just build-app`, `just run` and `just package` build the update URL and public key from it into the app. Builds without them never check. `just package <windows|linux|android>` builds and packages one platform the way CI does, without publishing it. `cargo run -p stash-release -- keygen` made the key pair once; the seed is the `STASH_RELEASE_KEY` secret of the `release` environment. Keep it backed up: installed apps only accept updates signed with it.

The Windows build is a portable zip with no installer: unzip it anywhere you can write to, like `%LOCALAPPDATA%\Programs`, and start `Stash\stash.exe`, a small launcher that starts the current version from its `app-<build>` folder. The app installs updates itself next to the running version and restarts into them; the old version stays until the new one has run for a while, and the launcher goes back to it if the new one doesn't start. In a folder it can't write to, like `Program Files`, the app downloads updates in the browser instead. It adds itself to the Start menu, which Settings → Desktop can turn off; to remove Stash, turn that off and delete the folder.

The Linux build is one folder, which can go anywhere you can write to. It installs updates itself like the macOS build does, as long as the folder holds nothing but Stash, since an update replaces all of it. Installed from a package, it leaves updates to the package manager.

The macOS build (Apple Silicon) is signed with our own certificate, not an Apple Developer ID, so macOS doesn't know it. Unzip it, move `stash.app` to Applications and open it; macOS blocks it the first time, so open it again from System Settings → Privacy & Security → "Open Anyway". From then on it installs updates itself and restarts into them, and puts the old version back if the new one doesn't start. Run from where it was downloaded, macOS starts it from a read-only copy, and it downloads updates in the browser instead.

CI builds it on a macOS runner and signs the bundle with a self-signed code-signing certificate, "Stash Code Signing", from the `release` environment's `MACOS_CERTIFICATE` secret (a `.p12`, made once with openssl). Keep that certificate backed up with the release key: updates signed with another one lose access to the Keychain items of earlier ones. `just package macos` signs with the certificate named in `STASH_MACOS_SIGN_IDENTITY`, which must be in the Mac's keychain.

Releases: release-please keeps a release PR open on `dev`. Merging it tags the release and opens the `dev` → `main` PR; see [docs/technical.md](docs/technical.md) on versioning.

The Rust workspace (`core/*`, `bridge/`, `server/`, `tools/`) backs the Flutter app in `app/`. See [docs/layout.md](docs/layout.md) for what lives where, and the `justfile` for all tasks.

## License

[AGPL-3.0-or-later](LICENSE). As AGPL section 7(e) allows, it grants no trademark rights to the name Stash or its logo: forks use their own.
