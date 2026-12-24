#!/bin/zsh
# Builds dist/Rivet.app and the zip for a GitHub release.
set -euo pipefail
cd "${0:A:h}"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# Keeps the builder's home folder out of the program.
RUSTFLAGS="--remap-path-prefix=$HOME=~" cargo build --release --locked --target aarch64-apple-darwin

app=dist/Rivet.app
rm -rf dist
mkdir -p $app/Contents/{MacOS,Resources} dist/rivet.iconset
cp target/aarch64-apple-darwin/release/rivet $app/Contents/MacOS/rivet
for s in 16 32 128 256 512; do
  sips -z $s $s assets/rivet.png --out dist/rivet.iconset/icon_${s}x$s.png >/dev/null
  sips -z $((s * 2)) $((s * 2)) assets/rivet.png --out dist/rivet.iconset/icon_${s}x$s@2x.png >/dev/null
done
iconutil -c icns dist/rivet.iconset -o $app/Contents/Resources/rivet.icns
rm -r dist/rivet.iconset
cat > $app/Contents/Info.plist <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Rivet</string>
<key>CFBundleExecutable</key><string>rivet</string>
<key>CFBundleIdentifier</key><string>com.dicabrio.rivet</string>
<key>CFBundleIconFile</key><string>rivet</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>11.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint $app/Contents/Info.plist
codesign --force -s - $app
ditto -c -k --keepParent $app dist/Rivet-$version-macos-arm64.zip
ls -lh dist
