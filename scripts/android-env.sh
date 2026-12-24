# Sourced (sh, bash or zsh): picks a JDK 17 and the Android SDK if they are not already configured.
# macOS: ~/.local/jdk17/*/Contents/Home, /Library/Java/JavaVirtualMachines/*, ~/Library/Android/sdk.
# Linux: ~/.local/jdk17/* (Temurin tarball), /usr/lib/jvm/*, ~/Android/Sdk.
# No shell globs: zsh aborts on a pattern that matches nothing, so candidates come from find.
if [ -z "${JAVA_HOME:-}" ] || ! "$JAVA_HOME/bin/java" -version 2>&1 | grep -q '"17\.'; then
  for _conduit_java in $(
    for _root in "$HOME/.local/jdk17" /Library/Java/JavaVirtualMachines /usr/lib/jvm; do
      [ -d "$_root" ] && find "$_root" -maxdepth 5 -path '*/bin/java' 2>/dev/null
    done
  ); do
    if "$_conduit_java" -version 2>&1 | grep -q '"17\.'; then
      export JAVA_HOME="${_conduit_java%/bin/java}"
      export PATH="$JAVA_HOME/bin:$PATH"
      break
    fi
  done
  unset _conduit_java
fi
if [ -z "${ANDROID_HOME:-}" ]; then
  for _conduit_sdk in "$HOME/Library/Android/sdk" "$HOME/Android/Sdk"; do
    if [ -d "$_conduit_sdk" ]; then
      export ANDROID_HOME="$_conduit_sdk"
      break
    fi
  done
  unset _conduit_sdk
fi
export ANDROID_SDK_ROOT="${ANDROID_HOME:-}"
