#!/usr/bin/env bash
# Vendors every crate the Linux workspace needs (linux/Cargo.toml, including the shared core in crates/) so the
# Debian and Fedora packages build with no network access.
#
#   bash linux/scripts/vendor-crates.sh                 # writes linux/target/dist/conduit-vendor-<version>.tar.xz
#   bash linux/scripts/vendor-crates.sh --out DIR       # ... into DIR instead
#   bash linux/scripts/vendor-crates.sh --extract       # also unpacks vendor/ + LICENSE.dependencies at the repo root
#                                                       # (Debian native source package: dpkg-source packs them)
#   bash linux/scripts/vendor-crates.sh --licenses      # only prints the licence report (no vendoring)
#   bash linux/scripts/vendor-crates.sh --debian-copyright
#                                                       # only rewrites the generated vendor/* stanzas in
#                                                       # linux/packaging/debian/copyright (every vendored crate)
#
# The tarball holds, relative to the source tree root:
#   vendor/<crate>-<version>/   cargo vendor --versioned-dirs output (all targets, as cargo requires)
#   LICENSE.dependencies        crate, version and licence of every crate linked into the Linux binary
#   cargo-vendor.txt            "name vX.Y.Z" per linked crate (Fedora's cargo-rpm-macros reads it from %license
#                               and emits Provides: bundled(crate(name)) = version)
#
# The packages then point cargo at vendor/ through a config.toml in their private CARGO_HOME and build with
# --offline --locked. Nothing here talks to a phone. The only network access is cargo fetching crates.io sources.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MANIFEST="$ROOT/linux/Cargo.toml"
OUT="$ROOT/linux/target/dist"
EXTRACT=0
LICENSES_ONLY=0
DEB_COPYRIGHT=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) OUT="${2:?--out needs a directory}"; shift 2 ;;
    --extract) EXTRACT=1; shift ;;
    --licenses) LICENSES_ONLY=1; shift ;;
    --debian-copyright) DEB_COPYRIGHT=1; shift ;;
    -h|--help) sed -n '2,21p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "vendor-crates.sh: unknown argument: $1" >&2; exit 2 ;;
  esac
done

for tool in cargo python3 tar xz; do
  command -v "$tool" >/dev/null || { echo "vendor-crates.sh: $tool is required" >&2; exit 1; }
done

VERSION="$(sed -n '/^\[workspace\.package\]/,/^\[/{s/^version *= *"\(.*\)"/\1/p}' "$MANIFEST")"
[[ -n "$VERSION" ]] || { echo "vendor-crates.sh: no [workspace.package] version in $MANIFEST" >&2; exit 1; }

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# Licence report: walk the resolve graph from conduit-gtk along normal (linked) edges, for both
# packaged architectures. Build-only and dev-only crates are not in the shipped binary, so they are not listed.
license_report() {
  local dest="$1"
  local t
  for t in x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
    cargo metadata --format-version 1 --locked --manifest-path "$MANIFEST" --filter-platform "$t" \
      >"$WORK/meta-$t.json"
  done
  python3 -I - "$dest" "$WORK"/meta-*.json <<'PY'
import json, sys

dest = sys.argv[1]
linked = {}  # (name, version) -> licence
for path in sys.argv[2:]:
    with open(path, encoding="utf-8") as f:
        meta = json.load(f)
    pkgs = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    # Only the shipped binary's package (conduit-gtk -> /usr/bin/conduit); test-only workspace members are skipped.
    stack = [m for m in meta["workspace_members"] if pkgs[m]["name"] == "conduit-gtk"]
    if not stack:
        sys.exit("vendor-crates.sh: conduit-gtk is not a workspace member")
    seen = set()
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    for pid in seen:
        p = pkgs[pid]
        if p["source"] is None:  # workspace and path crates: Conduit itself, GPL-3.0-or-later
            continue
        lic = (p.get("license") or "").strip()
        if not lic:
            lic = "LicenseRef-see-" + (p.get("license_file") or "crate")
        # Legacy "MIT/Apache-2.0" means OR.
        lic = " OR ".join(part.strip() for part in lic.split("/"))
        # A flat "A OR B" choice is order-independent: sort it so "MIT OR Apache-2.0" and "Apache-2.0 OR MIT" merge.
        if "(" not in lic and " AND " not in lic and " WITH " not in lic:
            lic = " OR ".join(sorted(t.strip() for t in lic.split(" OR ")))
        linked[(p["name"], p["version"])] = lic

def wrap(expr):
    return f"({expr})" if (" OR " in expr or " AND " in expr) else expr

exprs = sorted({lic for lic in linked.values()})
with open(dest + "/LICENSE.dependencies", "w", encoding="utf-8") as f:
    f.write("Crates statically linked into /usr/bin/conduit (Linux, x86_64 + aarch64), from cargo metadata.\n")
    f.write("Each crate's full licence text is in vendor/<crate>-<version>/ of the vendored sources.\n\n")
    for (name, ver), lic in sorted(linked.items()):
        f.write(f"{name} {ver}: {lic}\n")
with open(dest + "/cargo-vendor.txt", "w", encoding="utf-8") as f:
    for (name, ver) in sorted(linked):
        f.write(f"{name} v{ver}\n")
with open(dest + "/license-expression.txt", "w", encoding="utf-8") as f:
    # Conduit itself, the bundled fonts (Apache-2.0 Material Symbols, OFL-1.1 text faces), then the crates.
    parts = ["GPL-3.0-or-later", "Apache-2.0", "OFL-1.1"] + [wrap(e) for e in exprs]
    out, seen_parts = [], set()
    for part in parts:
        if part not in seen_parts:
            seen_parts.add(part)
            out.append(part)
    f.write(" AND ".join(out) + "\n")
print(f"{len(linked)} linked crates, {len(exprs)} distinct licence expressions", file=sys.stderr)
PY
}

