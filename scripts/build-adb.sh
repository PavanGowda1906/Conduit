#!/usr/bin/env bash
# Builds adb (Android's command line tool, Apache License 2.0) for the Mac app, for both kinds of Mac in one
# file and for macOS 13 and later, and stages it with its licences under macos/.build/adb/.
#
# Why Conduit brings its own: the cable, the phone's setup, app windows and PC Mode need adb, and a new user
# should not have to install Homebrew for it. An adb that is already on the Mac still comes first
# (TunnelModel.locateADB). It is built from source because Google's ready-made one may not be passed on.
#
# Supply chain: every source has a pinned SHA-256 or commit. Nothing of Homebrew or MacPorts gets in: the
# libraries are built here and linked in, and the result may only need what is part of macOS.
#
# mDNS is off (it is off by default in this source): Conduit finds phones itself, and a second program that
# searches the network would make macOS ask about it.
#
# Needs cmake and pkg-config; uses ninja when it is there.
#   bash scripts/build-adb.sh            # build, or do nothing when this version is staged already
#   bash scripts/build-adb.sh --force
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ROOT/macos/.build/adb"
WORK="$ROOT/macos/.build/adb-src"
PREFIX="$WORK/prefix"
export MACOSX_DEPLOYMENT_TARGET="13.0"   # as the app: macos/project.yml
ARCHS="arm64;x86_64"

VERSION="37.0.1"
ADB_URL="https://github.com/nmeum/android-tools/releases/download/$VERSION/android-tools-$VERSION.tar.xz"
ADB_SHA256="bf9647dd9cdfebf9540765c075c002b4a562bae911d226ef47be4db38a37cc03"
# The last protobuf that does not need Abseil as well.
PROTOBUF_URL="https://github.com/protocolbuffers/protobuf/releases/download/v21.12/protobuf-cpp-3.21.12.tar.gz"
PROTOBUF_SHA256="4eab9b524aa5913c6fffb20b2a8abf5ef7f95a80bc0701f3a6dbb4c607f73460"
ZSTD_URL="https://github.com/facebook/zstd/releases/download/v1.5.7/zstd-1.5.7.tar.gz"
ZSTD_SHA256="eb33e51f49a15e023950cd7825ca74a4a2b43db8354825ac24fc1b7ee09e6fa3"
LZ4_URL="https://github.com/lz4/lz4/releases/download/v1.10.0/lz4-1.10.0.tar.gz"
LZ4_SHA256="537512904744b35e232912055ccf8ec66d768639ff3abe5788d90d792ec5f48b"
# Brotli publishes no source file with a checksum, so its tag is checked against the commit.
BROTLI_TAG="v1.2.0"
BROTLI_COMMIT="028fb5a23661f123017c060daa546b55cf4bde29"

die() { echo "error: $*" >&2; rm -rf "$OUT"; exit 1; }
sha256_of() { shasum -a 256 "$1" | awk '{print $1}'; }

STAMP="$VERSION $(sha256_of "${BASH_SOURCE[0]}")"
if [ "${1:-}" != "--force" ] && [ -x "$OUT/adb" ] && [ "$(cat "$OUT/.stamp" 2>/dev/null || true)" = "$STAMP" ]; then
  echo "adb $VERSION is staged already ($OUT/adb)"
  exit 0
fi
for tool in cmake pkg-config curl git; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool is needed to build adb"
done
GENERATOR="Unix Makefiles"
command -v ninja >/dev/null 2>&1 && GENERATOR="Ninja"

rm -rf "$OUT" "$PREFIX" "$WORK/build"
mkdir -p "$WORK/download" "$WORK/build" "$PREFIX/lib/pkgconfig"
LOG="$WORK/build.log"
: >"$LOG"
# Only what is built here, never what the Mac happens to have.
export PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig"
unset PKG_CONFIG_PATH CPATH LIBRARY_PATH CMAKE_PREFIX_PATH CFLAGS CXXFLAGS LDFLAGS

fetch() { # url sha256 folder
  local file="$WORK/download/${1##*/}"
  if [ ! -f "$file" ] || [ "$(sha256_of "$file")" != "$2" ]; then
    curl -fsSL --proto '=https' --retry 3 --max-time 300 -o "$file" "$1" || die "could not download $1"
  fi
  [ "$(sha256_of "$file")" = "$2" ] || die "${1##*/} has SHA-256 $(sha256_of "$file"), expected $2"
  rm -rf "${WORK:?}/$3"
  mkdir -p "$WORK/$3"
  tar -xf "$file" -C "$WORK/$3" --strip-components 1
}

build() { # name source-folder target [cmake options]
  local name="$1" source="$2" target="$3"
  shift 3
  echo "== $name"
  if ! { cmake -S "$source" -B "$WORK/build/$name" -G "$GENERATOR" \
           -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_ARCHITECTURES="$ARCHS" \
           -DCMAKE_OSX_DEPLOYMENT_TARGET="$MACOSX_DEPLOYMENT_TARGET" \
           -DCMAKE_INSTALL_PREFIX="$PREFIX" -DCMAKE_PREFIX_PATH="$PREFIX" -DCMAKE_INSTALL_LIBDIR=lib \
           -DCMAKE_IGNORE_PREFIX_PATH="/opt/homebrew;/opt/local;/usr/local" \
           -DCMAKE_FIND_USE_PACKAGE_REGISTRY=OFF -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
           -DBUILD_SHARED_LIBS=OFF "$@" \
         && cmake --build "$WORK/build/$name" --target "$target" --parallel "$(sysctl -n hw.ncpu)"; } >>"$LOG" 2>&1; then
    grep -nE 'error|Error' "$LOG" | tail -30 >&2
    tail -30 "$LOG" >&2
    die "could not build $name (log: $LOG)"
  fi
}

