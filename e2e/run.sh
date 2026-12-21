#!/usr/bin/env bash
# Full end-to-end run: fresh BookOrbit in containers, firmware simulation in Renode, the Rust
# companion against BookOrbit, and BookOrbit's web reader checked with Playwright.
#   e2e/run.sh            # everything, then tear BookOrbit down
#   KEEP=1 e2e/run.sh     # leave BookOrbit running (http://127.0.0.1:3399, admin / SyncMark-e2e-1)
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
renode_env='let pkgs = (builtins.getFlake "nixpkgs").legacyPackages.${builtins.currentSystem};
  in pkgs.buildEnv { name = "renode-test"; paths = [ pkgs.renode
       (pkgs.python3.withPackages (p: with p; [ robotframework psutil pyyaml telnetlib3 ])) ]; }'

echo "== BookOrbit"
nix develop .#e2e -c e2e/bookorbit.sh up
# shellcheck disable=SC1091
. e2e/.state/env
[ -n "${KEEP:-}" ] || trap 'e2e/bookorbit.sh down' EXIT

echo "== Firmware simulation (Renode): read 12 pages and sync"
export SIM_UART_LOG=$root/firmware/target/sim-uart.log
rm -f "$SIM_UART_LOG"
nix develop -c sh -c 'cd firmware && cargo build-sim -q'
(cd firmware && nix shell --impure --expr "$renode_env" -c \
  renode-test --variable "UART_LOG:$SIM_UART_LOG" renode/export_frames.robot >target/export.out 2>&1) ||
  { tail -20 firmware/target/export.out; exit 1; }

echo "== Companion against BookOrbit"
# The mid_book_, mid_chapter_ and web_reader_ tests move the lopsided and long books' positions:
# they run below, around their own web reader checks.
companion_e2e() { nix develop -c cargo test -q -p syncmark-companion --test bookorbit_e2e "$@" --ignored --test-threads=1; }
companion_e2e -- --skip mid_book_ --skip mid_chapter_ --skip web_reader_

echo "== Web reader opens at the pushed position (Playwright)"
nix develop .#e2e -c python3 e2e/web/reader_position.py --push 70 --expect-chapter 22 --out "$root/e2e/.state"
echo "== Different editions: end of the paper story opens the ebook's last chapter (Playwright)"
nix develop .#e2e -c python3 e2e/web/reader_position.py --book LOPSIDED --expect-chapter 20 --out "$root/e2e/.state"
echo "== Mid book, story mapping only: paper page 137 opens chapter 11 (Playwright)"
companion_e2e -- --exact mid_book_without_checkpoint_follows_the_story_mapping
nix develop .#e2e -c python3 e2e/web/reader_position.py --book LOPSIDED --expect-chapter 11 --exact --out "$root/e2e/.state"
echo "== Mid book, checkpoint \"page 137 = start of Chapter 15\": the reader opens chapter 15 (Playwright)"
companion_e2e -- --exact mid_book_checkpoint_moves_the_page_to_its_chapter
nix develop .#e2e -c python3 e2e/web/reader_position.py --book LOPSIDED --expect-chapter 15 --exact --out "$root/e2e/.state"
echo "== Mid chapter, page count only: paper page 41 opens the web reader at chapter 4, paragraph 119 (Playwright)"
companion_e2e -- --exact mid_chapter_page_carries_an_xpointer_to_its_paragraph
nix develop .#e2e -c python3 e2e/web/reader_position.py --book LONG --expect-chapter 4 --exact --expect-paragraph 119 --out "$root/e2e/.state"
echo "== Back: a place read in the web reader comes back as its paper page"
companion_e2e -- --exact web_reader_place_comes_back_as_the_paper_page
echo "== All end-to-end checks passed"
