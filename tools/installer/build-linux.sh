#!/usr/bin/env bash
# Builds the Linux release for this machine's processor into target/dist/ (up to 0.2.4, each
# name ended in "-experimental"), <arch> being x86_64 on a 64-bit Intel or AMD machine and arm64
# on a 64-bit ARM one:
#   MisterDownloadManager-<version>-linux-<arch>.AppImage        runs on most distros
#   MisterDownloadManager-<version>-linux-<arch>.AppImage.zsync  its updates (AppImage tools)
#   MisterDownloadManager-<version>-linux-<arch>.tar.gz          the plain programs
#   MisterDownloadManager-<version>-linux-<arch>.deb             Debian, Ubuntu, Mint
#   MisterDownloadManager-<version>-linux-<arch>.rpm             Fedora, RHEL, openSUSE
# Update now (crates/tools/src/update.rs), the website (tools/website/build.py) and the docs
# look for these names, and still for the "-experimental" ones of older releases.
# Needs: cargo, pwsh (the extension), python3 with Pillow (the icon), dpkg-deb, rpmbuild, network access
# (quick-sharun, which fetches its own appimagetool, is fetched), and zsyncmake if that tool
# doesn't write the .zsync itself.
# Build on the oldest Ubuntu you want to support: the programs need its glibc or newer.
#   tools/installer/build-linux.sh [--no-build]
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
dist="$root/target/dist"
bin="$root/target/release"
# The version's forms (tools/release/version.py, from Cargo.toml): $version_display names the
# files, $version_deb and $version_rpm are the packages' own (0.6.0~pre.1: after 0.5.2, before
# 0.6.0).
forms="$(python3 "$root/tools/release/version.py" shell)" || { echo "tools/release/version.py failed" >&2; exit 1; }
eval "$forms"
version="$version_display"
# The processor as the files' names say it (arch), and as Debian (deb_arch), RPM and AppImage
# (pkg_arch) do.
case "$(uname -m)" in
  x86_64) arch=x86_64 deb_arch=amd64 pkg_arch=x86_64 ;;
  aarch64) arch=arm64 deb_arch=arm64 pkg_arch=aarch64 ;;
  *) echo "no Linux release is built for $(uname -m)" >&2; exit 1 ;;
esac
name="MisterDownloadManager-$version-linux-$arch"
programs=(misterdownloadmanager misterdownloadmanager-nmhost misterdownloadmanager-cli misterdownloadmanager-mcp)

if [ "${1:-}" != "--no-build" ]; then
  # The build machine's paths out of the programs (#25): panic locations and debug info say
  # "cargo/..." for cargo's folder and "mdm/..." for this checkout. Encoded flags (unit separators),
  # as those paths may hold spaces.
  CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo"$'\x1f'"--remap-path-prefix=$root=mdm" \
    cargo build --locked --release -p mdm-app -p mdm-nmhost -p mdm-cli -p mdm-mcp
fi
pwsh -NoProfile -File "$root/tools/extension/pack.ps1"

mkdir -p "$dist"
stage="$dist/stage-linux"
rm -rf "$stage"
mkdir -p "$stage"

# One tree in the usual Linux layout; every package is made from it.
tree="$stage/tree"
mkdir -p "$tree/usr/bin" "$tree/usr/share/applications" \
  "$tree/usr/share/icons/hicolor/256x256/apps" "$tree/usr/share/misterdownloadmanager" \
  "$tree/usr/share/doc/misterdownloadmanager"
