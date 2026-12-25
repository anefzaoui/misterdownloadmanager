#!/bin/sh

set -eu

# Usage: build-appimage.sh <tree> <version> <x86_64|arm64> [<static nmhost>]
# <tree> is the folder from build-linux.sh's tar.gz. Run it on Arch, in an empty folder.
# <static nmhost> is the browser helper built for musl (release.yml): copied out of the
# AppImage's mount it must run on musl systems too (#253).
TREE=$1
VERSION=$2
FILE_ARCH=$3
NMHOST=${4:-"$TREE/misterdownloadmanager-nmhost"}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)

# Pinned: bump the commit and both checksums together.
ANYLINUX_TOOLS_COMMIT=fe3fd90c8199206bec3e83ab154928835cb56930
SHARUN="https://raw.githubusercontent.com/pkgforge-dev/Anylinux-AppImages/$ANYLINUX_TOOLS_COMMIT/useful-tools/quick-sharun.sh"
SHARUN_SHA256="8018db1f62c661c54be2aedef58af0573190ad6c96595ab1d48a57b49537fc87"

export VERSION
export OUTPATH=./dist
export OUTNAME="MisterDownloadManager-$VERSION-linux-$FILE_ARCH.AppImage"
export UPINFO="gh-releases-zsync|anefzaoui|misterdownloadmanager|latest|MisterDownloadManager-*-linux-$FILE_ARCH*.AppImage.zsync"
export ICON="$ROOT/data/linux/misterdownloadmanager.svg"
export DESKTOP="$ROOT/data/linux/io.github.anefzaoui.misterdownloadmanager.desktop"
export DEPLOY_OPENGL=1
export DEPLOY_VULKAN=1

# Remove leftovers
rm -rf "$PWD/AppDir" "$PWD/dist"

# ADD LIBRARIES
wget --retry-connrefused --tries=30 "$SHARUN" -O ./quick-sharun
printf '%s  %s\n' "$SHARUN_SHA256" ./quick-sharun | sha256sum -c -
chmod +x ./quick-sharun

# Deploy dependencies
./quick-sharun \
	"$TREE/misterdownloadmanager" \
	"$TREE/misterdownloadmanager-cli" \
	"$TREE/misterdownloadmanager-mcp" \
	"$NMHOST"

# The browser add-on and the licences, beside the programs as in the tar.gz
install -D -m 644 "$TREE/mdm-firefox.xpi" "$TREE/LICENSE" "$TREE/ATTRIBUTION.md" AppDir/bin/
cp -r "$TREE/extension-chromium" AppDir/bin/
# The desktop's file metadata and the one-colour tray icon
mkdir -p AppDir/share/metainfo AppDir/share/icons/hicolor/256x256/apps
mkdir -p AppDir/share/metainfo AppDir/share/icons/hicolor/symbolic/apps
install -D -m 644 "$ROOT/data/linux/io.github.anefzaoui.misterdownloadmanager.metainfo.xml" \
	AppDir/share/metainfo/io.github.anefzaoui.misterdownloadmanager.metainfo.xml
install -D -m 644 "$ROOT/crates/app/assets/icons/app/mdm-256.png" \
	AppDir/share/icons/hicolor/256x256/apps/io.github.anefzaoui.misterdownloadmanager.png
install -D -m 644 "$ROOT/crates/app/assets/icons/app/mdm-symbolic.svg" \
	AppDir/share/icons/hicolor/symbolic/apps/io.github.anefzaoui.misterdownloadmanager-symbolic.svg

# Turn AppDir into AppImage
./quick-sharun --make-appimage

# Test the app for 12 seconds, if the test fails due to the app
# having issues running in the CI use --simple-test instead
./quick-sharun --test ./dist/*.AppImage
