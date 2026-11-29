//! The file name of a source's session database and lock.

use culla_core::volume::SourceKey;

/// The `<key>` of `<key>.sqlite` and `<key>.lock`: 32 lowercase hex digits from the serial and
/// the folded path (ADR 0008). Never the drive letter, so a card under another letter finds its
/// session (US-09).
///
/// Provisional (proposed, SPEC §10): file-engine §2.2 names the first 16 bytes of
/// `blake3(serial ‖ rel_key)`; BLAKE3 is not a dependency yet (it comes with the hashing of the
/// copy steps), so this is FNV-1a 128 over a version tag, the serial (little endian) and the
/// folded path, which has the same length. A collision cannot mix two sources: the database
/// stores its source and [`super::SessionDb::open_at`] refuses another one
/// ([`super::DbError::OtherSource`]). To switch to BLAKE3 before the first release, when no
/// database exists yet.
pub fn file_key(key: &SourceKey) -> String {
    const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    let mut bytes = b"culla-session-v1\0".to_vec();
    bytes.extend_from_slice(&key.serial.to_le_bytes());
    bytes.extend_from_slice(key.rel_key.as_bytes());
    let mut h = OFFSET;
    for b in bytes {
        h ^= u128::from(b);
        h = h.wrapping_mul(PRIME);
    }
    format!("{h:032x}")
}
