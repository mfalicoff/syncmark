//! Where the firmware and its saved state sit in the nRF52840's 1 MiB of internal flash, per
//! board, and the checks that keep the saved state away from everything else.
//!
//! The firmware's `build.rs` writes the linker's `memory.x` from these constants (so the image
//! can never grow into the storage) and fails the build if [`FlashLayout::check`] does; the
//! firmware also asserts it at compile time. The storage itself is driven by `persist` and
//! `sequential-storage`: a page-event queue followed by a small map (header and bond).
//!
//! - **nRF52840 DK** ([`DK`]): no bootloader, the SoftDevice Controller is linked into the
//!   application, which starts at 0; the storage takes the top 144 KiB.
//! - **Seeed XIAO ePaper Display Board EN04** ([`EN04`]): the XIAO nRF52840 Plus ships with
//!   Seeed's build of the Adafruit nRF52 UF2 bootloader (0.6.2) plus Nordic's MBR and S140 7.3.0
//!   SoftDevice. The top of flash is the bootloader's and erasing it bricks a board that has no
//!   debug connector, so the storage sits well below it; see [`EN04`] for the evidence.

/// nRF52840 flash page (erase unit).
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
    /// Where the firmware image is linked (vector table at `app.start`); the linker refuses an
    /// image larger than this.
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
        if storage.end > FLASH_SIZE || self.app.end > FLASH_SIZE {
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
pub const DK: FlashLayout = FlashLayout {
    app: Region::new(0, DK_STORAGE.0.start),
    queue: DK_STORAGE.0,
    map: DK_STORAGE.1,
    reserved: &[],
};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_boards_pass_their_checks() {
        assert_eq!(DK.check(), Ok(()));
        assert_eq!(EN04.check(), Ok(()));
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
        let wrong = FlashLayout { app: EN04.app, queue: DK.queue, map: DK.map, reserved: EN04.reserved };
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
