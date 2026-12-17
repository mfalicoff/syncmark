//! The ESP-IDF partition table (binary format at flash offset 0x8000), read back at boot by the
//! ESP32-C3 firmware before it touches its storage.
//!
//! The storage address is a compile-time constant ([`crate::layout::X4`]), but the table in flash
//! belongs to whatever was flashed before (stock firmware, CrossPoint, or `espflash` with
//! SyncMark's CSV). [`check_storage`] refuses to let the firmware write unless the storage lies
//! inside one *data* partition and clear of every app partition, so a device with an unexpected
//! table keeps running without persistence instead of erasing someone else's data.
//!
//! Format (ESP-IDF `esp_partition_info_t`): 32-byte entries, `magic` `0x50AA` (bytes `AA 50`),
//! `type` (0 app, 1 data), `subtype`, `offset` u32 LE, `size` u32 LE, `label` 16 bytes
//! NUL-padded, `flags` u32 LE. An `EB EB` entry carries the MD5 of the entries before it; `FF`
//! bytes end the table. At most 0xC00 bytes.

use crate::layout::{FlashLayout, Region};

/// Where the table is in flash.
pub const TABLE_OFFSET: u32 = 0x8000;
/// Longest table ESP-IDF allows (95 entries + MD5).
pub const TABLE_MAX_LEN: usize = 0xC00;
pub const ENTRY_LEN: usize = 32;
const MAGIC: [u8; 2] = [0xAA, 0x50];

pub const TYPE_APP: u8 = 0x00;
pub const TYPE_DATA: u8 = 0x01;
pub const SUBTYPE_OTA_0: u8 = 0x10;
pub const SUBTYPE_OTA_1: u8 = 0x11;
pub const SUBTYPE_OTADATA: u8 = 0x00;
pub const SUBTYPE_NVS: u8 = 0x02;
pub const SUBTYPE_COREDUMP: u8 = 0x03;
pub const SUBTYPE_SPIFFS: u8 = 0x82;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Partition {
    pub kind: u8,
    pub subtype: u8,
    pub offset: u32,
    pub size: u32,
    pub label: [u8; 16],
    pub flags: u32,
}

impl Partition {
    pub fn region(&self) -> Region {
        Region::new(self.offset, self.offset.saturating_add(self.size))
    }

    pub fn is_app(&self) -> bool {
        self.kind == TYPE_APP
    }

    pub fn is_data(&self) -> bool {
        self.kind == TYPE_DATA
    }

    /// The label up to its first NUL (empty if not UTF-8).
    pub fn label(&self) -> &str {
        let len = self.label.iter().position(|&b| b == 0).unwrap_or(self.label.len());
        core::str::from_utf8(&self.label[..len]).unwrap_or("")
    }

    pub fn decode(entry: &[u8]) -> Option<Self> {
        if entry.len() < ENTRY_LEN || entry[..2] != MAGIC {
            return None;
        }
        let u32_at = |i: usize| u32::from_le_bytes([entry[i], entry[i + 1], entry[i + 2], entry[i + 3]]);
        let mut label = [0u8; 16];
        label.copy_from_slice(&entry[12..28]);
        Some(Self { kind: entry[2], subtype: entry[3], offset: u32_at(4), size: u32_at(8), label, flags: u32_at(28) })
    }

    pub fn encode(&self) -> [u8; ENTRY_LEN] {
        let mut e = [0u8; ENTRY_LEN];
        e[..2].copy_from_slice(&MAGIC);
        e[2] = self.kind;
        e[3] = self.subtype;
        e[4..8].copy_from_slice(&self.offset.to_le_bytes());
        e[8..12].copy_from_slice(&self.size.to_le_bytes());
        e[12..28].copy_from_slice(&self.label);
        e[28..32].copy_from_slice(&self.flags.to_le_bytes());
        e
    }
}

/// The partitions in `table`, in order, up to the MD5 entry or the end marker.
pub fn entries(table: &[u8]) -> impl Iterator<Item = Partition> + '_ {
    table[..table.len().min(TABLE_MAX_LEN)].as_chunks::<ENTRY_LEN>().0.iter().map_while(|e| Partition::decode(e))
}

