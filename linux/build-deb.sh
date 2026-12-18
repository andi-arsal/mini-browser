#!/usr/bin/env bash
# Membangun paket .deb Mini Browser ke dist/. Jalankan di Debian atau Ubuntu:
#
#     bash linux/build-deb.sh
#
# Bangun di distro TERTUA yang ingin didukung (saat ini Debian 12): program hasil build
# di distro baru tidak bisa dijalankan di distro lama.
#
# Kebutuhan: cargo, build-essential, cmake, ninja-build, pkg-config, dpkg-dev.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}
version=$(tr -d '\r' < "$root/Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)
arch=$(dpkg --print-architecture)

(cd "$root" && cargo build --release)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
stage=$work/stage
app=$stage/opt/mini-browser
mkdir -p "$app" "$stage/DEBIAN" "$stage/usr/bin" "$stage/usr/share/applications" \
    "$stage/usr/share/pixmaps" "$stage/usr/share/doc/mini-browser" "$work/debian" "$root/dist"

# Program dan berkas Chromium yang disalin cef ke folder hasil build.
release=$target/release
cp "$release"/{mini-browser,libcef.so,libvk_swiftshader.so,libvulkan.so.1} "$app/"
cp "$release"/{chrome_100_percent.pak,chrome_200_percent.pak,resources.pak} "$app/"
cp "$release"/{icudtl.dat,v8_context_snapshot.bin,vk_swiftshader_icd.json,chrome-sandbox} "$app/"
for library in libEGL.so libGLESv2.so; do
    if [ -f "$release/$library" ]; then cp "$release/$library" "$app/"; fi
done
cp -r "$release/locales" "$app/"
# Lisensi Chromium dan pustaka di dalamnya.
credits=$(find "$release/build" "${CEF_PATH:-$release/build}" -name CREDITS.html 2>/dev/null | head -1)
if [ -n "$credits" ]; then cp "$credits" "$stage/usr/share/doc/mini-browser/CREDITS.html"; fi

strip --strip-unneeded "$app"/mini-browser "$app"/*.so "$app"/libvulkan.so.1 "$app"/chrome-sandbox

find "$stage" -type d -exec chmod 755 {} +
find "$stage" -type f -exec chmod 644 {} +
chmod 755 "$app/mini-browser"
# Sandbox cadangan untuk sistem yang membatasi user namespace (mis. Ubuntu 24.04).
chmod 4755 "$app/chrome-sandbox"

ln -s /opt/mini-browser/mini-browser "$stage/usr/bin/mini-browser"
cp "$root/website/assets/icon.png" "$stage/usr/share/pixmaps/mini-browser.png"
chmod 644 "$stage/usr/share/pixmaps/mini-browser.png"

cat > "$stage/usr/share/applications/mini-browser.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Mini Browser
Comment=A small Chromium-based web browser
Comment[id]=Peramban kecil berbasis Chromium
GenericName=Web Browser
GenericName[id]=Peramban Web
Exec=mini-browser %U
Icon=mini-browser
Terminal=false
Categories=Network;WebBrowser;
MimeType=text/html;application/xhtml+xml;x-scheme-handler/http;x-scheme-handler/https;
StartupWMClass=mini-browser
DESKTOP
chmod 644 "$stage/usr/share/applications/mini-browser.desktop"

# Pustaka yang ditautkan dicari otomatis; yang dimuat saat berjalan (X11, OpenGL) ditulis
# sendiri karena tidak terlihat oleh dpkg-shlibdeps.
printf 'Source: mini-browser\n\nPackage: mini-browser\nArchitecture: any\n' > "$work/debian/control"
linked=$(cd "$work" && dpkg-shlibdeps -O --ignore-missing-info -l"$app" \
    -e"$app/mini-browser" -e"$app/libcef.so" 2>/dev/null | sed 's/^shlibs:Depends=//')
loaded="libx11-xcb1, libxcursor1, libxi6, libxkbcommon-x11-0, libegl1, libgl1"

cat > "$stage/DEBIAN/control" <<CONTROL
Package: mini-browser
Version: $version
Architecture: $arch
Maintainer: Andi Arsal Nur
Section: web
Priority: optional
Installed-Size: $(du -sk "$stage" | cut -f1)
Depends: $linked, $loaded
Recommends: libsecret-tools, gnome-keyring | kwalletmanager, zenity, xdg-utils, fonts-noto-core, fonts-noto-cjk
Description: Small Chromium-based web browser
 Mini Browser is a light, tidy web browser built on the Chromium Embedded
 Framework, with tabs, an ad blocker, site filtering, downloads, DevTools and
 a password vault that stays on this computer.
CONTROL

package=$root/dist/mini-browser_${version}_${arch}.deb
dpkg-deb --root-owner-group -Zxz --build "$stage" "$package"
ls -l "$package"
