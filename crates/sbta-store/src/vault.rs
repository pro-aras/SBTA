// SBTA V2 — AES-256-GCM Encrypted Local Credential Vault (`vault.key` 0600 + `secrets.enc`)
// & Encrypted Local Backup Archive (`.sbta-backup`).
//
// Security invariants:
// - Raw API keys, secrets, and bot tokens NEVER appear in Debug, Display, Serialize, or error strings.
// - `vault.key` is 32 CSPRNG bytes written atomically with `0600` permissions on Unix (`0700` dir).
// - `secrets.enc` is Base64([12-byte AES-256-GCM nonce || ciphertext_with_tag]), binary-compatible
//   with SBTA V1 so V1 vaults decrypt losslessly without external tools.
// - Policy-violating Binance credentials (`!spot_only || !withdrawals_disabled`) are rejected closed.

use crate::{zakat::VenueMode, StoreError};
use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chrono::Utc;
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub const BACKUP_MAGIC: &[u8; 8] = b"SBTABKP2";
const KDF_ITERATIONS: u32 = 12_000;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;

pub const PROVIDER_BINANCE_TESTNET: &str = "binance_testnet";
pub const PROVIDER_BINANCE_LIVE: &str = "binance";
pub const PROVIDER_TELEGRAM_BOT: &str = "telegram_bot";
const STATUS_ACTIVE: &str = "ACTIVE_AIRGAPPED";

// -------------------------------------------------------------------------
// Encrypted Credential Vault (`data_dir/vault/{vault.key, secrets.enc}`)
// -------------------------------------------------------------------------

/// Formats a non-reversible masked suffix hint (`****XXXX`) without exposing secret prefixes.
pub fn mask_secret_hint(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        return "****".to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("****{tail}")
}

/// Formats a masked Telegram chat hint (e.g. `****5678`) safe for UI display.
pub fn mask_chat_id_hint(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        return trimmed.to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("****{tail}")
}

/// Public metadata for an encrypted vault entry (wire-compatible with V1 `VaultHandlePublic`).
/// Contains ZERO secret values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultCredentialMeta {
    pub id: String,
    pub provider: String,
    pub label: String,
    #[serde(default)]
    pub spot_only: bool,
    #[serde(default)]
    pub withdrawals_disabled: bool,
    #[serde(default)]
    pub verified_mode: String,
    #[serde(default)]
    pub verified_at_iso: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub masked_hint: String,
    #[serde(default)]
    pub ip_restricted: Option<bool>,
}

impl VaultCredentialMeta {
    pub fn is_active_safe_binance(&self) -> bool {
        let is_bin = self.provider == PROVIDER_BINANCE_TESTNET
            || self.provider == PROVIDER_BINANCE_LIVE;
        is_bin
            && self.status == STATUS_ACTIVE
            && self.spot_only
            && self.withdrawals_disabled
    }

    pub fn resolved_venue(&self) -> Option<VenueMode> {
        if self.provider == PROVIDER_BINANCE_TESTNET
            || (self.provider == PROVIDER_BINANCE_LIVE
                && self.label.to_ascii_lowercase().contains("testnet"))
        {
            Some(VenueMode::Testnet)
        } else if self.provider == PROVIDER_BINANCE_LIVE {
            Some(VenueMode::Live)
        } else {
            None
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredSecretRecord {
    handle: VaultCredentialMeta,
    api_key: String,
    #[serde(default)]
    api_secret: Option<String>,
}

impl fmt::Debug for StoredSecretRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredSecretRecord")
            .field("handle", &self.handle)
            .field("api_key", &"<redacted>")
            .field("has_secret", &self.api_secret.is_some())
            .finish()
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct VaultPayload {
    #[serde(default)]
    records: Vec<StoredSecretRecord>,
    #[serde(default)]
    seq: u64,
}

/// Transient in-memory Binance credential pair. Never implements `Serialize` or `Display`;
/// `Debug` prints only masked metadata.
#[derive(Clone)]
pub struct BinanceSecretPair {
    venue: VenueMode,
    api_key: String,
    api_secret: String,
    masked_hint: String,
    spot_only: bool,
    withdrawals_disabled: bool,
    ip_restricted: Option<bool>,
}

impl fmt::Debug for BinanceSecretPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BinanceSecretPair")
            .field("venue", &self.venue)
            .field("masked_hint", &self.masked_hint)
            .field("spot_only", &self.spot_only)
            .field("withdrawals_disabled", &self.withdrawals_disabled)
            .field("ip_restricted", &self.ip_restricted)
            .finish()
    }
}

impl BinanceSecretPair {
    pub fn venue(&self) -> VenueMode {
        self.venue
    }

