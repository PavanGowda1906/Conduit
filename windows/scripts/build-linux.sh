#!/usr/bin/env bash
# Builds Conduit for Linux: host-service Rust tests, Flutter tests, a release build and (with
# --tar) build/dist/Conduit-Linux-<version>-<arch>.tar.gz with install.sh and the menu entry.
#
#   scripts/build-linux.sh [--version 2026.12.6] [--build-number N] [--skip-tests] [--tar]
#
# Versions are dated (YYYY.M.D), like the release tags (v2026.12.06). Needs Flutter, Rust and the
# GTK / appindicator / D-Bus development packages (README.md, "Linux").
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

version=""
build_number=""
skip_tests=0
tar=0
while (($#)); do
  case "$1" in
    --version) version="${2:?--version needs a value}"; shift 2 ;;
    --build-number) build_number="${2:?--build-number needs a value}"; shift 2 ;;
    --skip-tests) skip_tests=1; shift ;;
    --tar) tar=1; shift ;;
    -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

pub_version="$(sed -n 's/^version:[[:space:]]*\([0-9.]*\).*/\1/p' pubspec.yaml)"
version="${version:-$pub_version}"
if [[ ! "$version" =~ ^20[0-9]{2}\.[0-9]{1,2}\.[0-9]{1,3}$ ]]; then
  echo "version must be dated, YYYY.M.D (got '$version')" >&2
  exit 2
fi
build_number="${build_number:-$(sed -n 's/^version:[^+]*+\([0-9]*\).*/\1/p' pubspec.yaml)}"
build_number="${build_number:-1}"

case "$(uname -m)" in
  x86_64|amd64) arch=x86_64; flutter_arch=x64 ;;
  aarch64|arm64) arch=aarch64; flutter_arch=arm64 ;;
  *) echo "unsupported CPU: $(uname -m)" >&2; exit 2 ;;
esac

if ((!skip_tests)); then
  echo "==> Rust host services (conduit_host)"
  (cd rust && cargo test -p conduit_host --locked)
  echo "==> Flutter tests"
  flutter test
fi

echo "==> Release build $version+$build_number ($arch)"
flutter build linux --release --build-name "$version" --build-number "$build_number"

bundle="build/linux/$flutter_arch/release/bundle"
[[ -x "$bundle/conduit" ]] || { echo "build produced no $bundle/conduit" >&2; exit 1; }
cp linux/packaging/com.conduit.linux.desktop linux/packaging/install.sh linux/packaging/README-LINUX.txt "$bundle/"

if ((tar)); then
  mkdir -p build/dist
  name="Conduit-Linux-$version-$arch"
  staging="build/dist/$name"
  rm -rf "$staging"
  cp -a "$bundle" "$staging"
  tar -C build/dist -czf "build/dist/$name.tar.gz" "$name"
  rm -rf "$staging"
  echo "==> build/dist/$name.tar.gz"
fi
echo "==> $bundle/conduit"
