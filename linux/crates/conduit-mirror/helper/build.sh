#!/usr/bin/env bash
# Builds conduit-mouse.jar, the small programs that give the phone true mouse events (Main) and a window's screen the
# touch panel "Continue here" needs (Twin) (src/, our own code), and writes its checksum beside it. The app takes the jar in when it is here (../build.rs); without it the
# app builds as well and the mouse goes through scrcpy. The same source and tools (JDK 17, build-tools
# 34.0.0, platform 35) always give the same bytes. Nothing is downloaded and no device is touched.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$here/../../../../scripts/android-env.sh"
tools="${ANDROID_HOME:?no Android SDK}/build-tools/34.0.0"
android="$ANDROID_HOME/platforms/android-35/android.jar"
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
cd "$here"
"$JAVA_HOME/bin/javac" -d "$out/test" src/io/conduit/mouse/{Strokes,Abilities}.java test/io/conduit/mouse/*.java
"$JAVA_HOME/bin/java" -cp "$out/test" io.conduit.mouse.StrokesTest
"$JAVA_HOME/bin/java" -cp "$out/test" io.conduit.mouse.AbilitiesTest
"$JAVA_HOME/bin/javac" -Xlint:-options -source 8 -target 8 -bootclasspath "$android" \
  -cp "$tools/core-lambda-stubs.jar" -d "$out/classes" src/io/conduit/mouse/*.java
"$tools/d8" --release --min-api 28 --lib "$android" --output "$out" "$out"/classes/io/conduit/mouse/*.class
python3 -I - "$out/classes.dex" conduit-mouse.jar <<'PY'
import sys, zipfile
dex, jar = sys.argv[1:]
with zipfile.ZipFile(jar, "w") as z, open(dex, "rb") as f:
    i = zipfile.ZipInfo("classes.dex", (1980, 1, 1, 0, 0, 0))
    i.compress_type = zipfile.ZIP_DEFLATED
    i.external_attr = 0o644 << 16
    z.writestr(i, f.read())
PY
sha256sum conduit-mouse.jar | cut -c1-64 > conduit-mouse.jar.sha256
echo "conduit-mouse.jar: $(wc -c < conduit-mouse.jar) bytes"
