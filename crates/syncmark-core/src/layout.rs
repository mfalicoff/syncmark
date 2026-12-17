//! Where the firmware and its saved state sit in flash, per board, and the checks that keep the
//! saved state away from everything else.
//!
//! The nRF firmware's `build.rs` writes the linker's `memory.x` from these constants (so the
//! image can never grow into the storage) and fails the build if [`FlashLayout::check`] does; the
//! firmwares also assert it at compile time. The storage itself is driven by `persist` and
//! `sequential-storage`: a page-event queue followed by a small map (header and bond).
//!
//! - **nRF52840 DK** ([`DK`]): no bootloader, the SoftDevice Controller is linked into the
//!   application, which starts at 0; the storage takes the top 144 KiB.
//! - **Seeed XIAO ePaper Display Board EN04** ([`EN04`]): the XIAO nRF52840 Plus ships with
//!   Seeed's build of the Adafruit nRF52 UF2 bootloader (0.6.2) plus Nordic's MBR and S140 7.3.0
//!   SoftDevice. The top of flash is the bootloader's and erasing it bricks a board that has no
//!   debug connector, so the storage sits well below it; see [`EN04`] for the evidence.
//! - **Xteink X4** ([`X4`], ESP32-C3 with 16 MiB of SPI flash): ESP-IDF's partition scheme, kept
//!   identical to the stock / CrossPoint table; the storage sits at the start of the `spiffs`
//!   data partition. The firmware also checks the partition table it finds in flash at boot
//!   ([`crate::esp_partition`]).

/// Flash erase unit: an nRF52840 page, and an ESP32-C3 SPI flash sector.
pub const PAGE: u32 = 4096;
/// nRF52840 internal flash size.
pub const FLASH_SIZE: u32 = 1024 * 1024;

/// A half-open address range `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub start: u32,
    pub end: u32,
}

impl Region {
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    pub const fn len(&self) -> u32 {
        self.end - self.start
    }

    pub const fn is_empty(&self) -> bool {
        self.end <= self.start
    }

    pub const fn overlaps(&self, other: &Region) -> bool {
        self.start < other.end && other.start < self.end
    }

    const fn page_aligned(&self) -> bool {
        self.start.is_multiple_of(PAGE) && self.end.is_multiple_of(PAGE)
    }
}

/// Something the firmware must never write or erase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reserved {
    pub what: &'static str,
    pub region: Region,
}

const fn reserved(what: &'static str, start: u32, end: u32) -> Reserved {
    Reserved { what, region: Region::new(start, end) }
}

/// One board's flash map.
#[derive(Clone, Copy, Debug)]
pub struct FlashLayout {
    /// Size of the flash this layout is for.
    pub flash_size: u32,
    /// Where the firmware image lives. nRF: linked there (vector table at `app.start`), the
    /// linker refuses an image larger than this. ESP32-C3: the app partition the image is
    /// written to.
    pub app: Region,
    /// The page-event queue (`sequential-storage` queue).
    pub queue: Region,
    /// The header + bond map (`sequential-storage` map), right after the queue.
    pub map: Region,
    /// Flash owned by something else (bootloader, its settings, ...).
    pub reserved: &'static [Reserved],
}

impl FlashLayout {
    /// The whole storage area (queue then map).
    pub const fn storage(&self) -> Region {
        Region::new(self.queue.start, self.map.end)
    }

