// SBTA V2 — Transactional fail-closed CRC32C slab persistence with shadow decode,
// atomic .tmp -> .prev -> primary swap, bounded reads, and lossless V1 JSON migration.

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fmt;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const SLAB_MAGIC: [u8; 8] = *b"ARASCFI2";
pub const FORMAT_VERSION: u32 = 2;
/// Hard ceiling (64 MiB) preventing corrupt headers from triggering unbounded allocations.
pub const MAX_SLAB_BYTES: usize = 64 * 1024 * 1024;
const HEADER_LEN: usize = 8 + 4 + 8 + 4; // magic(8) + version(4) + payload_len(8) + crc32c(4) = 24

/// Pure-Rust Castagnoli CRC32C (polynomial 0x1EDC6F41, reflected 0x82F63B78).
const CRC32C_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0x82F6_3B78;
            } else {
                crc >>= 1;
            }
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

#[inline]
pub fn crc32c_update(mut crc: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        let idx = ((crc ^ (b as u32)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32C_TABLE[idx];
    }
    crc
}

#[inline]
pub fn crc32c(bytes: &[u8]) -> u32 {
    !crc32c_update(0xFFFF_FFFF, bytes)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PersistError {
    Io(String),
    CorruptHeader(String),
    PayloadTooLarge(u64),
    UnsupportedVersion(u32),
    ChecksumMismatch { expected: u32, actual: u32 },
    Encode(String),
    Decode(String),
    ShadowVerifyFailed(String),
    FailClosedBothCorrupt { primary: String, backup: String },
}

impl fmt::Display for PersistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PersistError::Io(m) => write!(f, "persist_io: {m}"),
            PersistError::CorruptHeader(m) => write!(f, "persist_corrupt_header: {m}"),
            PersistError::PayloadTooLarge(n) => write!(f, "persist_payload_too_large: {n} bytes"),
            PersistError::UnsupportedVersion(v) => write!(f, "persist_unsupported_version: v{v}"),
            PersistError::ChecksumMismatch { expected, actual } => write!(
                f,
                "persist_crc32c_mismatch: expected={expected:08x} actual={actual:08x}"
            ),
            PersistError::Encode(m) => write!(f, "persist_encode: {m}"),
            PersistError::Decode(m) => write!(f, "persist_decode: {m}"),
            PersistError::ShadowVerifyFailed(m) => write!(f, "persist_shadow_verify: {m}"),
            PersistError::FailClosedBothCorrupt { primary, backup } => write!(
                f,
                "persist_fail_closed: primary=({primary}) backup=({backup})"
            ),
        }
    }
}

impl std::error::Error for PersistError {}

#[derive(Clone, Debug, PartialEq)]
pub struct LoadReport<T> {
    pub state: T,
    pub format_version: u32,
    pub used_state_bytes: usize,
    pub crc32c: u32,
    pub recovered_from_prev: bool,
}

/// Frames `payload` into a versioned `ARASCFI2` binary slab with `CRC32C` over
/// `(magic || format_version || payload_len || payload)`.
pub fn encode_slab(payload: &[u8]) -> Result<(Vec<u8>, u32), PersistError> {
    if payload.len() > MAX_SLAB_BYTES {
        return Err(PersistError::PayloadTooLarge(payload.len() as u64));
    }
    let len_u64 = payload.len() as u64;
    let ver_bytes = FORMAT_VERSION.to_le_bytes();
    let len_bytes = len_u64.to_le_bytes();

    let mut crc_state = 0xFFFF_FFFFu32;
    crc_state = crc32c_update(crc_state, &SLAB_MAGIC);
    crc_state = crc32c_update(crc_state, &ver_bytes);
    crc_state = crc32c_update(crc_state, &len_bytes);
    crc_state = crc32c_update(crc_state, payload);
    let checksum = !crc_state;

    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&SLAB_MAGIC);
    out.extend_from_slice(&ver_bytes);
    out.extend_from_slice(&len_bytes);
    out.extend_from_slice(&checksum.to_le_bytes());
    out.extend_from_slice(payload);
    Ok((out, checksum))
}

