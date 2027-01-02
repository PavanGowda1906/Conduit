#!/usr/bin/env bash
# Builds conduit-call.jar, the small program that hands the computer the sound of a phone call (src/),
# and writes its checksum beside it. The same source and tools (JDK 17, build-tools 34.0.0, platform 35) always
# give the same bytes. Nothing is downloaded and no device is touched.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$here/../../../../scripts/android-env.sh"
tools="${ANDROID_HOME:?no Android SDK}/build-tools/34.0.0"
android="$ANDROID_HOME/platforms/android-35/android.jar"
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
cd "$here"
"$JAVA_HOME/bin/javac" -d "$out/test" src/io/conduit/call/Leash.java src/io/conduit/call/Wire.java test/io/conduit/call/CallTest.java
"$JAVA_HOME/bin/java" -cp "$out/test" io.conduit.call.CallTest
"$JAVA_HOME/bin/javac" -Xlint:-options -source 8 -target 8 -bootclasspath "$android" \
  -cp "$tools/core-lambda-stubs.jar" -d "$out/classes" src/io/conduit/call/*.java
"$tools/d8" --release --min-api 28 --lib "$android" --output "$out" "$out"/classes/io/conduit/call/*.class
python3 -I - "$out/classes.dex" conduit-call.jar <<'PY'
import sys, zipfile
dex, jar = sys.argv[1:]
with zipfile.ZipFile(jar, "w") as z, open(dex, "rb") as f:
    i = zipfile.ZipInfo("classes.dex", (1980, 1, 1, 0, 0, 0))
    i.compress_type = zipfile.ZIP_DEFLATED
    i.external_attr = 0o644 << 16
    z.writestr(i, f.read())
PY
sha256sum conduit-call.jar | cut -c1-64 > conduit-call.jar.sha256
echo "conduit-call.jar: $(wc -c < conduit-call.jar) bytes"