for p in "${programs[@]}"; do install -m 755 "$bin/$p" "$tree/usr/bin/$p"; done
# Crash reports: the release's symbols from the programs' debug info (the -symbols zip), then the
# programs without it or their symbol table (#25; the build id that matches them to the symbols,
# and the unwind tables, stay).
python3 "$root/tools/installer/symbols.py" "linux-$arch" "$version" "$dist" "${programs[@]/#/$bin/}"
for p in "${programs[@]}"; do strip --strip-all "$tree/usr/bin/$p"; done
# The oldest glibc the programs run on: the newest GLIBC_x.y symbol version they ask for. The
# .deb and .rpm require it, so a system too old refuses the package instead of installing
# programs that can't start ("GLIBC_2.38 not found" on Debian 12 from a build on Ubuntu 24.04).
glibc=$(for p in "${programs[@]}"; do objdump -T "$tree/usr/bin/$p"; done \
  | grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/GLIBC_//' | sort -V | tail -1)
[ -n "$glibc" ] || { echo "no glibc version found in the programs" >&2; exit 1; }
echo "the programs need glibc $glibc or newer"
cp -r "$root/target/extension/chromium" "$tree/usr/share/misterdownloadmanager/extension-chromium"
cp "$root/target/extension/mdm-firefox.xpi" "$tree/usr/share/misterdownloadmanager/"
cp "$root/LICENSE" "$root/ATTRIBUTION.md" "$tree/usr/share/doc/misterdownloadmanager/"
python3 - "$root/art/Mister Download Manager.png" \
  "$tree/usr/share/icons/hicolor/256x256/apps/misterdownloadmanager.png" <<'EOF'
import sys
from PIL import Image
Image.open(sys.argv[1]).convert("RGBA").resize((256, 256), Image.LANCZOS).save(sys.argv[2])
EOF
# The tray icon in one colour (#2665), which KDE Plasma and GNOME draw in the panel's own colour:
# MDM finds it by name in the icon themes (unix.rs TRAY_SYMBOLIC), so it goes where the desktop's
# tray looks for icons (hicolor, any size). The AppImage carries the same file in its tree.
install -D -m 644 "$root/crates/app/assets/icons/app/mdm-symbolic.svg" \
  "$tree/usr/share/icons/hicolor/scalable/apps/misterdownloadmanager-symbolic.svg"
# The full-colour scalable icon the AppImage carries as its .DirIcon (#2742).
install -D -m 644 "$root/data/linux/misterdownloadmanager.svg" \
  "$tree/usr/share/icons/hicolor/scalable/apps/misterdownloadmanager.svg"
# StartupWMClass: the class every window of MDM carries (lib.rs APP_ID), so a window pinned to
# the taskbar or the dock is this entry's, whatever name an AppImage manager gives the entry (#940).
cat > "$tree/usr/share/applications/misterdownloadmanager.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Mister Download Manager
Comment=Download manager
Exec=misterdownloadmanager %U
Icon=misterdownloadmanager
Terminal=false
Categories=Network;FileTransfer;
StartupWMClass=misterdownloadmanager
MimeType=x-scheme-handler/magnet;application/x-bittorrent;
Keywords=mdm;idm;download manager;
EOF

# tar.gz: the programs, the extension and the licence in one folder.
plain="$stage/$name"
mkdir -p "$plain"
for p in "${programs[@]}"; do cp "$tree/usr/bin/$p" "$plain/"; done
cp -r "$tree/usr/share/misterdownloadmanager/extension-chromium" "$plain/extension-chromium"
cp "$tree/usr/share/misterdownloadmanager/mdm-firefox.xpi" "$plain/"
cp "$root/LICENSE" "$root/ATTRIBUTION.md" "$plain/"
# The one-colour tray icon, for those who copy the programs by hand: the tray uses it once it is in
# ~/.local/share/icons/hicolor/scalable/apps/ (the colour icon until then).
cp "$tree/usr/share/icons/hicolor/scalable/apps/misterdownloadmanager-symbolic.svg" "$plain/"
tar -C "$stage" -czf "$dist/$name.tar.gz" "$name"

# .deb. Its dependencies, and the .rpm's: the libraries the window loads at run time. Without
# libxkbcommon-x11 (winit's keyboard under X11, and XWayland, MDM's default in a Wayland session)
# the window panics at start; EGL draws Wayland windows; without the CA certificates no download
# starts, HTTP ones too ("No CA certificates were loaded from the system"). GTK pulls in the rest.
# The browsers' host manifests for everyone (#266), in the .deb and .rpm only: each folder the
# browsers read them from (/etc/opt/chrome, /etc/chromium, /etc/opt/edge, /usr/lib/mozilla and
# /usr/lib64/mozilla), naming /usr/bin/misterdownloadmanager-nmhost. The package owns them, so
# uninstalling it removes them (not conffiles: `apt remove` takes them too), and MDM writes none
# in the home folder for a browser that reads them. The AppImage and the tar.gz register per user.
system="$stage/system"
"$tree/usr/bin/misterdownloadmanager-nmhost" --package-manifests "$system"
deb="$stage/deb"
cp -r "$tree" "$deb"
# Debian and Ubuntu's Firefox reads /usr/lib/mozilla; lib64's is Fedora's and openSUSE's.
cp -r "$system/." "$deb/"
rm -rf "$deb/usr/lib64"
mkdir -p "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<EOF
Package: misterdownloadmanager
Version: $version_deb
Architecture: $deb_arch
Maintainer: Mister Download Manager <https://github.com/anefzaoui/misterdownloadmanager>
Depends: libc6 (>= $glibc), libgtk-3-0, libgl1, libegl1, libxkbcommon0, libxkbcommon-x11-0, ca-certificates
Section: net
Priority: optional
Homepage: https://github.com/anefzaoui/misterdownloadmanager
Description: Download manager
 Speeds up downloads with several connections at once, resumes them, catches them from the
 browser, and downloads videos and torrents.
EOF
dpkg-deb --root-owner-group --build "$deb" "$dist/$name.deb"

# .rpm, from the same tree (nothing is compiled by rpmbuild).
rpm="$stage/rpm"
mkdir -p "$rpm"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
cat > "$rpm/SPECS/mdm.spec" <<EOF
Name: misterdownloadmanager
Version: $version_rpm
Release: 1
Summary: Download manager
License: GPL-3.0-or-later
URL: https://github.com/anefzaoui/misterdownloadmanager
Requires: glibc >= $glibc, gtk3, mesa-libGL, mesa-libEGL, libxkbcommon, libxkbcommon-x11, ca-certificates
AutoReqProv: no

%description
Speeds up downloads with several connections at once, resumes them, catches them from the
browser, and downloads videos and torrents.

%install
cp -a "$tree/." %{buildroot}/
cp -a "$system/." %{buildroot}/

%files
/usr/bin/misterdownloadmanager
/usr/bin/misterdownloadmanager-nmhost
/usr/bin/misterdownloadmanager-cli
/usr/bin/misterdownloadmanager-mcp
/usr/share/applications/misterdownloadmanager.desktop
/usr/share/icons/hicolor/256x256/apps/misterdownloadmanager.png
/usr/share/icons/hicolor/scalable/apps/misterdownloadmanager.svg
/usr/share/icons/hicolor/scalable/apps/misterdownloadmanager-symbolic.svg
/usr/share/misterdownloadmanager
/usr/share/doc/misterdownloadmanager
$(cd "$system" && find . -mindepth 1 -type d | sed 's|^\.||' | grep -Ev '^/(etc|etc/opt|usr|usr/lib|usr/lib64)$' | sort | sed 's|^|%dir |')
$(cd "$system" && find . -type f | sed 's|^\.||' | sort)
EOF
rpmbuild --define "_topdir $rpm" --define "_build_id_links none" -bb "$rpm/SPECS/mdm.spec"
cp "$rpm"/RPMS/$pkg_arch/*.rpm "$dist/$name.rpm"

# AppImage: the same tree as an AppDir, bundled by quick-sharun for portability (#2742).
appdir="$stage/AppDir"
cp -r "$tree" "$appdir"
rm -f "$dist"/*.AppImage "$dist"/*.AppImage.zsync
# quick-sharun at a fixed commit, checked by sha256 before it runs.
quick_sharun_commit="fe3fd90c8199206bec3e83ab154928835cb56930"
quick_sharun_sha256="8018db1f62c661c54be2aedef58af0573190ad6c96595ab1d48a57b49537fc87"
quick_sharun="$stage/quick-sharun"
python3 - "$quick_sharun" "$quick_sharun_commit" "$quick_sharun_sha256" <<'PY'
import hashlib, pathlib, sys, urllib.request
dst, commit, want = sys.argv[1], sys.argv[2], sys.argv[3]
url = f"https://raw.githubusercontent.com/pkgforge-dev/Anylinux-AppImages/{commit}/useful-tools/quick-sharun.sh"
data = urllib.request.urlopen(url).read()
got = hashlib.sha256(data).hexdigest()
if got != want:
    raise SystemExit(f"quick-sharun sha256 {got}, expected {want}")
pathlib.Path(dst).write_bytes(data)
PY
chmod +x "$quick_sharun"
# Update information (#24): AppImageLauncher, Gear Lever and AppImageUpdate read it from the
# AppImage, find the latest release's .zsync and download only the parts that changed. MDM's own
# Update now doesn't need it. The pattern also matches the names up to 0.2.4, with "-experimental".
update="gh-releases-zsync|anefzaoui|misterdownloadmanager|latest|MisterDownloadManager-*-linux-$arch*.AppImage.zsync"
# MDM has no /usr/share datadir of its own; quick-sharun's string-scan datadir
# auto-detection can match unrelated system dirs and abort the build.
appimage_env=(
  APPDIR="$appdir"
  OUTPATH="$dist"
  OUTNAME="$name.AppImage"
  VERSION="$version"
  APPIMAGE_ARCH="$pkg_arch"
  ARCH="$pkg_arch"
  UPINFO="$update"
  ICON="$appdir/usr/share/icons/hicolor/scalable/apps/misterdownloadmanager.svg"
  DESKTOP="$appdir/usr/share/applications/misterdownloadmanager.desktop"
  DEPLOY_DATADIR=0
)
(
  cd "$stage"
  env "${appimage_env[@]}" "$quick_sharun" \
    "$appdir/usr/bin/misterdownloadmanager" \
    "$appdir/usr/bin/misterdownloadmanager-cli" \
    "$appdir/usr/bin/misterdownloadmanager-mcp" \
    "$appdir/usr/bin/misterdownloadmanager-nmhost"
  env "${appimage_env[@]}" "$quick_sharun" --make-appimage
)
[ -f "$dist/$name.AppImage" ] || { echo "no AppImage was produced" >&2; exit 1; }
if [ ! -f "$dist/$name.AppImage.zsync" ]; then
  for zsync in "$dist"/*.AppImage.zsync; do
    [ -f "$zsync" ] || continue
    mv "$zsync" "$dist/$name.AppImage.zsync"
    break
  done
fi
if [ ! -f "$dist/$name.AppImage.zsync" ] && command -v zsyncmake >/dev/null 2>&1; then
  (cd "$dist" && zsyncmake -u "$name.AppImage" -o "$name.AppImage.zsync" "$name.AppImage")
fi

rm -rf "$stage"
(cd "$dist" && sha256sum "$name".* > SHA256SUMS-linux.txt)
ls -l "$dist"