/// Decodes either a V2 `ARASCFI2` `CRC32C`-verified binary slab or a legacy V1 UTF-8 JSON object
/// (starting with `{` after optional ASCII whitespace) for lossless live migration.
pub fn decode_slab(raw: &[u8]) -> Result<(u32, u32, &[u8]), PersistError> {
    if raw.len() > MAX_SLAB_BYTES + HEADER_LEN {
        return Err(PersistError::PayloadTooLarge(raw.len() as u64));
    }
    if raw.len() >= HEADER_LEN && raw[..8] == SLAB_MAGIC {
        let mut ver_arr = [0u8; 4];
        ver_arr.copy_from_slice(&raw[8..12]);
        let version = u32::from_le_bytes(ver_arr);
        if version != FORMAT_VERSION {
            return Err(PersistError::UnsupportedVersion(version));
        }

        let mut len_arr = [0u8; 8];
        len_arr.copy_from_slice(&raw[12..20]);
        let payload_len = u64::from_le_bytes(len_arr);
        if payload_len > MAX_SLAB_BYTES as u64 {
            return Err(PersistError::PayloadTooLarge(payload_len));
        }
        let expected_total = HEADER_LEN.saturating_add(payload_len as usize);
        if raw.len() != expected_total {
            return Err(PersistError::CorruptHeader(format!(
                "truncated_or_trailing_bytes: raw_len={} expected={expected_total}",
                raw.len()
            )));
        }

        let mut crc_arr = [0u8; 4];
        crc_arr.copy_from_slice(&raw[20..24]);
        let expected_crc = u32::from_le_bytes(crc_arr);

        let payload = &raw[HEADER_LEN..];
        let mut crc_state = 0xFFFF_FFFFu32;
        crc_state = crc32c_update(crc_state, &raw[..20]);
        crc_state = crc32c_update(crc_state, payload);
        let actual_crc = !crc_state;
        if actual_crc != expected_crc {
            return Err(PersistError::ChecksumMismatch {
                expected: expected_crc,
                actual: actual_crc,
            });
        }
        return Ok((version, actual_crc, payload));
    }

    // Legacy V1 raw JSON migration path: must start with '{' after trimming ASCII whitespace.
    let trimmed_start = raw
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .ok_or_else(|| PersistError::CorruptHeader("empty_file".to_string()))?;
    if raw[trimmed_start] == b'{' {
        let legacy_crc = crc32c(raw);
        return Ok((1, legacy_crc, raw));
    }

    Err(PersistError::CorruptHeader(
        "unrecognized_magic_and_not_v1_json".to_string(),
    ))
}

fn bounded_read(path: &Path) -> Result<Vec<u8>, PersistError> {
    let meta = fs::metadata(path)
        .map_err(|e| PersistError::Io(format!("stat {}: {e}", path.display())))?;
    let len = meta.len();
    if len > (MAX_SLAB_BYTES + HEADER_LEN) as u64 {
        return Err(PersistError::PayloadTooLarge(len));
    }
    let f =
        File::open(path).map_err(|e| PersistError::Io(format!("open {}: {e}", path.display())))?;
    let mut buf = Vec::with_capacity(len as usize);
    f.take((MAX_SLAB_BYTES + HEADER_LEN + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| PersistError::Io(format!("read {}: {e}", path.display())))?;
    if buf.len() > MAX_SLAB_BYTES + HEADER_LEN {
        return Err(PersistError::PayloadTooLarge(buf.len() as u64));
    }
    Ok(buf)
}

fn companion_path(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn write_and_sync(path: &Path, bytes: &[u8]) -> Result<(), PersistError> {
    let mut f = File::create(path)
        .map_err(|e| PersistError::Io(format!("create {}: {e}", path.display())))?;
    f.write_all(bytes)
        .map_err(|e| PersistError::Io(format!("write {}: {e}", path.display())))?;
    f.sync_all()
        .map_err(|e| PersistError::Io(format!("fsync {}: {e}", path.display())))?;
    Ok(())
}

/// Atomically persists `state` as a `CRC32C`-verified V2 slab:
/// 1. Serializes & verifies full shadow decode in RAM before touching disk.
/// 2. Writes `<path>.tmp` and calls `fsync`.
/// 3. If `<path>` already holds a valid slab, copies it atomically into `<path>.prev`.
/// 4. Atomically renames `<path>.tmp` -> `<path>`.
/// Returns `(used_state_bytes, crc32c)`.
pub fn save_atomic_slab<T>(path: &Path, state: &T) -> Result<(usize, u32), PersistError>
where
    T: Serialize + DeserializeOwned,
{
    let payload =
        serde_json::to_vec(state).map_err(|e| PersistError::Encode(format!("json_encode: {e}")))?;
    let (slab, checksum) = encode_slab(&payload)?;

    // Complete shadow decode verification in RAM before writing anything to disk.
    let (ver, verified_crc, decoded_slice) = decode_slab(&slab)?;
    if ver != FORMAT_VERSION || verified_crc != checksum {
        return Err(PersistError::ShadowVerifyFailed(
            "slab_header_roundtrip_mismatch".to_string(),
        ));
    }
    let _shadow: T = serde_json::from_slice(decoded_slice)
        .map_err(|e| PersistError::ShadowVerifyFailed(format!("shadow_json_decode: {e}")))?;

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| PersistError::Io(format!("mkdir {}: {e}", parent.display())))?;
        }
    }

    let tmp_path = companion_path(path, ".tmp");
    write_and_sync(&tmp_path, &slab)?;

    // Preserve previous valid generation in `.prev` before swapping primary.
    if path.exists() {
        if let Ok(existing_raw) = bounded_read(path) {
            if decode_slab(&existing_raw).is_ok() {
                let prev_tmp = companion_path(path, ".prev.tmp");
                let prev_path = companion_path(path, ".prev");
                write_and_sync(&prev_tmp, &existing_raw)?;
                fs::rename(&prev_tmp, &prev_path).map_err(|e| {
                    PersistError::Io(format!(
                        "rename {} -> {}: {e}",
                        prev_tmp.display(),
                        prev_path.display()
                    ))
                })?;
            }
        }
    }

    fs::rename(&tmp_path, path).map_err(|e| {
        PersistError::Io(format!(
            "rename {} -> {}: {e}",
            tmp_path.display(),
            path.display()
        ))
    })?;

    if let Some(parent) = path.parent() {
        if let Ok(dir_file) = File::open(parent) {
            let _ = dir_file.sync_all();
        }
    }

    Ok((slab.len(), checksum))
}

