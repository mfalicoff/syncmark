#!/usr/bin/env bash
# Regenerate every enclosure output (STEP/STL/DXF/renders) and run the checks.
#
#   hardware/enclosure/run.sh            # build + checks + all outputs
#   hardware/enclosure/run.sh checks     # checks only (fast, no exports)
#
# build123d is not in nixpkgs, so this keeps a uv venv in ~/.cache/syncmark-cad and points the
# manylinux OCP wheel at nixpkgs' libGL/libstdc++ (NixOS has no /usr/lib).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
cache="${SYNCMARK_CAD_CACHE:-$HOME/.cache/syncmark-cad}"
venv="$cache/venv"

if [ ! -x "$venv/bin/python" ]; then
  mkdir -p "$cache"
  nix shell nixpkgs#python312 nixpkgs#uv -c sh -c \
    "uv venv -p \$(command -v python3.12) '$venv' && VIRTUAL_ENV='$venv' uv pip install -r '$here/requirements.txt'"
fi

libs=$(nix build --no-link --print-out-paths \
  nixpkgs#libGL nixpkgs#xorg.libX11 nixpkgs#stdenv.cc.cc.lib nixpkgs#expat nixpkgs#zlib \
  nixpkgs#fontconfig.lib nixpkgs#freetype nixpkgs#xorg.libXext nixpkgs#xorg.libXrender \
  | grep -v -- '-man$' | sed 's|$|/lib|' | paste -sd:)

export LD_LIBRARY_PATH="$libs${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export MPLBACKEND=Agg
cd "$here"
exec "$venv/bin/python" build.py "$@"
