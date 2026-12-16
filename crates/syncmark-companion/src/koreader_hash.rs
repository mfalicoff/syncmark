//! KOReader's document id: the "partial MD5" kosync and BookOrbit use to identify a book file.
//!
//! KOReader hashes 1 KiB samples at `1024 << 2i` for i = -1..=10, stopping at the first offset
//! past the end of the file. For i = -1 its 32-bit shift by -2 wraps to 0, so the samples are at
//! 0, 1 KiB, 4 KiB, 16 KiB, ... 1 GiB. Matches KOReader's `util.partialMD5` and BookOrbit.

use std::io::{self, Read, Seek, SeekFrom};

const OFFSETS: [u64; 12] = {
    let mut offsets = [0u64; 12];
    let mut i = 1;
    while i < 12 {
        offsets[i] = 1024 << (2 * (i - 1));
        i += 1;
    }
    offsets
};

pub fn partial_md5<R: Read + Seek>(mut file: R) -> io::Result<String> {
    let size = file.seek(SeekFrom::End(0))?;
    let mut context = md5::Context::new();
    let mut buf = [0u8; 1024];
    for offset in OFFSETS {
        if offset >= size {
            break;
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut filled = 0;
        while filled < buf.len() {
            match file.read(&mut buf[filled..])? {
                0 => break,
                n => filled += n,
            }
        }
        context.consume(&buf[..filled]);
    }
    Ok(format!("{:x}", context.compute()))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn hash(bytes: &[u8]) -> String {
        partial_md5(Cursor::new(bytes)).unwrap()
    }

    #[test]
    fn offsets_match_koreader() {
        assert_eq!(&OFFSETS[..4], &[0, 1024, 4096, 16384]);
        assert_eq!(OFFSETS[11], 1 << 30);
    }

    #[test]
    fn samples_only_the_windows() {
        let base = vec![0u8; 20_000];
        let changed = |at: usize| {
            let mut b = base.clone();
            b[at] = 1;
            hash(&b) != hash(&base)
        };
        assert!(changed(0) && changed(1023), "first window [0, 1024)");
        assert!(changed(1024) && changed(2047), "second window [1024, 2048)");
        assert!(!changed(3000), "gap before 4096");
        assert!(changed(4096) && !changed(5200) && changed(16_384));
    }

    #[test]
    fn short_files_hash_what_exists() {
        assert_eq!(hash(&[]), format!("{:x}", md5::compute([])));
        let small = [9u8; 300];
        assert_eq!(hash(&small), format!("{:x}", md5::compute(small)));
        let mid = [7u8; 1500];
        let mut expected = md5::Context::new();
        expected.consume(&mid[..1024]);
        expected.consume(&mid[1024..]);
        assert_eq!(hash(&mid), format!("{:x}", expected.compute()));
    }
}
