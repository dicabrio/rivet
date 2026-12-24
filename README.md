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