    pub fn api_key(&self) -> &str {
        &self.api_key
    }

    pub fn api_secret(&self) -> &str {
        &self.api_secret
    }

    pub fn masked_hint(&self) -> &str {
        &self.masked_hint
    }

    pub fn spot_only(&self) -> bool {
        self.spot_only
    }

    pub fn withdrawals_disabled(&self) -> bool {
        self.withdrawals_disabled
    }

    pub fn ip_restricted(&self) -> Option<bool> {
        self.ip_restricted
    }
}

/// Transient in-memory Telegram bot alert credentials. Never implements `Serialize` or `Display`;
/// `Debug` prints only masked metadata.
#[derive(Clone)]
pub struct TelegramSecretPair {
    bot_token: String,
    chat_id: String,
    masked_token_hint: String,
    masked_chat_hint: String,
}

impl fmt::Debug for TelegramSecretPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramSecretPair")
            .field("masked_token_hint", &self.masked_token_hint)
            .field("masked_chat_hint", &self.masked_chat_hint)
            .finish()
    }
}

impl TelegramSecretPair {
    pub fn bot_token(&self) -> &str {
        &self.bot_token
    }

    pub fn chat_id(&self) -> &str {
        &self.chat_id
    }

    pub fn masked_token_hint(&self) -> &str {
        &self.masked_token_hint
    }

    pub fn masked_chat_hint(&self) -> &str {
        &self.masked_chat_hint
    }
}

/// Public connection booleans and masked hints safe to include in API responses and UI state.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultConnectionSummary {
    pub has_testnet_key: bool,
    pub has_live_key: bool,
    pub testnet_masked_hint: String,
    pub live_masked_hint: String,
    pub live_ip_restricted: Option<bool>,
    pub telegram_connected: bool,
    pub telegram_chat_hint: String,
    pub telegram_token_hint: String,
}

impl VaultConnectionSummary {
    pub fn is_venue_connected(&self, venue: VenueMode) -> bool {
        match venue {
            VenueMode::Testnet => self.has_testnet_key,
            VenueMode::Live => self.has_live_key,
        }
    }

    pub fn masked_hint_for_venue(&self, venue: VenueMode) -> &str {
        match venue {
            VenueMode::Testnet => &self.testnet_masked_hint,
            VenueMode::Live => &self.live_masked_hint,
        }
    }
}

/// On-disk AES-256-GCM credential vault (`vault.key` `0600` + `secrets.enc`).
#[derive(Clone, Debug)]
pub struct CredentialVault {
    vault_dir: PathBuf,
    key_path: PathBuf,
    store_path: PathBuf,
}

fn sanitize_credential_token(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
}

fn decode_vault_key_bytes(raw: &[u8]) -> Result<[u8; 32], StoreError> {
    if raw.len() == 32 {
        let mut key = [0u8; 32];
        key.copy_from_slice(raw);
        return Ok(key);
    }
    if let Ok(as_str) = std::str::from_utf8(raw) {
        let trimmed = as_str.trim();
        if trimmed.len() == 64 {
            if let Ok(decoded) = hex::decode(trimmed) {
                if decoded.len() == 32 {
                    let mut key = [0u8; 32];
                    key.copy_from_slice(&decoded);
                    return Ok(key);
                }
            }
        }
    }
    Err(StoreError::Crypto(
        "invalid vault key length (expected 32 bytes)".to_string(),
    ))
}

