# Sourced: picks a JDK 17 and the Android SDK if they are not already configured.
if [ -z "${JAVA_HOME:-}" ] || ! "$JAVA_HOME/bin/java" -version 2>&1 | grep -q '"17\.'; then
  for c in "$HOME"/.local/jdk17/*/Contents/Home /Library/Java/JavaVirtualMachines/temurin-17.jdk/Contents/Home; do
    [ -x "$c/bin/java" ] && export JAVA_HOME="$c" && break
  done
fi
[ -z "${ANDROID_HOME:-}" ] && [ -d "$HOME/Library/Android/sdk" ] && export ANDROID_HOME="$HOME/Library/Android/sdk"
export ANDROID_SDK_ROOT="${ANDROID_HOME:-}"
