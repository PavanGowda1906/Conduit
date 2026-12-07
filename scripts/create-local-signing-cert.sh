#!/usr/bin/env bash
# One-time, offline: creates the "Conduit Local Dev" self-signed code-signing identity in the
# login Keychain, which scripts/run-macos.sh signs the app with. A stable identity keeps macOS's
# Local Network and Keychain grants across rebuilds (ad-hoc signatures change on every build).
#
#   bash scripts/create-local-signing-cert.sh
#
# Idempotent: exits 0 without changes when an identity with that name already exists.
# Nothing leaves this Mac: the key is generated locally with /usr/bin/openssl, imported into the
# login Keychain (usable by /usr/bin/codesign only), and trusted for code signing for this user.
# macOS asks for your login password once, to change the certificate's trust setting.
# The private key and the temporary PKCS#12 file live in a private temp directory that is
# removed on exit; nothing is printed except the certificate name and its SHA-1 fingerprint.
set -euo pipefail

NAME="Conduit Local Dev"
OPENSSL=/usr/bin/openssl
SECURITY=/usr/bin/security
DAYS=3650

fail() { echo "error: $*" >&2; exit 1; }

[ "$(uname -s)" = "Darwin" ] || fail "macOS only"
[ -x "$OPENSSL" ] || fail "$OPENSSL not found"
[ -x "$SECURITY" ] || fail "$SECURITY not found"

# Same lookup as scripts/run-macos.sh: `find-identity -v` lists only identities codesign can use.
# The output is captured first: `grep -q` closing a pipe early under pipefail would read as
# "not found" and create a duplicate.
VALID="$("$SECURITY" find-identity -v -p codesigning 2>/dev/null || true)"
ALL="$("$SECURITY" find-identity -p codesigning 2>/dev/null || true)"
if grep -Fq "\"$NAME\"" <<<"$VALID"; then
  echo "\"$NAME\" already exists and is valid for code signing; nothing to do."
  exit 0
fi
# Present but not (yet) trusted: do not create a second one with the same name.
if grep -Fq "\"$NAME\"" <<<"$ALL"; then
  echo "\"$NAME\" already exists in a keychain but is not trusted for code signing." >&2
  echo "Open Keychain Access, find the \"$NAME\" certificate, and set Trust > Code Signing to Always Trust," >&2
  echo "or delete it and run this script again." >&2
  exit 0
fi

KEYCHAIN="$("$SECURITY" login-keychain 2>/dev/null | sed -e 's/^[[:space:]]*"//' -e 's/"[[:space:]]*$//')"
[ -n "$KEYCHAIN" ] && [ -f "$KEYCHAIN" ] || KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"
[ -f "$KEYCHAIN" ] || fail "login keychain not found"

umask 077
WORK="$(mktemp -d "${TMPDIR:-/tmp}/conduit-signing.XXXXXX")"
cleanup() {
  # Overwrite the private key material before removing it.
  for f in "$WORK"/key.pem "$WORK"/identity.p12; do
    [ -f "$f" ] && dd if=/dev/zero of="$f" bs=1 count="$(wc -c <"$f")" conv=notrunc 2>/dev/null || true
  done
  rm -rf "$WORK"
}
trap cleanup EXIT

cat >"$WORK/cert.cnf" <<EOF
[ req ]
distinguished_name = dn
x509_extensions = ext
prompt = no

[ dn ]
CN = $NAME

[ ext ]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
subjectKeyIdentifier = hash
EOF

echo "Creating \"$NAME\" (RSA 2048, $DAYS days)…"
"$OPENSSL" req -x509 -newkey rsa:2048 -nodes -sha256 -days "$DAYS" \
  -config "$WORK/cert.cnf" -keyout "$WORK/key.pem" -out "$WORK/cert.pem" 2>/dev/null \
  || fail "openssl could not create the certificate"

# A random, single-use password for the temporary PKCS#12 file (never shown or stored).
P12_PASS="$("$OPENSSL" rand -hex 24)"
export P12_PASS
"$OPENSSL" pkcs12 -export -inkey "$WORK/key.pem" -in "$WORK/cert.pem" -name "$NAME" \
  -out "$WORK/identity.p12" -passout env:P12_PASS 2>/dev/null \
  || fail "openssl could not package the identity"

# Only codesign may use the key without asking.
"$SECURITY" import "$WORK/identity.p12" -k "$KEYCHAIN" -f pkcs12 -P "$P12_PASS" -T /usr/bin/codesign >/dev/null \
  || fail "could not import the identity into $KEYCHAIN"
unset P12_PASS

# User-level trust for code signing only (macOS asks for the login password here).
"$SECURITY" add-trusted-cert -r trustRoot -p codeSign -k "$KEYCHAIN" "$WORK/cert.pem" \
  || fail "could not trust the certificate for code signing (it was imported; set its trust in Keychain Access)"

VALID="$("$SECURITY" find-identity -v -p codesigning 2>/dev/null || true)"
if grep -Fq "\"$NAME\"" <<<"$VALID"; then
  FINGERPRINT="$("$OPENSSL" x509 -in "$WORK/cert.pem" -noout -fingerprint -sha1 | sed 's/^.*=//')"
  echo "Done: \"$NAME\" ($FINGERPRINT) is ready. scripts/run-macos.sh will sign with it."
else
  fail "\"$NAME\" was imported but codesign does not list it as valid; check its trust in Keychain Access"
fi
