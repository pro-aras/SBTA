// SBTA V2 — AES-256-GCM Encrypted Local Backup Archive (`.sbta-backup`).
// Protects slab + SQLite snapshot + manifest with passphrase-derived key and CRC32C envelope;
// fails closed on wrong passphrase or any single-bit tamper before touching live files.

use crate::StoreError;
use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::fs;
use std::path::Path;

pub const BACKUP_MAGIC: &[u8; 8] = b"SBTABKP2";
const KDF_ITERATIONS: u32 = 12_000;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupPayloadFile {
    pub name: String,
    pub data_b64: String,
    pub crc32c: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupManifest {
    pub schema_version: u32,
    pub created_ts_ms: i64,
    pub files: Vec<BackupPayloadFile>,
}

/// Pure-Rust PBKDF2-HMAC-SHA256 deriving a 256-bit AES key.
fn derive_key(passphrase: &[u8], salt: &[u8]) -> Result<[u8; 32], StoreError> {
    let mut u = [0u8; 32];
    let mut t = [0u8; 32];

    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(passphrase)
        .map_err(|e| StoreError::Crypto(e.to_string()))?;
    mac.update(salt);
    mac.update(&1u32.to_be_bytes());
    u.copy_from_slice(&mac.finalize().into_bytes());
    t.copy_from_slice(&u);

    for _ in 1..KDF_ITERATIONS {
        let mut mac_i = <Hmac<Sha256> as Mac>::new_from_slice(passphrase)
            .map_err(|e| StoreError::Crypto(e.to_string()))?;
        mac_i.update(&u);
        u.copy_from_slice(&mac_i.finalize().into_bytes());
        for (ti, ui) in t.iter_mut().zip(u.iter()) {
            *ti ^= *ui;
        }
    }
    Ok(t)
}

/// Creates or loads a random 32-byte local encryption key with restricted file permissions (`0600` on Unix).
pub fn load_or_create_local_key(path: &Path) -> Result<[u8; 32], StoreError> {
    if path.exists() {
        let hex_str = fs::read_to_string(path)
            .map_err(|e| StoreError::Io(format!("read key: {e}")))?;
        let raw = hex::decode(hex_str.trim())
            .map_err(|_| StoreError::Crypto("invalid local key encoding".to_string()))?;
        if raw.len() != 32 {
            return Err(StoreError::Crypto("local key must be 32 bytes".to_string()));
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&raw);
        return Ok(key);
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| StoreError::Io(format!("mkdir key dir: {e}")))?;
        }
    }
    let mut key = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut key);
    fs::write(path, hex::encode(key))
        .map_err(|e| StoreError::Io(format!("write local key: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(key)
}

#[allow(deprecated)]
pub fn create_encrypted_backup(
    passphrase: &str,
    created_ts_ms: i64,
    files: &[(&str, &[u8])],
) -> Result<Vec<u8>, StoreError> {
    if passphrase.len() < 4 {
        return Err(StoreError::Validation(
            "backup passphrase must be at least 4 characters".to_string(),
        ));
    }
    let entries: Vec<BackupPayloadFile> = files
        .iter()
        .map(|(name, bytes)| BackupPayloadFile {
            name: (*name).to_string(),
            data_b64: B64.encode(bytes),
            crc32c: crc32c::crc32c(bytes),
        })
        .collect();
    let manifest = BackupManifest {
        schema_version: 2,
        created_ts_ms,
        files: entries,
    };
    let plaintext = serde_json::to_vec(&manifest)
        .map_err(|e| StoreError::Crypto(format!("serialize manifest: {e}")))?;

    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::rngs::OsRng.fill_bytes(&mut salt);
    rand::rngs::OsRng.fill_bytes(&mut nonce_bytes);

    let key = derive_key(passphrase.as_bytes(), &salt)?;
    let cipher =
        Aes256Gcm::new_from_slice(&key).map_err(|e| StoreError::Crypto(e.to_string()))?;
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext.as_ref())
        .map_err(|e| StoreError::Crypto(format!("encrypt failed: {e}")))?;

    let mut envelope = Vec::with_capacity(8 + 4 + SALT_LEN + NONCE_LEN + 4 + ct.len());
    envelope.extend_from_slice(BACKUP_MAGIC);
    envelope.extend_from_slice(&2u32.to_le_bytes());
    envelope.extend_from_slice(&salt);
    envelope.extend_from_slice(&nonce_bytes);
    envelope.extend_from_slice(&(ct.len() as u32).to_le_bytes());
    envelope.extend_from_slice(&ct);
    let env_crc = crc32c::crc32c(&envelope);
    envelope.extend_from_slice(&env_crc.to_le_bytes());
    Ok(envelope)
}

#[allow(deprecated)]
pub fn restore_encrypted_backup(
    passphrase: &str,
    archive: &[u8],
) -> Result<(BackupManifest, Vec<(String, Vec<u8>)>), StoreError> {
    let min_len = 8 + 4 + SALT_LEN + NONCE_LEN + 4 + 4;
    if archive.len() < min_len || archive.len() > 128 * 1024 * 1024 {
        return Err(StoreError::Crypto("invalid backup archive length".to_string()));
    }
    if &archive[..8] != BACKUP_MAGIC {
        return Err(StoreError::Crypto("unrecognized backup archive header".to_string()));
    }
    let body = &archive[..archive.len() - 4];
    let mut crc_arr = [0u8; 4];
    crc_arr.copy_from_slice(&archive[archive.len() - 4..]);
    let expected_crc = u32::from_le_bytes(crc_arr);
    let actual_crc = crc32c::crc32c(body);
    if expected_crc != actual_crc {
        return Err(StoreError::Crypto("backup archive integrity check failed".to_string()));
    }

    let mut ver_arr = [0u8; 4];
    ver_arr.copy_from_slice(&body[8..12]);
    let ver = u32::from_le_bytes(ver_arr);
    if ver != 2 {
        return Err(StoreError::Crypto(format!("unsupported backup version {ver}")));
    }
    let salt = &body[12..12 + SALT_LEN];
    let nonce_bytes = &body[12 + SALT_LEN..12 + SALT_LEN + NONCE_LEN];
    let len_off = 12 + SALT_LEN + NONCE_LEN;
    let mut ct_len_arr = [0u8; 4];
    ct_len_arr.copy_from_slice(&body[len_off..len_off + 4]);
    let ct_len = u32::from_le_bytes(ct_len_arr) as usize;
    let ct = &body[len_off + 4..];
    if ct.len() != ct_len {
        return Err(StoreError::Crypto("backup payload length mismatch".to_string()));
    }

    let key = derive_key(passphrase.as_bytes(), salt)?;
    let cipher =
        Aes256Gcm::new_from_slice(&key).map_err(|e| StoreError::Crypto(e.to_string()))?;
    let pt = cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ct)
        .map_err(|_| StoreError::Crypto("wrong passphrase or tampered backup".to_string()))?;

    let manifest: BackupManifest = serde_json::from_slice(&pt)
        .map_err(|e| StoreError::Crypto(format!("invalid backup manifest: {e}")))?;

    let mut restored = Vec::with_capacity(manifest.files.len());
    for f in &manifest.files {
        let bytes = B64
            .decode(&f.data_b64)
            .map_err(|_| StoreError::Crypto("invalid base64 payload in backup".to_string()))?;
        if crc32c::crc32c(&bytes) != f.crc32c {
            return Err(StoreError::Crypto(format!("checksum mismatch for {}", f.name)));
        }
        restored.push((f.name.clone(), bytes));
    }
    Ok((manifest, restored))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_backup_roundtrips_and_fails_closed_on_tamper_or_wrong_key() {
        let blob = create_encrypted_backup(
            "test-passphrase-123",
            1_798_000_000_000,
            &[("aras_core.slab", b"slab-bytes-ok"), ("sbta_v2.sqlite3", b"db-bytes-ok")],
        )
        .expect("encrypt");
        let (m, files) = restore_encrypted_backup("test-passphrase-123", &blob).expect("decrypt");
        assert_eq!(m.files.len(), 2);
        assert_eq!(files[0].1, b"slab-bytes-ok");
        assert_eq!(files[1].1, b"db-bytes-ok");

        assert!(restore_encrypted_backup("wrong-passphrase", &blob).is_err());

        let mut tampered = blob.clone();
        let idx = tampered.len() / 2;
        tampered[idx] ^= 0x01;
        assert!(restore_encrypted_backup("test-passphrase-123", &tampered).is_err());
    }
}