#[allow(deprecated)]
fn decrypt_payload_with_key(key: &[u8; 32], encoded_b64: &str) -> Result<VaultPayload, StoreError> {
    let trimmed = encoded_b64.trim();
    if trimmed.is_empty() {
        return Ok(VaultPayload::default());
    }
    let raw = B64
        .decode(trimmed)
        .map_err(|_| StoreError::Crypto("vault base64 decode failed".to_string()))?;
    if raw.len() < NONCE_LEN + 16 {
        return Err(StoreError::Crypto(
            "encrypted vault payload truncated".to_string(),
        ));
    }
    let cipher =
        Aes256Gcm::new_from_slice(key).map_err(|e| StoreError::Crypto(e.to_string()))?;
    let pt = cipher
        .decrypt(Nonce::from_slice(&raw[..NONCE_LEN]), &raw[NONCE_LEN..])
        .map_err(|_| StoreError::Crypto("vault AES-256-GCM decryption failed".to_string()))?;
    serde_json::from_slice(&pt)
        .map_err(|e| StoreError::Crypto(format!("vault payload parse failed: {e}")))
}

#[allow(deprecated)]
fn encrypt_payload_with_key(key: &[u8; 32], payload: &VaultPayload) -> Result<String, StoreError> {
    let cipher =
        Aes256Gcm::new_from_slice(key).map_err(|e| StoreError::Crypto(e.to_string()))?;
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::rngs::OsRng.fill_bytes(&mut nonce_bytes);
    let pt = serde_json::to_vec(payload)
        .map_err(|e| StoreError::Crypto(format!("vault payload serialize failed: {e}")))?;
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), pt.as_ref())
        .map_err(|_| StoreError::Crypto("vault AES-256-GCM encryption failed".to_string()))?;
    let mut combined = Vec::with_capacity(NONCE_LEN + ct.len());
    combined.extend_from_slice(&nonce_bytes);
    combined.extend_from_slice(&ct);
    Ok(B64.encode(combined))
}

/// Strictly read-only decryption of an external (e.g. legacy V1) vault directory.
/// Never creates directories, keys, or temp files in `vault_dir`.
pub(crate) fn read_external_vault_records(
    vault_dir: &Path,
) -> Result<Vec<(VaultCredentialMeta, String, Option<String>)>, StoreError> {
    let key_path = vault_dir.join("vault.key");
    let store_path = vault_dir.join("secrets.enc");
    if !key_path.is_file() || !store_path.is_file() {
        return Ok(Vec::new());
    }
    let key_raw = fs::read(&key_path)
        .map_err(|e| StoreError::Io(format!("read legacy vault key: {e}")))?;
    let key = decode_vault_key_bytes(&key_raw)?;
    let enc = fs::read_to_string(&store_path)
        .map_err(|e| StoreError::Io(format!("read legacy encrypted vault: {e}")))?;
    let payload = decrypt_payload_with_key(&key, &enc)?;
    Ok(payload
        .records
        .into_iter()
        .map(|r| (r.handle, r.api_key, r.api_secret))
        .collect())
}

impl CredentialVault {
    /// Opens or initializes the V2 encrypted credential vault inside `<data_dir>/vault`.
    pub fn open_for_data_dir(data_dir: &Path) -> Result<Self, StoreError> {
        Self::open_at(&data_dir.join("vault"))
    }