fetch "$PROTOBUF_URL" "$PROTOBUF_SHA256" protobuf
fetch "$ZSTD_URL" "$ZSTD_SHA256" zstd
fetch "$LZ4_URL" "$LZ4_SHA256" lz4
fetch "$ADB_URL" "$ADB_SHA256" android-tools
if [ "$(git -C "$WORK/brotli" rev-parse HEAD 2>/dev/null || true)" != "$BROTLI_COMMIT" ]; then
  rm -rf "$WORK/brotli"
  git -c advice.detachedHead=false clone --quiet --depth 1 --branch "$BROTLI_TAG" \
    https://github.com/google/brotli.git "$WORK/brotli" || die "could not clone brotli $BROTLI_TAG"
  GOT="$(git -C "$WORK/brotli" rev-parse HEAD)"
  [ "$GOT" = "$BROTLI_COMMIT" ] || die "brotli tag $BROTLI_TAG points at $GOT, expected $BROTLI_COMMIT (tag moved?)"
fi

build protobuf "$WORK/protobuf" install -Dprotobuf_BUILD_TESTS=OFF -Dprotobuf_WITH_ZLIB=OFF -DCMAKE_CXX_STANDARD=17
build zstd "$WORK/zstd/build/cmake" install -DZSTD_BUILD_PROGRAMS=OFF -DZSTD_BUILD_SHARED=OFF -DZSTD_BUILD_TESTS=OFF
build lz4 "$WORK/lz4/build/cmake" install -DLZ4_BUILD_CLI=OFF -DLZ4_BUILD_LEGACY_LZ4C=OFF -DBUILD_STATIC_LIBS=ON
build brotli "$WORK/brotli" install -DBROTLI_DISABLE_TESTS=ON -DBROTLI_BUILD_TOOLS=OFF
# The source asks for PCRE for its other tools; adb does not use it and is the only one built.
printf 'Name: libpcre2-8\nDescription: not used by adb\nVersion: 10.0\n' >"$PREFIX/lib/pkgconfig/libpcre2-8.pc"
# Two of its headers name a test that may look inside a class, with this macro of Google Test's.
mkdir -p "$PREFIX/include/gtest"
printf '#pragma once\n#define FRIEND_TEST(suite, name) friend class suite##_##name##_Test\n' >"$PREFIX/include/gtest/gtest_prod.h"
build adb "$WORK/android-tools" adb -DANDROID_TOOLS_PATCH_VENDOR=OFF -DANDROID_TOOLS_USE_BUNDLED_FMT=ON \
  -DANDROID_TOOLS_USE_BUNDLED_LIBUSB=ON -DANDROID_TOOLS_ADB_ENABLE_MDNS=OFF

BUILT="$WORK/build/adb/vendor/adb"
[ -x "$BUILT" ] || die "the build made no adb"
[ "$(lipo -archs "$BUILT" | tr ' ' '\n' | sort | tr '\n' ' ')" = "arm64 x86_64 " ] || die "adb is not for both kinds of Mac"
OTHERS="$(otool -L "$BUILT" | grep -E '^[[:space:]]' | awk '{print $1}' | grep -v -E '^(/usr/lib|/System/Library)/' || true)"
[ -z "$OTHERS" ] || die "adb needs libraries that are not part of macOS: $OTHERS"
[ "$(vtool -show-build "$BUILT" | grep -c 'minos 13\.0')" = 2 ] || die "adb is not for macOS 13"
# A library made for a newer macOS links with no more than a warning.
if grep -q "was built for newer" "$LOG"; then die "something in adb was built for a newer macOS (log: $LOG)"; fi

mkdir -p "$OUT/adb-licenses"
strip -x -o "$OUT/adb" "$BUILT"
chmod 755 "$OUT/adb"
"$OUT/adb" version >/dev/null || die "the built adb does not start"
V="$WORK/android-tools/vendor"
cp "$V/adb/NOTICE" "$OUT/adb-licenses/adb.txt"
cp "$WORK/android-tools/LICENSE" "$OUT/adb-licenses/android-tools.txt"
cp "$V/boringssl/LICENSE" "$OUT/adb-licenses/BoringSSL.txt"
cp "$V/libusb/COPYING" "$OUT/adb-licenses/libusb.txt"
cp "$V/fmtlib/LICENSE" "$OUT/adb-licenses/fmt.txt"
cp "$WORK/protobuf/LICENSE" "$OUT/adb-licenses/protobuf.txt"
cp "$WORK/zstd/LICENSE" "$OUT/adb-licenses/zstd.txt"
cp "$WORK/lz4/lib/LICENSE" "$OUT/adb-licenses/lz4.txt"
cp "$WORK/brotli/LICENSE" "$OUT/adb-licenses/brotli.txt"
cat >"$OUT/adb-licenses/README.txt" <<TEXT
adb is Android's debug bridge from the Android Open Source Project, built without changes of Conduit's from the
source package android-tools $VERSION (https://github.com/nmeum/android-tools). scripts/build-adb.sh in Conduit's source builds
it, with BoringSSL, libusb, fmt, protobuf, zstd, lz4 and Brotli linked in, and names where each source comes from.
TEXT
printf '%s\n' "$STAMP" >"$OUT/.stamp"
echo "Staged $OUT/adb (adb $VERSION, $(lipo -archs "$OUT/adb"), $(du -h "$OUT/adb" | awk '{print $1}'))"
