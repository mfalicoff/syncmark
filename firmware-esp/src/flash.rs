//! The SPI flash as the shared storage code (`storage.rs`) sees it: esp-storage's
//! `FlashStorage`, fenced so that SyncMark can write **only** inside its own storage region
//! (`board::LAYOUT.storage()`, 0xC90000..0xCB4000 in the `spiffs` partition), and only if the
//! partition table found in flash agrees (`syncmark_core::esp_partition::check_storage`).
//!
//! Anything else (an erase or write outside the region, or any write when the table did not
//! check out) fails with an error; with the fence closed, reads return erased flash, so the
//! bookmark starts fresh and runs without persistence instead of touching someone else's data.

use embedded_storage::nor_flash::{ErrorType, MultiwriteNorFlash, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash};
use esp_storage::FlashStorage;
use syncmark_core::esp_partition::{self, TABLE_MAX_LEN, TABLE_OFFSET};
use syncmark_core::layout::Region;

use crate::board;

#[derive(Debug)]
pub enum Error {
    Flash,
    /// Outside the storage region, or the fence is closed.
    Fenced,
}

impl NorFlashError for Error {
    fn kind(&self) -> NorFlashErrorKind {
        match self {
            Error::Flash => NorFlashErrorKind::Other,
            Error::Fenced => NorFlashErrorKind::OutOfBounds,
        }
    }
}

pub struct FencedFlash {
    inner: FlashStorage<'static>,
    region: Region,
    open: bool,
}

impl FencedFlash {
    /// Reads the partition table and opens the fence only if it checks out. Returns the reason
    /// it stays closed otherwise.
    pub fn new(mut inner: FlashStorage<'static>) -> (Self, Result<(), &'static str>) {
        let mut table = [0u8; TABLE_MAX_LEN];
        let check = match ReadNorFlash::read(&mut inner, TABLE_OFFSET, &mut table) {
            Ok(()) => esp_partition::check_storage(&table, &board::LAYOUT),
            Err(_) => Err("partition table: unreadable"),
        };
        let capacity = inner.capacity() as u32;
        let check = match check {
            Ok(()) if capacity < board::LAYOUT.flash_size => Err("flash smaller than the layout expects (16 MiB)"),
            other => other,
        };
        (Self { inner, region: board::LAYOUT.storage(), open: check.is_ok() }, check)
    }

    fn allowed(&self, from: u32, to: u32) -> Result<(), Error> {
        if self.open && self.region.start <= from && from <= to && to <= self.region.end {
            Ok(())
        } else {
            Err(Error::Fenced)
        }
    }
}

impl ErrorType for FencedFlash {
    type Error = Error;
}

impl ReadNorFlash for FencedFlash {
    const READ_SIZE: usize = <FlashStorage<'static> as ReadNorFlash>::READ_SIZE;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Error> {
        if !self.open {
            bytes.fill(0xFF);
            return Ok(());
        }
        self.inner.read(offset, bytes).map_err(|_| Error::Flash)
    }

    fn capacity(&self) -> usize {
        self.inner.capacity()
    }
}

impl NorFlash for FencedFlash {
    const WRITE_SIZE: usize = <FlashStorage<'static> as NorFlash>::WRITE_SIZE;
    const ERASE_SIZE: usize = <FlashStorage<'static> as NorFlash>::ERASE_SIZE;

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error> {
        self.allowed(offset, offset.saturating_add(bytes.len() as u32))?;
        self.inner.write(offset, bytes).map_err(|_| Error::Flash)
    }

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Error> {
        self.allowed(from, to)?;
        self.inner.erase(from, to).map_err(|_| Error::Flash)
    }
}

/// NOR flash: bits only go from 1 to 0 between erases, as sequential-storage expects.
impl MultiwriteNorFlash for FencedFlash {}