    /// Opens or initializes an AES-256-GCM credential vault at `vault_dir`.
    pub fn open_at(vault_dir: &Path) -> Result<Self, StoreError> {
        fs::create_dir_all(vault_dir).map_err(|e| {
            StoreError::Io(format!("create vault dir {}: {e}", vault_dir.display()))
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(vault_dir, fs::Permissions::from_mode(0o700));
        }
        let vault = Self {
            vault_dir: vault_dir.to_path_buf(),
            key_path: vault_dir.join("vault.key"),
            store_path: vault_dir.join("secrets.enc"),
        };
        let _ = vault.load_or_create_key()?;
        if !vault.store_path.exists() {
            vault.save_payload(&VaultPayload::default())?;
        } else {
            // Fail closed if existing key or ciphertext is corrupted.
            let _ = vault.load_payload()?;
        }
        Ok(vault)
    }

    pub fn vault_dir(&self) -> &Path {
        &self.vault_dir
    }

    pub fn key_path(&self) -> &Path {
        &self.key_path
    }

    pub fn store_path(&self) -> &Path {
        &self.store_path
    }

    fn load_or_create_key(&self) -> Result<[u8; 32], StoreError> {
        if self.key_path.exists() {
            let raw = fs::read(&self.key_path)
                .map_err(|e| StoreError::Io(format!("read vault.key: {e}")))?;
            let key = decode_vault_key_bytes(&raw)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&self.key_path, fs::Permissions::from_mode(0o600));
            }
            return Ok(key);
        }

