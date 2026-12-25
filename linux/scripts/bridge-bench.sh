#!/usr/bin/env bash
# Delay of video and touch through the real adb program and Conduit's encrypted bridge, over a modelled link.
# Touches no phone, no USB and no running adb server: everything runs in a sandbox without a network.
#   bridge-bench.sh <round trip ms> <link Mbit/s> <fps> <video kbit/s> <0|1|bridge|paced> [Mbit/s during a dip]
# Needs bwrap, python3 and adb.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
adb=$(readlink -f "$(command -v adb)")
bridge=${CONDUIT_BRIDGE_BIN:-$(cargo test --manifest-path "$here/../../Cargo.toml" --release -p conduit-transport \
  --test adb_bridge --no-run 2>&1 | sed -n 's/.*Executable.*(\(.*\))/\1/p')}
[ "${bridge:0:1}" = / ] || bridge="$here/../../$bridge"
exec bwrap --unshare-all --die-with-parent --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib /lib64 \
  --symlink usr/bin /bin --ro-bind /etc /etc --proc /proc --dev /dev --tmpfs /tmp --tmpfs /home --dir /home/t \
  --clearenv --setenv HOME /home/t --setenv PATH /usr/bin --setenv ADB_MDNS 0 --setenv ADB_LIBUSB 0 \
  --ro-bind "$(dirname "$adb")" /t --ro-bind "$bridge" /b/bridge --ro-bind "$here/bridge-bench.py" /b/bench.py \
  python3 -I /b/bench.py "$@"
