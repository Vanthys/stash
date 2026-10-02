# Stash

A decentralized, end-to-end encrypted personal sync app for notes, links,
and files across your own devices. See ../docs/technical.md for the
protocol and ../docs/layout.md for how this Flutter app fits into the rest
of the workspace.

## Building

From the repository root: `just setup` once, then `just run`. See the root
[readme](../readme.md#getting-started) for prerequisites. The Rust bridge is
compiled as part of the Flutter build on Linux, Windows and Android
(`linux/CMakeLists.txt`, `windows/CMakeLists.txt`,
`android/app/build.gradle.kts`); iOS/macOS are not wired up yet (see
`../docs/roadmap.md`).
