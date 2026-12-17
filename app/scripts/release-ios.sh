#!/usr/bin/env bash
# Build the iOS app and upload it to App Store Connect / TestFlight.
#
#   app/scripts/release-ios.sh                 # build number: minutes since the Unix epoch
#   app/scripts/release-ios.sh --build-number 42
#   app/scripts/release-ios.sh --no-upload     # build and export an .ipa only
#
# The upload uses the Apple ID signed in to Xcode (Settings > Accounts), so no
# App Store Connect API key is needed. The version (1.0.0) comes from pubspec.yaml.
# Each upload needs a build number higher than any already uploaded for that version;
# the default (epoch minutes) always increases.
set -euo pipefail

app_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo_dir="$(cd "$app_dir/.." && pwd)"

# Run inside the flake's dev shell (Flutter, rustup, the Xcode environment fixes).
if [[ -z "${IN_NIX_SHELL:-}" ]]; then
  exec nix develop "$repo_dir" --command "$0" "$@"
fi

build_number="$(( $(date +%s) / 60 ))"
upload=1
while [[ $# -gt 0 ]]; do
  case "$1" in
    --build-number) build_number="$2"; shift 2 ;;
    --no-upload) upload=0; shift ;;
    -h|--help) sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

export_options="$app_dir/ios/ExportOptions-upload.plist"
if [[ $upload -eq 0 ]]; then
  export_options="$(mktemp -d)/ExportOptions.plist"
  sed 's#<string>upload</string>#<string>export</string>#' "$app_dir/ios/ExportOptions-upload.plist" > "$export_options"
fi

marker="$(mktemp)"  # Xcode logs newer than this come from this run
cd "$app_dir"
echo "==> Building SyncMark build $build_number ($([[ $upload -eq 1 ]] && echo 'upload' || echo 'export only'))"
flutter build ipa --release --build-number "$build_number" --export-options-plist="$export_options"

if [[ $upload -eq 0 ]]; then
  echo "==> IPA written to $app_dir/build/ios/ipa"
  exit 0
fi

# Flutter prints the same "to upload…" hint either way; Xcode's distribution log has
# the real upload result.
# Xcode writes them to the per-user temp dir, not $TMPDIR (which nix develop changes).
log_dir="$(find "$(getconf DARWIN_USER_TEMP_DIR)" -maxdepth 1 -name 'Runner_*.xcdistributionlogs' -newer "$marker" 2>/dev/null | sort | tail -1)"
if [[ -n "$log_dir" ]] && grep -qh 'UPLOAD SUCCEEDED' "$log_dir"/*.log; then
  echo "==> Uploaded build $build_number. It shows in TestFlight once Apple finishes processing (5-30 min)."
elif [[ -n "$log_dir" ]]; then
  echo "==> Upload did not report success; see $log_dir" >&2
  grep -h 'ITMS-\|UPLOAD FAILED\|ERROR' "$log_dir"/*.log | sort -u | head -20 >&2
  exit 1
else
  echo "==> flutter finished, but no Xcode distribution log was found to confirm the upload." >&2
  exit 1
fi
