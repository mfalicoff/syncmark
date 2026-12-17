#!/usr/bin/env bash
# The Flutter app on a simulator / emulator against a throwaway BookOrbit (e2e/bookorbit.sh).
#
#   e2e/app_sim.sh            # integration test: sign in, read 3 pages, sync, check BookOrbit
#   e2e/app_sim.sh run        # launch the app to try by hand; BookOrbit stays up afterwards
#   KEEP=1 e2e/app_sim.sh     # leave BookOrbit up after the test
#   REUSE=1 e2e/app_sim.sh    # use the BookOrbit already started (e2e/.state/env)
#
# iOS Simulator on macOS (default; SIM picks the model, e.g. SIM="iPhone 17").
# PLATFORM=android uses a running Android emulator (adb), reaching BookOrbit at 10.0.2.2.
# No Bluetooth: simulators have no radio, so pairing with a bookmark is not covered.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
mode=${1:-test}
platform=${PLATFORM:-ios}
log() { printf '[app-sim] %s\n' "$*" >&2; }

# --- BookOrbit -------------------------------------------------------------------------------
if [ "$(uname)" = Darwin ] && command -v podman >/dev/null && [ -z "${CONTAINER_ENGINE:-}" ]; then
  state=$(podman machine inspect --format '{{.State}}' 2>/dev/null || true)
  if [ "$state" != running ]; then log "starting podman machine"; podman machine start >/dev/null; fi
fi
if [ -n "${REUSE:-}" ] && [ -f e2e/.state/env ]; then
  log "reusing BookOrbit from e2e/.state/env"
else
  # bookorbit.sh needs zip and python3, which the e2e shell provides.
  nix develop .#e2e -c e2e/bookorbit.sh up
fi
# shellcheck disable=SC1091
. e2e/.state/env
if [ "$mode" = test ] && [ -z "${KEEP:-}" ] && [ -z "${REUSE:-}" ]; then trap '"$root/e2e/bookorbit.sh" down' EXIT; fi

# The app reaches BookOrbit through the host: the iOS Simulator shares its network, the Android
# emulator sees the host as 10.0.2.2.
app_url=$BOOKORBIT_URL
[ "$platform" = android ] && app_url=${BOOKORBIT_URL/127.0.0.1/10.0.2.2}

# --- Toolchain -------------------------------------------------------------------------------
# Xcode builds break inside `nix develop` (Nix's clang wrapper, SDKROOT, CC/LD and a gcc `cc`
# leak into the Rust and Swift builds), so run Flutter with Apple's tools first on PATH and
# only rustup, Flutter and CocoaPods added.
clean() {
  local extra=""
  for tool in rustup flutter pod; do
    p=$(command -v "$tool" 2>/dev/null) && extra="$extra:$(dirname "$p")"
  done
  env -i HOME="$HOME" USER="$USER" LANG="${LANG:-en_US.UTF-8}" TERM="${TERM:-dumb}" \
    RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" ${CARGO_HOME:+CARGO_HOME="$CARGO_HOME"} \
    ${ANDROID_HOME:+ANDROID_HOME="$ANDROID_HOME"} ${JAVA_HOME:+JAVA_HOME="$JAVA_HOME"} \
    DEVELOPER_DIR="${XCODE_DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}" \
    PATH="/usr/bin:/bin:/usr/sbin:/sbin${extra}" "$@"
}

# --- Device ----------------------------------------------------------------------------------
if [ "$platform" = ios ]; then
  sim=${SIM:-iPhone 18 Pro}
  device=$(clean xcrun simctl list devices available -j |
    clean /usr/bin/python3 -c 'import json,sys; n=sys.argv[1]
d=[x for r in json.load(sys.stdin)["devices"].values() for x in r if x["name"]==n]
print(d[0]["udid"] if d else "")' "$sim")
  [ -n "$device" ] || { log "no available simulator named \"$sim\" (set SIM)"; exit 1; }
  log "booting $sim ($device)"
  clean xcrun simctl boot "$device" 2>/dev/null || true
  clean xcrun simctl bootstatus "$device" -b >/dev/null
  # Show the window (the test runs either way).
  clean open -b com.apple.iphonesimulator 2>/dev/null || true
else
  device=${DEVICE:-$(adb devices | awk '/^emulator-.*device$/ {print $1; exit}')}
  [ -n "$device" ] || { log "no Android emulator running (start one, or set DEVICE)"; exit 1; }
  log "using $device"
fi

defines=(
  --dart-define=BOOKORBIT_URL="$app_url"
  --dart-define=KOSYNC_USER="$KOSYNC_USER"
  --dart-define=KOSYNC_PASSWORD="$KOSYNC_PASSWORD"
  --dart-define=BOOK_HASH="$BOOK_HASH"
  --dart-define=BOOK_BOOK_ID="$BOOK_BOOK_ID"
  --dart-define=BOOKORBIT_ADMIN_USER="$BOOKORBIT_ADMIN_USER"
  --dart-define=BOOKORBIT_ADMIN_PASSWORD="$BOOKORBIT_ADMIN_PASSWORD"
)

cd app
case $mode in
  test)
    log "integration test on $device (first build compiles Rust: several minutes)"
    clean flutter test integration_test/bookorbit_test.dart -d "$device" "${defines[@]}"
    log "passed"
    ;;
  run)
    cat >&2 <<EOF
[app-sim] Sign in with:
            Server    $app_url
            Username  $KOSYNC_USER
            Password  $KOSYNC_PASSWORD
          and choose "SyncMark Test Book". BookOrbit's web UI: $BOOKORBIT_URL
          (admin / $BOOKORBIT_ADMIN_PASSWORD). Stop it with: e2e/bookorbit.sh down
EOF
    clean flutter run -d "$device"
    ;;
  *) echo "usage: $0 [test|run]" >&2; exit 2 ;;
esac