/// May the firmware use `layout`'s storage on a flash holding this partition table?
///
/// Yes only if: the table has entries, all inside the flash; the image's slot (`layout.app`) is
/// an app partition; the storage lies entirely inside one data partition; and the storage does
/// not overlap any other partition. `Err` names the broken rule.
pub fn check_storage(table: &[u8], layout: &FlashLayout) -> Result<(), &'static str> {
    let storage = layout.storage();
    let mut count = 0;
    let mut app_found = false;
    let mut container = false;
    for p in entries(table) {
        count += 1;
        let r = p.region();
        if r.is_empty() || r.end > layout.flash_size {
            return Err("partition table: a partition is empty or beyond the end of flash");
        }
        if p.is_app() && r.start == layout.app.start && r.end >= layout.app.end {
            app_found = true;
        }
        let inside = r.start <= storage.start && storage.end <= r.end;
        if inside && p.is_data() {
            if container {
                return Err("partition table: overlapping data partitions around the storage");
            }
            container = true;
        } else if r.overlaps(&storage) {
            return Err("partition table: the storage overlaps an app or another partition");
        }
    }
    if count == 0 {
        return Err("partition table: none found at 0x8000");
    }
    if !app_found {
        return Err("partition table: no app partition where SyncMark's image goes");
    }
    if !container {
        return Err("partition table: the storage is not inside a data partition");
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    extern crate std;
    use std::string::String;
    use std::vec::Vec;

    use super::*;
    use crate::layout::{self, X4};

    /// The CSV that `espflash` writes (and that firmware-esp documents), parsed the way
    /// ESP-IDF's `gen_esp32part.py` reads it (hex offsets and sizes only, as used here).
    const X4_CSV: &str = include_str!("../../../firmware-esp/partitions-x4.csv");

    fn parse_num(s: &str) -> u32 {
        let s = s.trim();
        if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            u32::from_str_radix(hex, 16).unwrap()
        } else if let Some(k) = s.strip_suffix('K') {
            k.parse::<u32>().unwrap() * 1024
        } else if let Some(m) = s.strip_suffix('M') {
            m.parse::<u32>().unwrap() * 1024 * 1024
        } else {
            s.parse().unwrap()
        }
    }

    pub(crate) fn table_from_csv(csv: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for line in csv.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split(',').map(str::trim).collect();
            let kind = match f[1] {
                "app" => TYPE_APP,
                "data" => TYPE_DATA,
                other => panic!("type {other}"),
            };
            let subtype = match f[2] {
                "factory" => 0x00,
                "ota_0" => SUBTYPE_OTA_0,
                "ota_1" => SUBTYPE_OTA_1,
                "ota" => SUBTYPE_OTADATA,
                "phy" => 0x01,
                "nvs" => SUBTYPE_NVS,
                "coredump" => SUBTYPE_COREDUMP,
                "spiffs" => SUBTYPE_SPIFFS,
                other => panic!("subtype {other}"),
            };
            let mut label = [0u8; 16];
            label[..f[0].len()].copy_from_slice(f[0].as_bytes());
            let p = Partition { kind, subtype, offset: parse_num(f[3]), size: parse_num(f[4]), label, flags: 0 };
            out.extend_from_slice(&p.encode());
        }
        // MD5 entry (contents not checked here), then erased flash.
        out.extend_from_slice(&[0xEB, 0xEB]);
        out.resize(TABLE_MAX_LEN, 0xFF);
        out
    }

    #[test]
    fn x4_csv_is_the_stock_crosspoint_table() {
        let table = table_from_csv(X4_CSV);
        let parts: Vec<(String, u8, u8, u32, u32)> =
            entries(&table).map(|p| (String::from(p.label()), p.kind, p.subtype, p.offset, p.size)).collect();
        // CrossPoint's partitions.csv, the same table its web flasher uses to recognise an X4.
        assert_eq!(
            parts,
            [
                ("nvs".into(), TYPE_DATA, SUBTYPE_NVS, 0x9000, 0x5000),
                ("otadata".into(), TYPE_DATA, SUBTYPE_OTADATA, 0xE000, 0x2000),
                ("app0".into(), TYPE_APP, SUBTYPE_OTA_0, 0x10000, 0x640000),
                ("app1".into(), TYPE_APP, SUBTYPE_OTA_1, 0x650000, 0x640000),
                ("spiffs".into(), TYPE_DATA, SUBTYPE_SPIFFS, 0xC90000, 0x360000),
                ("coredump".into(), TYPE_DATA, SUBTYPE_COREDUMP, 0xFF0000, 0x10000),
            ]
        );
    }

    #[test]
    fn x4_layout_matches_the_csv() {
        let table = table_from_csv(X4_CSV);
        assert_eq!(check_storage(&table, &X4), Ok(()));
        let app0 = entries(&table).find(|p| p.label() == "app0").unwrap();
        let app1 = entries(&table).find(|p| p.label() == "app1").unwrap();
        let spiffs = entries(&table).find(|p| p.label() == "spiffs").unwrap();
        assert_eq!(app0.region(), layout::X4_APP0);
        assert_eq!(app1.region(), layout::X4_APP1);
        assert_eq!(spiffs.region(), layout::X4_SPIFFS);
        // Every partition except spiffs is one of the layout's reserved regions.
        for p in entries(&table).filter(|p| p.label() != "spiffs" && p.label() != "app0") {
            assert!(X4.reserved.iter().any(|r| r.region == p.region()), "{} not reserved", p.label());
        }
    }

    /// `espflash partition-table --to-binary` (espflash 4.7.0) of firmware-esp/partitions-x4.csv:
    /// exactly what `espflash flash --partition-table partitions-x4.csv` writes at 0x8000.
    const X4_BIN: &[u8] = include_bytes!("../testdata/x4-partitions.bin");

    #[test]
    fn reads_espflash_binary_table() {
        assert_eq!(check_storage(X4_BIN, &X4), Ok(()));
        let ours = table_from_csv(X4_CSV);
        assert_eq!(&X4_BIN[..6 * ENTRY_LEN], &ours[..6 * ENTRY_LEN], "same entries, byte for byte");
        assert_eq!(&X4_BIN[6 * ENTRY_LEN..6 * ENTRY_LEN + 2], &[0xEB, 0xEB], "then the MD5 entry");
        assert_eq!(entries(X4_BIN).count(), 6);
    }

    #[test]
    fn encode_decode_round_trip() {
        let mut label = [0u8; 16];
        label[..4].copy_from_slice(b"test");
        let p = Partition { kind: TYPE_DATA, subtype: SUBTYPE_SPIFFS, offset: 0x1234_5000, size: 0x1000, label, flags: 1 };
        assert_eq!(Partition::decode(&p.encode()), Some(p));
        assert_eq!(p.label(), "test");
        assert_eq!(Partition::decode(&[0xFF; 32]), None);
    }

    #[test]
    fn refuses_unexpected_tables() {
        // Erased flash: no table.
        assert!(check_storage(&[0xFF; TABLE_MAX_LEN], &X4).unwrap_err().contains("none found"));

        // A typical espflash default table: one big factory app over the storage address.
        let default = table_from_csv("nvs,data,nvs,0x9000,0x6000\nphy_init,data,phy,0xf000,0x1000\nfactory,app,factory,0x10000,0xFF0000\n");
        assert!(check_storage(&default, &X4).is_err());

        // Storage in an app slot.
        let csv = X4_CSV.replace("spiffs,   data, spiffs,  0xc90000,0x360000", "app2, app, ota_1, 0xc90000,0x360000");
        assert_ne!(csv, X4_CSV, "the CSV line the test edits");
        assert!(check_storage(&table_from_csv(&csv), &X4).is_err());

        // No app partition at 0x10000.
        let csv = X4_CSV.replace("app0,     app,  ota_0,   0x10000, 0x640000", "app0, data, nvs, 0x10000, 0x640000");
        assert_ne!(csv, X4_CSV);
        assert!(check_storage(&table_from_csv(&csv), &X4).unwrap_err().contains("no app"));

        // Storage straddling the end of a data partition.
        let csv = X4_CSV.replace("spiffs,   data, spiffs,  0xc90000,0x360000", "spiffs, data, spiffs, 0xc90000, 0x10000");
        assert!(check_storage(&table_from_csv(&csv), &X4).is_err());
    }
}