    /// Every rule the layout must follow; `Err` names the broken one. Used by the firmware's
    /// build script (build fails) and as a compile-time assertion in the firmware.
    pub const fn check(&self) -> Result<(), &'static str> {
        let storage = self.storage();
        if !self.app.page_aligned() || !self.queue.page_aligned() || !self.map.page_aligned() {
            return Err("flash layout: regions must be page aligned");
        }
        if self.app.is_empty() || self.queue.is_empty() || self.map.is_empty() {
            return Err("flash layout: empty region");
        }
        if self.queue.end != self.map.start {
            return Err("flash layout: the map must follow the queue");
        }
        // sequential-storage needs at least two pages per partition.
        if self.queue.len() < 2 * PAGE || self.map.len() < 2 * PAGE {
            return Err("flash layout: queue and map need at least two pages each");
        }
        if storage.end > self.flash_size || self.app.end > self.flash_size {
            return Err("flash layout: beyond the end of flash");
        }
        if self.app.overlaps(&storage) {
            return Err("flash layout: the application overlaps the storage");
        }
        let mut i = 0;
        while i < self.reserved.len() {
            let r = &self.reserved[i].region;
            if r.overlaps(&storage) {
                return Err("flash layout: the storage overlaps a reserved region (bootloader, SoftDevice, ...)");
            }
            if r.overlaps(&self.app) {
                return Err("flash layout: the application overlaps a reserved region (bootloader, SoftDevice, ...)");
            }
            i += 1;
        }
        Ok(())
    }
}

/// Queue and map sizes, the same on every board (32 + 4 pages).
pub const QUEUE_SIZE: u32 = 128 * 1024;
pub const MAP_SIZE: u32 = 16 * 1024;

const fn storage_at(start: u32) -> (Region, Region) {
    (Region::new(start, start + QUEUE_SIZE), Region::new(start + QUEUE_SIZE, start + QUEUE_SIZE + MAP_SIZE))
}

const DK_STORAGE: (Region, Region) = storage_at(FLASH_SIZE - QUEUE_SIZE - MAP_SIZE);

/// nRF52840 DK: the image from 0 (no MBR, no bootloader), the storage at the top of flash
/// (0xDC000..0x100000). Unchanged since the first DK firmware, so a DK keeps its saved state.
pub const DK: FlashLayout =
    FlashLayout { flash_size: FLASH_SIZE, app: Region::new(0, DK_STORAGE.0.start), queue: DK_STORAGE.0, map: DK_STORAGE.1, reserved: &[] };

/// Start of the Adafruit/Seeed UF2 bootloader (also in UICR.NRFFW[0] = 0x10001014).
pub const EN04_BOOTLOADER_START: u32 = 0xF4000;
/// First application address behind the MBR + S140 7.3.0 (the SoftDevice's info struct
/// reports a size of 0x27000; the bootloader jumps to `SD_SIZE_GET(MBR_SIZE)`).
pub const EN04_APP_START: u32 = 0x27000;
/// Lowest address a UF2 *bootloader* update stages the new bootloader at
/// (`USER_FLASH_END - DFU_BL_IMAGE_MAX_SIZE`: 0xE0000 with bootloader 0.9.x, which reserves 40 KiB
/// of app data; 0xE3000 with 0.6.2, which reserves 28 KiB).
pub const EN04_BOOTLOADER_STAGING: u32 = 0xE0000;

const EN04_STORAGE: (Region, Region) = storage_at(EN04_BOOTLOADER_STAGING - QUEUE_SIZE - MAP_SIZE);

