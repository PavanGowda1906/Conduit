#!/usr/bin/env bash
# Test gate for the Linux port. Runs, in order:
#   1. the shared core:      cargo test --workspace            (root Cargo.toml, crates/)
#   2. the Linux workspace:  cargo test --workspace            (linux/Cargo.toml)
#   3. optional clippy:      cargo clippy --all-targets -D warnings on the Linux workspace (--clippy)
#   4. packaging lint:       desktop-file-validate, appstreamcli, icon check, bash -n and shellcheck,
#                            each only when the tool is installed
#
# Usage: bash linux/scripts/test-linux.sh [--clippy] [--locked] [--linux-only|--core-only|--lint-only] [--no-lint]
# No step talks to a phone, the Secret Service or the user's clipboard.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
clippy=0 core=1 linux=1 lint=1
cargo_flags=()

for arg in "$@"; do
    case "$arg" in
        --clippy) clippy=1 ;;
        --locked) cargo_flags+=(--locked) ;;
        --linux-only) core=0 ;;
        --core-only) linux=0 ;;
        --lint-only) core=0 linux=0 ;;
        --no-lint) lint=0 ;;
        -h|--help) sed -n '2,10p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $arg" >&2; exit 2 ;;
    esac
done

step() { printf '\n==> %s\n' "$*"; }

if ((core || linux || clippy)) && ! command -v cargo >/dev/null 2>&1; then
    echo "cargo not found. Install Rust (Arch: pacman -S rustup && rustup default stable)." >&2
    exit 1
fi

if ((core)); then
    step "core workspace tests (crates/)"
    cargo test --manifest-path "$ROOT/Cargo.toml" --workspace "${cargo_flags[@]}"
fi

if ((linux)); then
    step "Linux workspace tests (linux/)"
    cargo test --manifest-path "$ROOT/linux/Cargo.toml" --workspace "${cargo_flags[@]}"
    if ((clippy)); then
        step "clippy (linux/, -D warnings)"
        cargo clippy --manifest-path "$ROOT/linux/Cargo.toml" --workspace --all-targets "${cargo_flags[@]}" \
            -- -D warnings
    fi
fi

if ((lint)); then
    pkg="$ROOT/linux/packaging"
    step "packaging and script lint"
    if command -v desktop-file-validate >/dev/null 2>&1; then
        desktop-file-validate "$pkg/io.conduit.Conduit.desktop" "$pkg/io.conduit.Conduit-autostart.desktop"
        echo "desktop files OK"
    else
        echo "skip: desktop-file-validate not installed"
    fi
    if command -v appstreamcli >/dev/null 2>&1; then
        appstreamcli validate --no-net "$pkg/io.conduit.Conduit.metainfo.xml"
    else
        echo "skip: appstreamcli not installed"
    fi
    bash "$pkg/icons/generate-icons.sh" --check
    scripts=("$ROOT"/linux/scripts/*.sh "$pkg/icons/generate-icons.sh" "$pkg"/appimage/*.sh "$pkg/arch/PKGBUILD")
    for script in "${scripts[@]}"; do
        bash -n "$script"
    done
    echo "bash -n OK"
    if command -v shellcheck >/dev/null 2>&1; then
        # PKGBUILD variables (pkgdir, depends, ...) are consumed by makepkg, so SC2034/SC2154 do not apply there.
        shellcheck --severity=warning "$ROOT"/linux/scripts/*.sh "$pkg/icons/generate-icons.sh" "$pkg"/appimage/*.sh
        shellcheck --severity=warning --shell=bash --exclude=SC2034,SC2154,SC2164 "$pkg/arch/PKGBUILD"
        echo "shellcheck OK"
    else
        echo "skip: shellcheck not installed"
    fi
fi

step "all requested Linux gates passed"
