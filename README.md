<p align="center"><img src="assets/rivet.svg" width="160" alt="Rivet logo"></p>

# Rivet

Git. Solid by design. A friendly Git client for the Mac. See the [website](https://dicabrio.github.io/rivet/).

## Install

Download the zip from the [latest release](../../releases/latest), unzip it and move `Rivet.app` to Applications.
Rivet needs a Mac with Apple Silicon, and Git.

The app isn't notarized by Apple, so macOS blocks it the first time. Open it once, then choose
**System Settings › Privacy & Security › Open Anyway**.

## Build

`cargo run` starts it, `cargo test` tests it, and `./package.sh` makes the app and its zip in `dist/`.

## Release

1. Raise `version` in `Cargo.toml` and run `cargo test`, which also updates `Cargo.lock`. Commit and push both.
2. Run `./package.sh`.
3. Run `gh release create v<version> dist/Rivet-<version>-macos-arm64.zip`.

Rivet asks GitHub for the latest release when it starts and every hour after that. If the number in the tag is
higher than its own, it shows a link to the download in the sidebar.
