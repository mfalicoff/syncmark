/* nRF52840: 1 MiB flash, 256 KiB RAM. The SoftDevice Controller and MPSL are linked into the
 * application (no separate SoftDevice image), so the application starts at 0.
 *
 * The top 144 KiB of flash hold the saved bookmark (see src/storage.rs):
 *   0xDC000..0xFC000  128 KiB  page-event queue (32 pages)
 *   0xFC000..0x100000  16 KiB  header map (4 pages)
 */
MEMORY
{
  FLASH   : ORIGIN = 0x00000000, LENGTH = 880K
  STORAGE : ORIGIN = 0x000DC000, LENGTH = 144K
  RAM     : ORIGIN = 0x20000000, LENGTH = 256K
}

__storage_start = ORIGIN(STORAGE);
__storage_end = ORIGIN(STORAGE) + LENGTH(STORAGE);