/// Seeed XIAO ePaper Display Board EN04 (XIAO nRF52840 Plus) with its factory UF2 bootloader.
///
/// Read from Seeed's factory image `Seeed_XIAO_nRF52840_Plus_bootloader-0.6.2_s140_7.3.0.hex`
/// and the Adafruit_nRF52_Bootloader sources (linker/nrf52840.ld, dfu_types.h, uf2cfg.h):
///
/// | Range | What |
/// |---|---|
/// | 0x00000..0x01000 | Nordic MBR (0xB00 used) |
/// | 0x01000..0x27000 | SoftDevice S140 7.3.0 (FWID 0x0123), present but never enabled by this firmware |
/// | 0x27000..0xBC000 | **this firmware** (596 KiB) |
/// | 0xBC000..0xE0000 | **storage**: queue 0xBC000..0xDC000, map 0xDC000..0xE0000 |
/// | 0xE0000..0xED000 | where a UF2 *bootloader update* stages the new bootloader (both versions) |
/// | 0xEA000..0xF4000 | the bootloader's "app data" reserve (0xED000.. on 0.6.2); UF2 refuses app blocks here |
/// | 0xF4000..0xFE000 | the bootloader (code to 0xFC05C, config page at 0xFD800) |
/// | 0xFE000..0xFF000 | MBR parameter page (UICR.NRFFW[1] = 0x10001018) |
/// | 0xFF000..0x100000 | bootloader settings (bank 0 valid flag, size, CRC) |
///
/// The storage ends at 0xE0000 rather than at the bootloader: everything from 0xE0000 up
/// belongs to the bootloader in one way or another, and a 80 KiB gap means an off-by-one
/// erase in our code cannot reach it.
pub const EN04: FlashLayout = FlashLayout {
    flash_size: FLASH_SIZE,
    app: Region::new(EN04_APP_START, EN04_STORAGE.0.start),
    queue: EN04_STORAGE.0,
    map: EN04_STORAGE.1,
    reserved: &[
        reserved("MBR", 0x0000_0000, 0x0000_1000),
        reserved("SoftDevice S140 7.3.0", 0x0000_1000, EN04_APP_START),
        reserved("UF2 bootloader-update staging area", EN04_BOOTLOADER_STAGING, 0x000E_D000),
        reserved("bootloader app-data reserve", 0x000E_A000, EN04_BOOTLOADER_START),
        reserved("UF2 bootloader", EN04_BOOTLOADER_START, 0x000F_E000),
        reserved("MBR parameter page", 0x000F_E000, 0x000F_F000),
        reserved("bootloader settings", 0x000F_F000, FLASH_SIZE),
    ],
};

/// The Xteink X4's SPI flash (W25Q128, 16 MiB).
pub const X4_FLASH_SIZE: u32 = 16 * 1024 * 1024;
/// ESP-IDF's fixed places on the ESP32-C3: second-stage bootloader at 0, partition table at
/// 0x8000 (one sector).
pub const ESP_BOOTLOADER: Region = Region::new(0x0000, 0x8000);
pub const ESP_PARTITION_TABLE: Region = Region::new(0x8000, 0x9000);
/// `app0` (ota_0): where SyncMark is written, like CrossPoint (`write_flash 0x10000`).
pub const X4_APP0: Region = Region::new(0x1_0000, 0x65_0000);
/// `app1` (ota_1): the stock / CrossPoint OTA slot; never touched.
pub const X4_APP1: Region = Region::new(0x65_0000, 0xC9_0000);
/// `spiffs`: the stock firmware's data partition. SyncMark's storage takes its first 144 KiB.
pub const X4_SPIFFS: Region = Region::new(0xC9_0000, 0xFF_0000);

const X4_STORAGE: (Region, Region) = storage_at(X4_SPIFFS.start);

