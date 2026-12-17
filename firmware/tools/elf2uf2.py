#!/usr/bin/env python3
"""Convert the EN04 firmware ELF to a UF2 file for the XIAO's UF2 bootloader.

    elf2uf2.py <firmware.elf> <out.uf2> [--start 0x27000] [--end 0xBC000]

Only the ELF's loadable segments are converted (by load address, so .data's initial values
land in flash after .rodata). Every byte must lie inside [start, end): the image region of
syncmark_core::layout::EN04. Anything outside (the MBR, the SoftDevice, the storage, the
bootloader) is refused, so a wrong build can never produce a UF2 that writes there. The UF2
bootloader itself also refuses application blocks at or above 0xED000 (0xEA000 on 0.9.x).

Also checks the vector table at `start`: an initial stack pointer inside RAM and a Thumb reset
vector inside the image, the same test the bootloader applies to decide the app is valid.

UF2 format: https://github.com/microsoft/uf2 (512-byte blocks, 256-byte payloads, family ID
0xADA52840 for nRF52840 applications in Adafruit's bootloader). Standard library only.
"""

import argparse
import struct
import sys

UF2_MAGIC_START0 = 0x0A324655
UF2_MAGIC_START1 = 0x9E5D5157
UF2_MAGIC_END = 0x0AB16F30
UF2_FLAG_FAMILY_ID = 0x00002000
FAMILY_NRF52840 = 0xADA52840
PAYLOAD = 256
RAM = (0x2000_0000, 0x2004_0000)


def load_segments(path):
    """(physical address, bytes) of every PT_LOAD segment with file data."""
    with open(path, "rb") as f:
        elf = f.read()
    if elf[:4] != b"\x7fELF" or elf[4] != 1 or elf[5] != 1:
        sys.exit(f"{path}: not a 32-bit little-endian ELF")
    e_phoff, = struct.unpack_from("<I", elf, 0x1C)
    e_phentsize, e_phnum = struct.unpack_from("<HH", elf, 0x2A)
    segments = []
    for i in range(e_phnum):
        p_type, p_offset, _vaddr, p_paddr, p_filesz, _memsz, _flags, _align = struct.unpack_from(
            "<IIIIIIII", elf, e_phoff + i * e_phentsize)
        if p_type == 1 and p_filesz > 0:  # PT_LOAD
            segments.append((p_paddr, elf[p_offset:p_offset + p_filesz]))
    return segments


def symbol(path, name):
    """Value of a symbol from the ELF's .symtab, or None."""
    with open(path, "rb") as f:
        elf = f.read()
    e_shoff, = struct.unpack_from("<I", elf, 0x20)
    e_shentsize, e_shnum = struct.unpack_from("<HH", elf, 0x2E)
    sections = [struct.unpack_from("<IIIIIIIIII", elf, e_shoff + i * e_shentsize) for i in range(e_shnum)]
    for sh in sections:
        if sh[1] != 2:  # SHT_SYMTAB
            continue
        strtab = sections[sh[6]]  # sh_link
        str_off = strtab[4]
        for off in range(sh[4], sh[4] + sh[5], 16):
            st_name, st_value = struct.unpack_from("<II", elf, off)
            end = elf.index(b"\0", str_off + st_name)
            if elf[str_off + st_name:end] == name.encode():
                return st_value
    return None


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("elf")
    ap.add_argument("out")
    ap.add_argument("--start", type=lambda s: int(s, 0), default=0x27000)
    ap.add_argument("--end", type=lambda s: int(s, 0), default=0xBC000)
    ap.add_argument("--family", type=lambda s: int(s, 0), default=FAMILY_NRF52840)
    args = ap.parse_args()

    # memory.x (generated from syncmark_core::layout) puts __storage_start right after the image
    # region: the two must agree, or the layout changed without this script's arguments.
    storage = symbol(args.elf, "__storage_start")
    if storage is not None and storage != args.end:
        sys.exit(f"refusing: the ELF's storage starts at {storage:#x}, but --end is {args.end:#x}")

    image = {}
    for addr, data in load_segments(args.elf):
        if addr < args.start or addr + len(data) > args.end:
            sys.exit(f"refusing: segment {addr:#x}..{addr + len(data):#x} is outside the image "
                     f"region {args.start:#x}..{args.end:#x} (MBR / SoftDevice / storage / bootloader)")
        for i, b in enumerate(data):
            image[addr + i] = b
    if not image:
        sys.exit("no loadable data")

    def word(a):
        return struct.unpack("<I", bytes(image.get(a + i, 0xFF) for i in range(4)))[0]

    sp, reset = word(args.start), word(args.start + 4)
    if not (RAM[0] <= sp <= RAM[1] and sp % 4 == 0):
        sys.exit(f"refusing: initial SP {sp:#x} at {args.start:#x} is not in RAM (vector table not at the image start?)")
    if not (reset & 1 and args.start <= reset < args.end):
        sys.exit(f"refusing: reset vector {reset:#x} is not a Thumb address inside the image")

    # The Adafruit bootloader reads this word to decide whether the app wants single-tap DFU.
    if word(args.start + 0x200) == 0x87EEB07C:
        print("note: the word at image start + 0x200 is the bootloader's single-tap-DFU magic", file=sys.stderr)

    chunks = sorted({a - a % PAYLOAD for a in image})
    blocks = []
    for n, base in enumerate(chunks):
        payload = bytes(image.get(base + i, 0xFF) for i in range(PAYLOAD))
        header = struct.pack("<IIIIIIII", UF2_MAGIC_START0, UF2_MAGIC_START1, UF2_FLAG_FAMILY_ID,
                             base, PAYLOAD, n, len(chunks), args.family)
        block = header + payload + bytes(476 - PAYLOAD) + struct.pack("<I", UF2_MAGIC_END)
        assert len(block) == 512
        blocks.append(block)
    with open(args.out, "wb") as f:
        f.write(b"".join(blocks))
    lo, hi = min(image), max(image) + 1
    print(f"{args.out}: {len(blocks)} blocks, {lo:#x}..{hi:#x} ({hi - lo} bytes), "
          f"family {args.family:#x}, SP {sp:#x}, reset {reset:#x}")


if __name__ == "__main__":
    main()