# Debian copyright: one stanza per vendored crate (all targets, since the source package ships all of them),
# between the BEGIN/END marker comments of linux/packaging/debian/copyright. Unknown licence names fail the run so
# a matching stand-alone License paragraph gets added by hand.
debian_copyright() {
  local file="$ROOT/linux/packaging/debian/copyright"
  cargo metadata --format-version 1 --locked --manifest-path "$MANIFEST" >"$WORK/meta-all.json"
  python3 -I - "$file" "$WORK/meta-all.json" <<'PY'
import json, re, sys

path, meta_path = sys.argv[1], sys.argv[2]
with open(meta_path, encoding="utf-8") as f:
    meta = json.load(f)
KNOWN = {"0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "LGPL-2.1-or-later", "MIT", "MPL-2.0",
         "Unicode-3.0", "Unlicense", "Zlib", "Apache-2.0 with LLVM exception"}

def dep5(lic):
    lic = " OR ".join(part.strip() for part in lic.split("/"))
    lic = lic.replace("Apache-2.0 WITH LLVM-exception", "Apache-2.0 with LLVM exception")
    m = re.fullmatch(r"\((.+?)\) AND (.+)", lic)
    if m:  # "(A OR B) AND C" -> "A or B, and C" (DEP-5 groups with a comma, it has no parentheses)
        lic = f"{m.group(1)}, AND {m.group(2)}"
    lic = lic.replace(" OR ", " or ").replace(" AND ", " and ")
    names = {n.strip() for n in re.split(r",? and | or ", lic)}
    unknown = names - KNOWN
    if unknown:
        sys.exit(f"vendor-crates.sh: add a License paragraph for {sorted(unknown)} to {path}")
    return lic

out = []
for p in sorted((p for p in meta["packages"] if p["source"] is not None), key=lambda p: (p["name"], p["version"])):
    lic = (p.get("license") or "").strip()
    if not lic:
        sys.exit(f"vendor-crates.sh: {p['name']} {p['version']} declares no SPDX licence; write its stanza by hand")
    authors = [re.sub(r"\s*<[^>]*>", "", a).strip() for a in p.get("authors") or []]
    authors = [a for a in authors if a] or [f"The {p['name']} authors"]
    out.append(f"Files: vendor/{p['name']}-{p['version']}/*\n"
               "Copyright: " + "\n           ".join(authors) + "\n"
               f"License: {dep5(lic)}\n")

begin, end = "# BEGIN vendored crates", "# END vendored crates"
with open(path, encoding="utf-8") as f:
    text = f.read()
i, j = text.index(begin), text.index(end)
head = text[:i] + begin + " (generated by linux/scripts/vendor-crates.sh --debian-copyright; do not edit)\n\n"
text = head + "\n".join(out) + "\n" + text[j:]
with open(path, "w", encoding="utf-8") as f:
    f.write(text)
print(f"{len(out)} vendored crate stanzas written to {path}", file=sys.stderr)
PY
}

if [[ "$DEB_COPYRIGHT" -eq 1 ]]; then
  debian_copyright
  exit 0
fi

if [[ "$LICENSES_ONLY" -eq 1 ]]; then
  license_report "$WORK"
  cat "$WORK/LICENSE.dependencies"
  echo
  echo "SPDX expression for the package License field (Fedora spec, Arch license=, Debian copyright):"
  cat "$WORK/license-expression.txt"
  exit 0
fi

STAGE="$WORK/stage"
mkdir -p "$STAGE"
echo "vendor-crates.sh: cargo vendor (linux workspace $VERSION)" >&2
# cargo prints the [source] config snippet on stdout; the packages write their own, so it is discarded.
cargo vendor --locked --versioned-dirs --manifest-path "$MANIFEST" "$STAGE/vendor" >/dev/null
license_report "$STAGE"
mv "$STAGE/license-expression.txt" "$WORK/license-expression.txt"

mkdir -p "$OUT"
TARBALL="$OUT/conduit-vendor-$VERSION.tar.xz"
# Reproducible archive: fixed order, owner and mtime (the commit time when available).
EPOCH="${SOURCE_DATE_EPOCH:-$(git -C "$ROOT" log -1 --format=%ct 2>/dev/null || echo 0)}"
tar --sort=name --mtime="@$EPOCH" --owner=0 --group=0 --numeric-owner \
  -C "$STAGE" -cf - vendor LICENSE.dependencies cargo-vendor.txt | xz -T0 -9 >"$TARBALL"
echo "vendor-crates.sh: wrote $TARBALL ($(du -h "$TARBALL" | cut -f1))" >&2

if [[ "$EXTRACT" -eq 1 ]]; then
  rm -rf "$ROOT/vendor"
  tar -C "$ROOT" -xJf "$TARBALL"
  echo "vendor-crates.sh: extracted vendor/, LICENSE.dependencies and cargo-vendor.txt into $ROOT" >&2
fi

echo "License expression: $(cat "$WORK/license-expression.txt")" >&2