fn decode_full<T: DeserializeOwned>(
    raw: &[u8],
    recovered_from_prev: bool,
) -> Result<LoadReport<T>, PersistError> {
    let (format_version, checksum, payload) = decode_slab(raw)?;
    let state: T = serde_json::from_slice(payload)
        .map_err(|e| PersistError::Decode(format!("json_decode: {e}")))?;
    Ok(LoadReport {
        state,
        format_version,
        used_state_bytes: raw.len(),
        crc32c: checksum,
        recovered_from_prev,
    })
}

/// Loads `T` via bounded read + `CRC32C` verification + complete shadow decode before returning.
/// Falls back to `<path>.prev` automatically if primary `<path>` is corrupted; fails closed if
/// both primary and `.prev` fail validation.
pub fn load_atomic_slab<T: DeserializeOwned>(path: &Path) -> Result<LoadReport<T>, PersistError> {
    let primary_res = bounded_read(path).and_then(|raw| decode_full::<T>(&raw, false));
    match primary_res {
        Ok(rep) => Ok(rep),
        Err(primary_err) => {
            let prev_path = companion_path(path, ".prev");
            if !prev_path.exists() {
                return Err(primary_err);
            }
            match bounded_read(&prev_path).and_then(|raw| decode_full::<T>(&raw, true)) {
                Ok(rep) => Ok(rep),
                Err(backup_err) => Err(PersistError::FailClosedBothCorrupt {
                    primary: primary_err.to_string(),
                    backup: backup_err.to_string(),
                }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
    struct SampleState {
        epoch: u64,
        weights: Vec<f64>,
    }

    #[test]
    fn crc32c_matches_standard_castagnoli_check_value() {
        // Standard IETF RFC 3720 / Castagnoli test vector: "123456789" -> 0xE3069283.
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
    }

    #[test]
    fn slab_roundtrip_prev_fallback_and_fail_closed_work() {
        let dir = std::env::temp_dir().join("sbta_v2_persist_unit_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        let slab_path = dir.join("brain.slab");

        let s1 = SampleState {
            epoch: 1,
            weights: vec![0.125, -3.5, std::f64::consts::PI],
        };
        let (bytes1, crc1) = save_atomic_slab(&slab_path, &s1).expect("save gen 1");
        assert!(bytes1 > HEADER_LEN);

        let s2 = SampleState {
            epoch: 2,
            weights: vec![1.25, -7.75, 0.30000000000000004],
        };
        let (_bytes2, crc2) = save_atomic_slab(&slab_path, &s2).expect("save gen 2");
        assert_ne!(crc1, crc2);

        let loaded = load_atomic_slab::<SampleState>(&slab_path).expect("load gen 2");
        assert_eq!(loaded.state, s2);
        assert_eq!(loaded.format_version, FORMAT_VERSION);
        assert!(!loaded.recovered_from_prev);

        // Flip 1 bit inside primary payload -> must recover s1 from `.prev`.
        let mut raw = fs::read(&slab_path).expect("read primary");
        let last = raw.len() - 2;
        raw[last] ^= 0x04;
        fs::write(&slab_path, &raw).expect("corrupt primary");

        let recovered = load_atomic_slab::<SampleState>(&slab_path).expect("recover from .prev");
        assert!(recovered.recovered_from_prev);
        assert_eq!(recovered.state, s1);
        assert_eq!(recovered.crc32c, crc1);

        // Corrupt `.prev` as well -> must fail closed.
        let prev_path = companion_path(&slab_path, ".prev");
        let mut prev_raw = fs::read(&prev_path).expect("read prev");
        prev_raw[HEADER_LEN] ^= 0xFF;
        fs::write(&prev_path, &prev_raw).expect("corrupt prev");

        let err = load_atomic_slab::<SampleState>(&slab_path).expect_err("both corrupt");
        assert!(matches!(err, PersistError::FailClosedBothCorrupt { .. }));

        // V1 raw JSON migration path.
        let v1_path = dir.join("legacy_v1.json");
        fs::write(&v1_path, serde_json::to_vec(&s2).expect("v1 json")).expect("write v1");
        let migrated = load_atomic_slab::<SampleState>(&v1_path).expect("migrate v1");
        assert_eq!(migrated.format_version, 1);
        assert_eq!(migrated.state, s2);

        let _ = fs::remove_dir_all(&dir);
    }
}
