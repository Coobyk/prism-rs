#!/usr/bin/env bash
set -euo pipefail
bin=$1 version=$2 arch=$3 out=$4 root=$5
version=${version#v}
mkdir -p "$out" stage-tar stage-deb/data/usr/bin stage-deb/data/usr/share/applications stage-deb/data/usr/share/icons/hicolor/256x256/apps stage-deb/control
cp "$bin" stage-tar/spectra
chmod 755 stage-tar/spectra
tar -C stage-tar -czf "$out/spectra-${version}-linux-${arch}.tar.gz" spectra
tar --zstd -C stage-tar -cf "$out/spectra-${version}-linux-${arch}.tar.zst" spectra
cp "$bin" stage-deb/data/usr/bin/spectra
chmod 755 stage-deb/data/usr/bin/spectra
cp "$root/crates/prism-ui/src/assets/spectra-icon.png" stage-deb/data/usr/share/icons/hicolor/256x256/apps/spectra.png
cat > stage-deb/data/usr/share/applications/spectra.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Spectra Launcher
Comment=Minecraft launcher
Exec=spectra
Icon=spectra
Categories=Game;
EOF
debarch=$arch
[ "$arch" = x86_64 ] && debarch=amd64
[ "$arch" = aarch64 ] && debarch=arm64
cat > stage-deb/control/control <<EOF
Package: spectra
Version: $version
Section: games
Priority: optional
Architecture: $debarch
Maintainer: Spectra Launcher Contributors
Depends: libc6, libxkbcommon0, libdbus-1-3, libfontconfig1, libwayland-client0, libx11-6
Description: Spectra Launcher, a Minecraft launcher written in Rust
EOF
tar -C stage-deb/data -czf stage-deb/data.tar.gz .
tar -C stage-deb/control -czf stage-deb/control.tar.gz .
echo '2.0' > stage-deb/debian-binary
ar rcs "$out/spectra-${version}-linux-${arch}.deb" stage-deb/debian-binary stage-deb/control.tar.gz stage-deb/data.tar.gz
rm -rf stage-tar stage-deb