/// Xteink X4 (ESP32-C3, 16 MiB flash), with the partition table the stock firmware and
/// CrossPoint use, unchanged (CrossPoint's `partitions.csv`; its web flasher recognises an X4
/// by this table, so keeping it lets the owner go back to CrossPoint the usual way):
///
/// | Range | Partition | What |
/// |---|---|---|
/// | 0x000000..0x008000 | | ESP-IDF second-stage bootloader |
/// | 0x008000..0x009000 | | partition table |
/// | 0x009000..0x00E000 | `nvs` | key-value store (stock firmware; not used) |
/// | 0x00E000..0x010000 | `otadata` | which OTA slot boots; **erased when flashing**, so `app0` boots |
/// | 0x010000..0x650000 | `app0` (ota_0) | **SyncMark** (6.25 MiB slot) |
/// | 0x650000..0xC90000 | `app1` (ota_1) | stock / CrossPoint OTA slot, left alone |
/// | 0xC90000..0xCB0000 | `spiffs` | **storage: event queue** (128 KiB) |
/// | 0xCB0000..0xCB4000 | `spiffs` | **storage: header / bond map** (16 KiB) |
/// | 0xCB4000..0xFF0000 | `spiffs` | rest of the data partition, unused |
/// | 0xFF0000..0x1000000 | `coredump` | left alone |
///
/// The storage is inside a data partition, so neither the bootloader nor an OTA update ever
/// writes there, and SyncMark never writes anything else.
pub const X4: FlashLayout = FlashLayout {
    flash_size: X4_FLASH_SIZE,
    app: X4_APP0,
    queue: X4_STORAGE.0,
    map: X4_STORAGE.1,
    reserved: &[
        reserved("ESP-IDF bootloader", ESP_BOOTLOADER.start, ESP_BOOTLOADER.end),
        reserved("partition table", ESP_PARTITION_TABLE.start, ESP_PARTITION_TABLE.end),
        reserved("nvs", 0x9000, 0xE000),
        reserved("otadata", 0xE000, 0x1_0000),
        reserved("app1 (ota_1)", X4_APP1.start, X4_APP1.end),
        reserved("coredump", 0xFF_0000, X4_FLASH_SIZE),
    ],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_boards_pass_their_checks() {
        assert_eq!(DK.check(), Ok(()));
        assert_eq!(EN04.check(), Ok(()));
        assert_eq!(X4.check(), Ok(()));
    }

    #[test]
    fn x4_layout() {
        assert_eq!(X4.queue, Region::new(0xC9_0000, 0xCB_0000));
        assert_eq!(X4.map, Region::new(0xCB_0000, 0xCB_4000));
        assert_eq!(X4.queue.len(), DK.queue.len());
        assert_eq!(X4.map.len(), DK.map.len());
        // Inside spiffs, clear of both app slots.
        assert!(X4_SPIFFS.start <= X4.storage().start && X4.storage().end <= X4_SPIFFS.end);
        assert!(!X4.storage().overlaps(&X4_APP0) && !X4.storage().overlaps(&X4_APP1));
        // The nRF layouts' sizes do not apply: the DK storage address is inside app0 on the X4.
        let wrong = FlashLayout { queue: DK.queue, map: DK.map, ..X4 };
        assert!(wrong.check().is_err());
        let beyond = FlashLayout { flash_size: FLASH_SIZE, ..X4 };
        assert!(beyond.check().unwrap_err().contains("beyond"));
    }

    #[test]
    fn dk_layout_is_unchanged() {
        // The first DK firmware put the queue at 0xDC000 and the map at 0xFC000.
        assert_eq!(DK.app, Region::new(0, 0xDC000));
        assert_eq!(DK.queue, Region::new(0xDC000, 0xFC000));
        assert_eq!(DK.map, Region::new(0xFC000, 0x100000));
    }

    #[test]
    fn en04_layout() {
        assert_eq!(EN04.app, Region::new(0x27000, 0xBC000));
        assert_eq!(EN04.queue, Region::new(0xBC000, 0xDC000));
        assert_eq!(EN04.map, Region::new(0xDC000, 0xE0000));
        // Same capacity as on the DK.
        assert_eq!(EN04.queue.len(), DK.queue.len());
        assert_eq!(EN04.map.len(), DK.map.len());
        // Strictly between the end of the application and the bootloader.
        assert!(EN04.app.end <= EN04.storage().start);
        assert!(EN04.storage().end <= EN04_BOOTLOADER_START);
    }

    #[test]
    fn the_dk_layout_would_erase_the_en04_bootloader() {
        // The reason EN04 has its own layout: the DK's top-of-flash storage on the EN04.
        let wrong = FlashLayout { flash_size: FLASH_SIZE, app: EN04.app, queue: DK.queue, map: DK.map, reserved: EN04.reserved };
        assert!(wrong.check().unwrap_err().contains("reserved"));
    }

    #[test]
    fn rejects_overlaps_and_misalignment() {
        let mut l = EN04;
        l.app = Region::new(0x27000, 0xBD000);
        assert!(l.check().unwrap_err().contains("overlaps the storage"));

        let mut l = EN04;
        l.app = Region::new(0x26000, 0xBC000);
        assert!(l.check().unwrap_err().contains("reserved"));

        let mut l = EN04;
        l.queue = Region::new(0xBC000, 0xDC800);
        assert!(l.check().unwrap_err().contains("aligned"));

        let mut l = EN04;
        l.map = Region::new(0xDD000, 0xE1000);
        assert!(l.check().is_err());
    }
}
