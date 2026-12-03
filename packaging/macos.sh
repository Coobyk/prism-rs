#!/usr/bin/env bash
set -euo pipefail
bin=$1 version=$2 arch=$3 out=$4
version=${version#v}
mkdir -p "$out" stage/Spectra.app/Contents/MacOS stage/Spectra.app/Contents/Resources
cp "$bin" stage/Spectra.app/Contents/MacOS/spectra
chmod 755 stage/Spectra.app/Contents/MacOS/spectra
cat > stage/Spectra.app/Contents/Info.plist <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Spectra Launcher</string>
<key>CFBundleDisplayName</key><string>Spectra Launcher</string>
<key>CFBundleIdentifier</key><string>app.spectra.launcher</string>
<key>CFBundleExecutable</key><string>spectra</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>${version}</string>
<key>CFBundleVersion</key><string>${version}</string>
<key>LSMinimumSystemVersion</key><string>11.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
hdiutil create -volname "Spectra Launcher" -srcfolder stage -ov -format UDZO "$out/spectra-${version}-macos-${arch}.dmg"
rm -rf stage
