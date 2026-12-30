#!/usr/bin/env bash
# Builds the release for Linux systems with musl in place of glibc (Alpine, and the Docker images
# made from it) for this machine's processor into target/dist/, <arch> being x86_64 or arm64:
#   MisterDownloadManager-<version>-linux-musl-<arch>.tar.gz   the plain programs
# For servers and containers: the headless app and the command line (docs/server.md). The programs
# are the same source as build-linux.sh's, and link Alpine's own libstdc++ and libgcc.
# Built, checked and tried in Alpine itself, in Docker: the Rust image pinned below, then a clean
# Alpine with nothing but what docs/server.md asks for.
# The release profile (the default) is slow to build; `dev` is quicker, for a try.
#   tools/installer/build-musl.sh [release|dev]
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
dist="$root/target/dist"
profile="${1:-release}"
# The tag kept to say which one; to move it on: `docker buildx imagetools inspect rust:1-alpine`.
rust="rust:1-alpine@sha256:8d4d01b8a90fa378730b35ca7a07c6dae02c95a3b4ca5e4905807206f26ae997"
alpine="alpine:3@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e"
forms="$(python3 "$root/tools/release/version.py" shell)" || { echo "tools/release/version.py failed" >&2; exit 1; }
eval "$forms"
case "$(uname -m)" in
  x86_64) arch=x86_64 smoke=x64 ;;
  aarch64) arch=arm64 smoke=arm64 ;;
  *) echo "no Linux release is built for $(uname -m)" >&2; exit 1 ;;
esac
name="MisterDownloadManager-$version_display-linux-musl-$arch"
programs=(misterdownloadmanager misterdownloadmanager-nmhost misterdownloadmanager-cli misterdownloadmanager-mcp)

stage="$dist/stage-musl"
rm -rf "$stage"
mkdir -p "$stage/$name"

# cmake and clang: the TLS libraries (aws-lc, BoringSSL and its bindings); clang's own library
# can't be loaded by a build script that is itself static, hence -crt-static off for the build. The
# build machine's paths are kept out of the programs, as in build-linux.sh.
docker run --rm -v "$root:/src:ro" -v "$stage/$name:/out" "$rust" sh -euc '
  apk add --no-cache build-base cmake clang-dev llvm-dev perl linux-headers git >/dev/null
  export CARGO_TARGET_DIR=/target CARGO_PROFILE_RELEASE_DEBUG=false
  export RUSTFLAGS="-C target-feature=-crt-static --remap-path-prefix=/usr/local/cargo=cargo --remap-path-prefix=/src=mdm"
  cd /src
  profile="$1"; shift
  cargo build --locked --profile "$profile" -p mdm-app -p mdm-nmhost -p mdm-cli -p mdm-mcp
  if [ "$profile" = dev ]; then built=/target/debug; else built="/target/$profile"; fi
  for p in "$@"; do
    strip --strip-all -o "/out/$p" "$built/$p"
    chmod 755 "/out/$p"
  done' sh "$profile" "${programs[@]}"
cp "$root/LICENSE" "$root/ATTRIBUTION.md" "$stage/$name/"

# On a clean Alpine: each program is for this processor, and a download works.
docker run --rm -v "$root:/src:ro" -v "$stage/$name:/mdm:ro" "$alpine" sh -euc '
  apk add --no-cache ca-certificates libgcc libstdc++ python3 >/dev/null
  python3 /src/tools/installer/smoke.py /mdm "$1"' sh "$smoke"

tar -C "$stage" --owner=0 --group=0 -czf "$dist/$name.tar.gz" "$name"
rm -rf "$stage"
echo "$dist/$name.tar.gz"