        let mut key = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut key);
        let tmp_path = self.vault_dir.join("vault.key.tmp");
        fs::write(&tmp_path, key)
            .map_err(|e| StoreError::Io(format!("write vault.key.tmp: {e}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))
                .map_err(|e| StoreError::Io(format!("chmod 0600 vault.key.tmp: {e}")))?;
        }
        fs::rename(&tmp_path, &self.key_path)
            .map_err(|e| StoreError::Io(format!("persist vault.key: {e}")))?;
        Ok(key)
    }

    fn load_payload(&self) -> Result<VaultPayload, StoreError> {
        if !self.store_path.exists() {
            return Ok(VaultPayload::default());
        }
        let key = self.load_or_create_key()?;
        let enc = fs::read_to_string(&self.store_path)
            .map_err(|e| StoreError::Io(format!("read secrets.enc: {e}")))?;
        decrypt_payload_with_key(&key, &enc)
    }

    fn save_payload(&self, payload: &VaultPayload) -> Result<(), StoreError> {
        let key = self.load_or_create_key()?;
        let encoded = encrypt_payload_with_key(&key, payload)?;
        let tmp_path = self.vault_dir.join("secrets.enc.tmp");
        fs::write(&tmp_path, encoded)
            .map_err(|e| StoreError::Io(format!("write secrets.enc.tmp: {e}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp_path, &self.store_path)
            .map_err(|e| StoreError::Io(format!("persist secrets.enc: {e}")))?;
        Ok(())
    }

    /// Lists public credential handles (zero plaintext secrets).
    pub fn list_handles(&self) -> Result<Vec<VaultCredentialMeta>, StoreError> {
        Ok(self
            .load_payload()?
            .records
            .into_iter()
            .map(|r| r.handle)
            .collect())
    }

    /// Returns safe connection booleans and masked hints for UI / bootstrap responses.
    pub fn summary(&self) -> Result<VaultConnectionSummary, StoreError> {
        let payload = self.load_payload()?;
        let mut out = VaultConnectionSummary::default();
        for rec in &payload.records {
            if rec.handle.is_active_safe_binance() {
                let has_sec = rec
                    .api_secret
                    .as_ref()
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if rec.api_key.trim().is_empty() || !has_sec {
                    continue;
                }
                let hint = if rec.handle.masked_hint.trim().is_empty() {
                    mask_secret_hint(&rec.api_key)
                } else {
                    rec.handle.masked_hint.clone()
                };
                match rec.handle.resolved_venue() {
                    Some(VenueMode::Testnet) => {
                        out.has_testnet_key = true;
                        out.testnet_masked_hint = hint;
                    }
                    Some(VenueMode::Live) => {
                        out.has_live_key = true;
                        out.live_masked_hint = hint;
                        out.live_ip_restricted = rec.handle.ip_restricted;
                    }
                    None => {}
                }
            } else if rec.handle.provider == PROVIDER_TELEGRAM_BOT
                && rec.handle.status == STATUS_ACTIVE
            {
                if let Some(ref cid) = rec.api_secret {
                    if !rec.api_key.trim().is_empty() && !cid.trim().is_empty() {
                        out.telegram_connected = true;
                        out.telegram_token_hint = if rec.handle.masked_hint.trim().is_empty() {
                            mask_secret_hint(&rec.api_key)
                        } else {
                            rec.handle.masked_hint.clone()
                        };
                        out.telegram_chat_hint = mask_chat_id_hint(cid);
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn has_binance_for_venue(&self, venue: VenueMode) -> Result<bool, StoreError> {
        Ok(self.load_binance_for_venue(venue)?.is_some())
    }

    /// Saves verified 1x Spot-only, withdrawals-disabled Binance credentials for `venue`.
    /// Rejects policy-violating keys (`!spot_only` or `!withdrawals_disabled`) before touching disk.
    pub fn save_binance_for_venue(
        &self,
        venue: VenueMode,
        api_key: &str,
        api_secret: &str,
        spot_only: bool,
        withdrawals_disabled: bool,
        ip_restricted: Option<bool>,
    ) -> Result<VaultCredentialMeta, StoreError> {
        let clean_key = sanitize_credential_token(api_key);
        let clean_sec = sanitize_credential_token(api_secret);
        if clean_key.len() < 8 || clean_sec.len() < 8 {
            return Err(StoreError::Validation(
                "Binance API key and secret must each be at least 8 characters.".to_string(),
            ));
        }
        if !spot_only {
            return Err(StoreError::Validation(
                "API key rejected: Margin or Futures permissions detected. SBTA allows 1x Halal Spot only.".to_string(),
            ));
        }
        if !withdrawals_disabled {
            return Err(StoreError::Validation(
                "API key rejected: withdrawals are enabled. Disable withdrawals in Binance API Management.".to_string(),
            ));
        }

        let (provider, label, verified_mode) = match venue {
            VenueMode::Testnet => (
                PROVIDER_BINANCE_TESTNET,
                "Binance Spot Testnet API",
                "live_binance_testnet_verified",
            ),
            VenueMode::Live => (
                PROVIDER_BINANCE_LIVE,
                "Binance Spot API",
                "binance_sapi_live",
            ),
        };

        let mut payload = self.load_payload()?;
        payload
            .records
            .retain(|r| r.handle.resolved_venue() != Some(venue));
        payload.seq = payload.seq.saturating_add(1);
        let meta = VaultCredentialMeta {
            id: format!("vlt_{provider}_{:02}", payload.seq),
            provider: provider.to_string(),
            label: label.to_string(),
            spot_only: true,
            withdrawals_disabled: true,
            verified_mode: verified_mode.to_string(),
            verified_at_iso: Utc::now().to_rfc3339(),
            status: STATUS_ACTIVE.to_string(),
            masked_hint: mask_secret_hint(&clean_key),
            ip_restricted,
        };
        payload.records.push(StoredSecretRecord {
            handle: meta.clone(),
            api_key: clean_key,
            api_secret: Some(clean_sec),
        });
        self.save_payload(&payload)?;
        Ok(meta)
    }

    /// Loads decrypted Binance credentials for `venue` transiently into memory.
    pub fn load_binance_for_venue(
        &self,
        venue: VenueMode,
    ) -> Result<Option<BinanceSecretPair>, StoreError> {
        let payload = self.load_payload()?;
        for rec in payload.records.iter().rev() {
            if !rec.handle.is_active_safe_binance() {
                continue;
            }
            if rec.handle.resolved_venue() != Some(venue) {
                continue;
            }
            let Some(ref sec) = rec.api_secret else {
                continue;
            };
            if rec.api_key.trim().is_empty() || sec.trim().is_empty() {
                continue;
            }
            let masked_hint = if rec.handle.masked_hint.trim().is_empty() {
                mask_secret_hint(&rec.api_key)
            } else {
                rec.handle.masked_hint.clone()
            };
            return Ok(Some(BinanceSecretPair {
                venue,
                api_key: rec.api_key.clone(),
                api_secret: sec.clone(),
                masked_hint,
                spot_only: rec.handle.spot_only,
                withdrawals_disabled: rec.handle.withdrawals_disabled,
                ip_restricted: rec.handle.ip_restricted,
            }));
        }
        Ok(None)
    }

    /// Disconnects and permanently removes stored Binance credentials for `venue`.
    pub fn delete_binance_for_venue(&self, venue: VenueMode) -> Result<bool, StoreError> {
        let mut payload = self.load_payload()?;
        let before = payload.records.len();
        payload
            .records
            .retain(|r| r.handle.resolved_venue() != Some(venue));
        let removed = payload.records.len() != before;
        if removed {
            self.save_payload(&payload)?;
        }
        Ok(removed)
    }

    /// Encrypts and stores Telegram Bot Token + Chat ID.
    pub fn save_telegram(
        &self,
        bot_token: &str,
        chat_id: &str,
    ) -> Result<VaultCredentialMeta, StoreError> {
        let clean_tok = sanitize_credential_token(bot_token);
        let clean_chat = sanitize_credential_token(chat_id);
        if clean_tok.len() < 12 || !clean_tok.contains(':') {
            return Err(StoreError::Validation(
                "Invalid Telegram bot token format.".to_string(),
            ));
        }
        if clean_chat.is_empty() {
            return Err(StoreError::Validation(
                "Telegram chat ID is required.".to_string(),
            ));
        }

        let mut payload = self.load_payload()?;
        payload
            .records
            .retain(|r| r.handle.provider != PROVIDER_TELEGRAM_BOT);
        payload.seq = payload.seq.saturating_add(1);
        let meta = VaultCredentialMeta {
            id: format!("vlt_telegram_bot_{:02}", payload.seq),
            provider: PROVIDER_TELEGRAM_BOT.to_string(),
            label: "Telegram Alert Bot".to_string(),
            spot_only: true,
            withdrawals_disabled: true,
            verified_mode: "telegram_bot_api_verified".to_string(),
            verified_at_iso: Utc::now().to_rfc3339(),
            status: STATUS_ACTIVE.to_string(),
            masked_hint: mask_secret_hint(&clean_tok),
            ip_restricted: None,
        };
        payload.records.push(StoredSecretRecord {
            handle: meta.clone(),
            api_key: clean_tok,
            api_secret: Some(clean_chat),
        });
        self.save_payload(&payload)?;
        Ok(meta)
    }

    /// Loads decrypted Telegram bot credentials transiently into memory.
    pub fn load_telegram(&self) -> Result<Option<TelegramSecretPair>, StoreError> {
        let payload = self.load_payload()?;
        for rec in payload.records.iter().rev() {
            if rec.handle.provider != PROVIDER_TELEGRAM_BOT || rec.handle.status != STATUS_ACTIVE {
                continue;
            }
            let Some(ref cid) = rec.api_secret else {
                continue;
            };
            if rec.api_key.trim().is_empty() || cid.trim().is_empty() {
                continue;
            }
            let masked_token_hint = if rec.handle.masked_hint.trim().is_empty() {
                mask_secret_hint(&rec.api_key)
            } else {
                rec.handle.masked_hint.clone()
            };
            return Ok(Some(TelegramSecretPair {
                bot_token: rec.api_key.clone(),
                chat_id: cid.clone(),
                masked_token_hint,
                masked_chat_hint: mask_chat_id_hint(cid),
            }));
        }
        Ok(None)
    }

    /// Removes stored Telegram bot credentials.
    pub fn delete_telegram(&self) -> Result<bool, StoreError> {
        let mut payload = self.load_payload()?;
        let before = payload.records.len();
        payload
            .records
            .retain(|r| r.handle.provider != PROVIDER_TELEGRAM_BOT);
        let removed = payload.records.len() != before;
        if removed {
            self.save_payload(&payload)?;
        }
        Ok(removed)
    }
}

// -------------------------------------------------------------------------
// Encrypted `.sbta-backup` Archive
// -------------------------------------------------------------------------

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

    fn unique_tmp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "sbta_v2_vault_{tag}_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ))
    }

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

    #[test]
    fn credential_vault_encrypts_masks_redacts_debug_and_supports_disconnect() {
        let root = unique_tmp_dir("cred");
        let vault = CredentialVault::open_for_data_dir(&root).expect("open vault");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(vault.key_path())
                .expect("key meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "vault.key must be 0600");
        }

        // Policy rejection when withdrawals or margin are enabled.
        assert!(vault
            .save_binance_for_venue(
                VenueMode::Live,
                "SYNTH_LIVE_KEY_11119999",
                "SYNTH_LIVE_SEC_22228888",
                true,
                false,
                Some(true),
            )
            .is_err());
        assert!(vault
            .save_binance_for_venue(
                VenueMode::Testnet,
                "SYNTH_TEST_KEY_11117777",
                "SYNTH_TEST_SEC_22226666",
                false,
                true,
                None,
            )
            .is_err());

        let meta_t = vault
            .save_binance_for_venue(
                VenueMode::Testnet,
                "SYNTH_TEST_KEY_ABCD1234",
                "SYNTH_TEST_SEC_WXYZ9876",
                true,
                true,
                None,
            )
            .expect("save testnet");
        assert_eq!(meta_t.masked_hint, "****1234");

        let meta_l = vault
            .save_binance_for_venue(
                VenueMode::Live,
                "SYNTH_LIVE_KEY_EFGH5678",
                "SYNTH_LIVE_SEC_QRST4321",
                true,
                true,
                Some(true),
            )
            .expect("save live");
        assert_eq!(meta_l.masked_hint, "****5678");

        let meta_tg = vault
            .save_telegram("123456789:SYNTH_BOT_TOKEN_Z9Y8", "-100987654321")
            .expect("save tg");
        assert_eq!(meta_tg.masked_hint, "****Z9Y8");

        // Verify ciphertext on disk contains zero plaintext fragments.
        let disk_ct = fs::read_to_string(vault.store_path()).expect("read secrets.enc");
        assert!(!disk_ct.contains("SYNTH_TEST_KEY"));
        assert!(!disk_ct.contains("SYNTH_TEST_SEC"));
        assert!(!disk_ct.contains("SYNTH_LIVE_KEY"));
        assert!(!disk_ct.contains("SYNTH_BOT_TOKEN"));

        // Verify Debug redaction on loaded secret pairs.
        let pair_t = vault
            .load_binance_for_venue(VenueMode::Testnet)
            .expect("load t")
            .expect("present");
        let dbg_t = format!("{pair_t:?}");
        assert!(dbg_t.contains("****1234"));
        assert!(!dbg_t.contains("SYNTH_TEST_KEY"));
        assert!(!dbg_t.contains("SYNTH_TEST_SEC"));

        let tg = vault.load_telegram().expect("load tg").expect("present");
        let dbg_tg = format!("{tg:?}");
        assert!(!dbg_tg.contains("SYNTH_BOT_TOKEN"));
        assert_eq!(tg.chat_id(), "-100987654321");

        let sum = vault.summary().expect("summary");
        assert!(sum.has_testnet_key);
        assert!(sum.has_live_key);
        assert_eq!(sum.live_ip_restricted, Some(true));
        assert!(sum.telegram_connected);
        assert_eq!(sum.telegram_chat_hint, "****4321");

        // Disconnect Testnet -> Live & Telegram remain intact.
        assert!(vault.delete_binance_for_venue(VenueMode::Testnet).expect("del t"));
        assert!(!vault.has_binance_for_venue(VenueMode::Testnet).expect("has t"));
        assert!(vault.has_binance_for_venue(VenueMode::Live).expect("has l"));
        assert!(vault.delete_telegram().expect("del tg"));
        assert!(vault.load_telegram().expect("load tg after").is_none());

        let _ = fs::remove_dir_all(&root);
    }
}
