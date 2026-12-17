#!/usr/bin/env bash
# Build the EN04 firmware and convert it to target/en04/syncmark-en04.uf2.
# Run from firmware/ inside `nix develop` (python3 comes from nixpkgs if it is not installed).
#
# Flash: double-tap the XIAO's reset button, a USB drive (XIAO-BOOT) appears, copy the .uf2
# onto it; the board restarts into the new firmware. See firmware/README.md (EN04).
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build-en04
elf=target/en04/thumbv7em-none-eabihf/release/syncmark-firmware
out=target/en04/syncmark-en04.uf2
# The image region of syncmark_core::layout::EN04: the converter refuses anything outside it.
args=("$elf" "$out" --start 0x27000 --end 0xBC000)

if command -v python3 >/dev/null; then
    python3 -I tools/elf2uf2.py "${args[@]}"
else
    nix shell nixpkgs#python3 -c python3 -I tools/elf2uf2.py "${args[@]}"
fi
