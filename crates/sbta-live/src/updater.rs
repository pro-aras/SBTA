// Ed25519-verified native 3-step desktop updater (`Check -> Download -> Install`),
// streaming SHA-256 verification, pre-update SQLite + slab `.bak` snapshots,
// atomic swap/relaunch helpers, OS-native default data directory resolution,
// and non-destructive legacy V1 artifact cleanup.

#![forbid(unsafe_code)]

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sbta_aras::Aras;
use sbta_store::{now_unix_ms, SqliteStore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Pinned Ed25519 verifying public key (32 bytes hex) matching existing SBTA releases.
pub const RELEASE_VERIFYING_KEY_HEX: &str =
    "062dcba731bcbf9b052147c9064f27e8512713d3964cf4fa4885285dc7435a73";

pub const RELEASE_MANIFEST_URL: &str =
    "https://www.proaras.app/downloads/release-manifest.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseArtifact {
    pub name: String,
    pub os: String,
    pub arch: String,
    pub format: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseManifestPayload {
    pub app: String,
    pub version: String,
    pub published_at_iso: String,
    pub notes: Vec<String>,
    pub artifacts: Vec<ReleaseArtifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedReleaseManifest {
    pub payload: ReleaseManifestPayload,
    pub payload_sha256: String,
    pub ed25519_pubkey_hex: String,
    pub ed25519_signature_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatusView {
    pub ok: bool,
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub manifest_verified: bool,
    pub last_backup_path: String,
    pub changelog: Vec<String>,
    pub recommended_download_url: String,
    pub recommended_filename: String,
    pub downloading: bool,
    pub download_progress_pct: f64,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub ready_to_install: bool,
    pub staged_version: String,
    pub install_mode: String,
    pub last_error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyUpdateResult {
    pub ok: bool,
    pub previous_version: String,
    pub new_version: String,
    pub signature_verified: bool,
    pub backup_path: String,
    pub relaunch_required: bool,
    pub install_mode: String,
    pub staged_artifact_path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacySweepReport {
    pub files_removed: usize,
    pub bytes_freed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelaunchPlan {
    SelfRelaunch,
    MacosAppBundleRelaunch,
    WindowsSilentInstaller(PathBuf),
    LinuxDebPkexec(PathBuf),
}

#[derive(Debug, Clone, Default)]
struct UpdateDownloadState {
    downloading: bool,
    downloaded_bytes: u64,
    total_bytes: u64,
    target_version: String,
    last_error: String,
}

static UPDATE_DOWNLOAD_STATE: OnceLock<Mutex<UpdateDownloadState>> = OnceLock::new();
static CAPTURED_CURRENT_EXE: OnceLock<PathBuf> = OnceLock::new();

fn download_state_lock() -> &'static Mutex<UpdateDownloadState> {
    UPDATE_DOWNLOAD_STATE.get_or_init(|| Mutex::new(UpdateDownloadState::default()))
}

fn read_download_state() -> UpdateDownloadState {
    download_state_lock()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn set_download_state<F: FnOnce(&mut UpdateDownloadState)>(f: F) {
    if let Ok(mut g) = download_state_lock().lock() {
        f(&mut g);
    }
}

/// Returns the standard per-OS SBTA user root directory (`~/.local/share/sbta`,
/// `~/Library/Application Support/sbta`, or `%LOCALAPPDATA%\sbta`).
pub fn sbta_user_root_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(v) = std::env::var("LOCALAPPDATA") {
            let t = v.trim();
            if !t.is_empty() {
                return PathBuf::from(t).join("sbta");
            }
        }
        if let Ok(v) = std::env::var("APPDATA") {
            let t = v.trim();
            if !t.is_empty() {
                return PathBuf::from(t).join("sbta");
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(v) = std::env::var("XDG_DATA_HOME") {
            let t = v.trim();
            if !t.is_empty() {
                return PathBuf::from(t).join("sbta");
            }
        }
        if let Ok(v) = std::env::var("HOME") {
            let t = v.trim();
            if !t.is_empty() {
                return PathBuf::from(t)
                    .join("Library")
                    .join("Application Support")
                    .join("sbta");
            }
        }
    }
    if let Ok(v) = std::env::var("XDG_DATA_HOME") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t).join("sbta");
        }
    }
    if let Ok(v) = std::env::var("HOME") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t).join(".local").join("share").join("sbta");
        }
    }
    if let Ok(v) = std::env::var("LOCALAPPDATA") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t).join("sbta");
        }
    }
    PathBuf::from("./data/sbta")
}

/// Default writable V2 runtime directory (`<sbta_user_root>/v2`), or `SBTA_DATA_DIR` if set.
pub fn default_os_data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("SBTA_DATA_DIR") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    sbta_user_root_dir().join("v2")
}

pub fn updates_root_dir(data_dir: &Path) -> PathBuf {
    if let Ok(v) = std::env::var("SBTA_UPDATES_DIR") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    data_dir.join("updates")
}

pub fn capture_current_exe_path() -> Result<PathBuf, String> {
    if let Some(p) = CAPTURED_CURRENT_EXE.get() {
        return Ok(p.clone());
    }
    let raw = std::env::current_exe().map_err(|e| format!("cannot locate current executable: {e}"))?;
    let cleaned = strip_deleted_suffix(&raw);
    let _ = CAPTURED_CURRENT_EXE.set(cleaned.clone());
    Ok(cleaned)
}

fn strip_deleted_suffix(path: &Path) -> PathBuf {
    #[cfg(unix)]
    {
        if let Some(s) = path.to_str() {
            if let Some(stripped) = s.strip_suffix(" (deleted)") {
                let candidate = PathBuf::from(stripped);
                if candidate.exists() {
                    return candidate;
                }
            }
        }
    }
    path.to_path_buf()
}

fn is_dir_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let probe = dir.join(format!(
        ".sbta-write-probe-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn is_loopback_http(url: &str) -> bool {
    url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:")
}

pub fn active_release_manifest_url(allow_local_update_test: bool) -> String {
    if allow_local_update_test || cfg!(test) {
        if let Ok(url) = std::env::var("SBTA_RELEASE_MANIFEST_URL") {
            let t = url.trim();
            if is_loopback_http(t) {
                return t.to_string();
            }
        }
    }
    RELEASE_MANIFEST_URL.to_string()
}

pub fn active_verifying_key_hex(allow_local_update_test: bool) -> String {
    if allow_local_update_test || cfg!(test) {
        if let Ok(k) = std::env::var("SBTA_UPDATE_PUBKEY_HEX") {
            let t = k.trim();
            if t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()) {
                return t.to_ascii_lowercase();
            }
        }
    }
    RELEASE_VERIFYING_KEY_HEX.to_string()
}

pub fn parse_semver(v: &str) -> (u64, u64, u64) {
    let clean = v.trim().trim_start_matches('v').trim_start_matches('V');
    let mut parts = clean.split('.').map(|s| {
        s.split('-')
            .next()
            .unwrap_or("0")
            .parse::<u64>()
            .unwrap_or(0)
    });
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

fn validate_sha256_hex(expected: &str) -> Result<String, String> {
    let clean = expected.trim().to_ascii_lowercase();
    if clean.len() != 64 || !clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("missing valid 64-character SHA-256 digest".to_string());
    }
    Ok(clean)
}

pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<String, String> {
    let expected = validate_sha256_hex(expected_hex)?;
    let mut file = fs::File::open(path)
        .map_err(|e| format!("failed opening staged artifact {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("failed reading staged artifact {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    if actual != expected {
        return Err("package integrity verification failed".to_string());
    }
    Ok(actual)
}

fn canonical_payload_bytes(payload: &ReleaseManifestPayload) -> Result<Vec<u8>, String> {
    serde_json::to_vec(payload).map_err(|e| format!("manifest serialize failed: {e}"))
}

pub fn sign_manifest_payload(
    payload: ReleaseManifestPayload,
    seed_hex: &str,
) -> Result<SignedReleaseManifest, String> {
    let seed_bytes =
        hex::decode(seed_hex.trim()).map_err(|e| format!("invalid signing seed hex: {e}"))?;
    let seed_arr: [u8; 32] = seed_bytes
        .try_into()
        .map_err(|_| "Ed25519 signing seed must be 32 bytes".to_string())?;
    let signing_key = SigningKey::from_bytes(&seed_arr);
    let verifying_key = signing_key.verifying_key();
    let payload_bytes = canonical_payload_bytes(&payload)?;
    let payload_sha256 = sha256_hex(&payload_bytes);
    let sig = signing_key.sign(&payload_bytes);
    Ok(SignedReleaseManifest {
        payload,
        payload_sha256,
        ed25519_pubkey_hex: hex::encode(verifying_key.to_bytes()),
        ed25519_signature_hex: hex::encode(sig.to_bytes()),
    })
}

pub fn verify_signed_manifest(
    manifest: &SignedReleaseManifest,
    expected_pubkey_hex: &str,
) -> Result<bool, String> {
    let pub_bytes = hex::decode(expected_pubkey_hex.trim())
        .map_err(|e| format!("invalid verifying key hex: {e}"))?;
    let pub_arr: [u8; 32] = pub_bytes
        .try_into()
        .map_err(|_| "verifying key must be 32 bytes".to_string())?;
    let vk = VerifyingKey::from_bytes(&pub_arr)
        .map_err(|e| format!("invalid verifying key bytes: {e}"))?;
    let payload_bytes = canonical_payload_bytes(&manifest.payload)?;
    let computed_sha = sha256_hex(&payload_bytes);
    if computed_sha != manifest.payload_sha256.trim().to_ascii_lowercase() {
        return Err("manifest digest mismatch".to_string());
    }
    let sig_bytes = hex::decode(manifest.ed25519_signature_hex.trim())
        .map_err(|e| format!("invalid signature hex: {e}"))?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| "signature must be 64 bytes".to_string())?;
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(&payload_bytes, &sig)
        .map_err(|_| "release signature verification failed".to_string())?;
    Ok(true)
}

/// CLI helper: signs an unsigned `ReleaseManifestPayload` JSON file without printing the seed.
pub fn cli_sign_manifest(in_path: &Path, out_path: &Path, seed_hex: &str) -> Result<(), String> {
    let raw = fs::read_to_string(in_path)
        .map_err(|e| format!("read manifest payload {}: {e}", in_path.display()))?;
    let payload: ReleaseManifestPayload =
        serde_json::from_str(&raw).map_err(|e| format!("parse manifest payload JSON: {e}"))?;
    let signed = sign_manifest_payload(payload, seed_hex)?;
    let json_out = serde_json::to_string_pretty(&signed)
        .map_err(|e| format!("serialize signed manifest: {e}"))?;
    fs::write(out_path, json_out)
        .map_err(|e| format!("write signed manifest {}: {e}", out_path.display()))?;
    Ok(())
}

/// Non-destructive startup cleanup for obsolete V1 engine/model files and stale update staging.
/// NEVER removes `vault/secrets.enc`, `vault/vault.key`, `vault/ledger.sqlite3`, or `v2/`.
pub fn sweep_legacy_in_roots(
    exe_dir: Option<&Path>,
    sbta_user_root: &Path,
    current_version: &str,
) -> LegacySweepReport {
    let mut report = LegacySweepReport::default();
    let cur = parse_semver(current_version);

    let mut remove_file = |p: &Path| {
        if let Ok(meta) = fs::symlink_metadata(p) {
            if meta.file_type().is_file() || meta.file_type().is_symlink() {
                let len = meta.len();
                if fs::remove_file(p).is_ok() {
                    report.files_removed = report.files_removed.saturating_add(1);
                    report.bytes_freed = report.bytes_freed.saturating_add(len);
                }
            }
        }
    };

    // 1. Clean obsolete sibling V1 engine & `.old` swap binaries next to executable.
    if let Some(dir) = exe_dir {
        if is_dir_writable(dir) {
            for obsolete in [
                "sbta-infer",
                "sbta-infer.exe",
                "sbta-live.old",
                "sbta-live.exe.old",
                "sbta-live.new",
                "sbta-live.exe.new",
            ] {
                remove_file(&dir.join(obsolete));
            }
            let sibling_models = dir.join("models");
            for m in legacy_model_filenames() {
                remove_file(&sibling_models.join(m));
            }
            if sibling_models.is_dir() {
                let _ = fs::remove_dir(&sibling_models);
            }
        }
    }

    // 2. Clean obsolete multi-GB static models & old engine registry under `<sbta_user_root>`.
    let models_dir = sbta_user_root.join("models");
    for m in legacy_model_filenames() {
        remove_file(&models_dir.join(m));
    }
    if models_dir.is_dir() {
        let _ = fs::remove_dir(&models_dir);
    }

    // Remove only `infer_endpoint.json` inside `vault/`, strictly preserving secrets & ledger.
    remove_file(&sbta_user_root.join("vault").join("infer_endpoint.json"));

    // 3. Clean stale downloaded update folders (`updates/<ver>` where `ver <= current_version`).
    for upd_dir in [
        sbta_user_root.join("updates"),
        sbta_user_root.join("v2").join("updates"),
    ] {
        if let Ok(entries) = fs::read_dir(&upd_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name.bytes().next().is_some_and(|b| b.is_ascii_digit())
                    && parse_semver(name) <= cur
                {
                    let bytes = dir_size_bytes(&p);
                    if fs::remove_dir_all(&p).is_ok() {
                        report.files_removed = report.files_removed.saturating_add(1);
                        report.bytes_freed = report.bytes_freed.saturating_add(bytes);
                    }
                }
            }
        }
    }
    report
}

fn legacy_model_filenames() -> [&'static str; 6] {
    [
        "Nanbeige4.3-3B-Q4_K_M.gguf",
        "aras-ai-4b-q4_k_m.gguf",
        "aras-cmm-v1.bin",
        "aras-jepa-v1.bin",
        "aras-jepa-live.bin",
        "aras-core-v1.bin",
    ]
}

fn dir_size_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if let Ok(m) = fs::symlink_metadata(&p) {
                if m.file_type().is_file() {
                    total = total.saturating_add(m.len());
                } else if m.file_type().is_dir() {
                    total = total.saturating_add(dir_size_bytes(&p));
                }
            }
        }
    }
    total
}

/// Convenience wrapper invoked once during app startup.
pub fn sweep_legacy_v1_artifacts(data_dir: &Path) -> LegacySweepReport {
    let exe_dir = capture_current_exe_path()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let root = if data_dir.file_name().and_then(|n| n.to_str()) == Some("v2") {
        data_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(sbta_user_root_dir)
    } else {
        data_dir.to_path_buf()
    };
    sweep_legacy_in_roots(exe_dir.as_deref(), &root, APP_VERSION)
}

/// Isolated cryptographic + snapshot self-test invoked by `--apply-update-sim`.
pub fn run_isolated_update_simulation() -> Result<ApplyUpdateResult, String> {
    let tmp_dir = std::env::temp_dir().join(format!(
        "sbta_update_sim_{}_{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("mkdir sim dir: {e}"))?;
    let res = (|| -> Result<ApplyUpdateResult, String> {
        let mut seed = [0u8; 32];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut seed);
        let payload = ReleaseManifestPayload {
            app: "sbta-live".to_string(),
            version: "4.1.1".to_string(),
            published_at_iso: chrono::Utc::now().to_rfc3339(),
            notes: vec!["Verified update envelope".to_string()],
            artifacts: vec![],
        };
        let signed = sign_manifest_payload(payload, &hex::encode(seed))?;
        let ok = verify_signed_manifest(&signed, &signed.ed25519_pubkey_hex)?;
        let db = SqliteStore::open(&tmp_dir.join("sim.sqlite3")).map_err(|e| e.to_string())?;
        let bak_path = tmp_dir.join("sim.sqlite3.bak");
        let bytes = db
            .snapshot_sqlite_bytes(&tmp_dir.join("sim_vac.sqlite3"))
            .map_err(|e| e.to_string())?;
        fs::write(&bak_path, &bytes).map_err(|e| format!("write sim bak: {e}"))?;
        Ok(ApplyUpdateResult {
            ok: ok && !bytes.is_empty(),
            previous_version: APP_VERSION.to_string(),
            new_version: "4.1.1".to_string(),
            signature_verified: ok,
            backup_path: bak_path.display().to_string(),
            relaunch_required: false,
            install_mode: "simulate".to_string(),
            staged_artifact_path: String::new(),
        })
    })();
    let _ = fs::remove_dir_all(&tmp_dir);
    res
}

fn normalize_os_label(os: &str) -> &'static str {
    match os.trim().to_ascii_lowercase().as_str() {
        "macos" | "darwin" => "macos",
        "windows" | "win32" | "win64" => "windows",
        _ => "linux",
    }
}

fn normalize_arch_label(arch: &str) -> &'static str {
    match arch.trim().to_ascii_lowercase().as_str() {
        "aarch64" | "arm64" => "arm64",
        _ => "x64",
    }
}

fn is_tar_gz(a: &ReleaseArtifact) -> bool {
    a.format.eq_ignore_ascii_case("tar.gz") || a.name.to_ascii_lowercase().ends_with(".tar.gz")
}

fn is_deb(a: &ReleaseArtifact) -> bool {
    a.format.eq_ignore_ascii_case("deb") || a.name.to_ascii_lowercase().ends_with(".deb")
}

fn is_exe(a: &ReleaseArtifact) -> bool {
    a.format.eq_ignore_ascii_case("exe") || a.name.to_ascii_lowercase().ends_with(".exe")
}

fn is_dmg(a: &ReleaseArtifact) -> bool {
    a.format.eq_ignore_ascii_case("dmg") || a.name.to_ascii_lowercase().ends_with(".dmg")
}

pub fn select_artifact_for_platform<'a>(
    manifest: &'a ReleaseManifestPayload,
    os: &str,
    arch: &str,
    exe_writable: bool,
) -> Option<&'a ReleaseArtifact> {
    let norm_os = normalize_os_label(os);
    let norm_arch = normalize_arch_label(arch);
    if norm_os == "linux" && exe_writable {
        if let Some(tar) = manifest.artifacts.iter().find(|a| {
            normalize_os_label(&a.os) == "linux"
                && normalize_arch_label(&a.arch) == norm_arch
                && is_tar_gz(a)
        }) {
            return Some(tar);
        }
    }
    manifest
        .artifacts
        .iter()
        .find(|a| {
            normalize_os_label(&a.os) == norm_os && normalize_arch_label(&a.arch) == norm_arch
        })
        .or_else(|| {
            if norm_os == "windows" {
                manifest
                    .artifacts
                    .iter()
                    .find(|a| normalize_os_label(&a.os) == "windows")
            } else {
                None
            }
        })
}

fn pkexec_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        ["/usr/bin/pkexec", "/bin/pkexec", "/usr/local/bin/pkexec"]
            .iter()
            .any(|p| Path::new(p).is_file())
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[allow(dead_code)]
fn detect_macos_app_bundle(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    if macos.file_name().and_then(|n| n.to_str()) != Some("MacOS") {
        return None;
    }
    let contents = macos.parent()?;
    if contents.file_name().and_then(|n| n.to_str()) != Some("Contents") {
        return None;
    }
    let bundle = contents.parent()?;
    if bundle.file_name().and_then(|n| n.to_str())?.ends_with(".app") {
        Some(bundle.to_path_buf())
    } else {
        None
    }
}

fn current_exe_writable() -> bool {
    capture_current_exe_path()
        .ok()
        .and_then(|p| p.parent().map(is_dir_writable))
        .unwrap_or(false)
}

fn determine_install_mode(art: &ReleaseArtifact, os: &str, exe_writable: bool) -> &'static str {
    let norm_os = normalize_os_label(os);
    if norm_os == "linux" && exe_writable && is_tar_gz(art) {
        "atomic_swap"
    } else if norm_os == "linux" && is_deb(art) && pkexec_available() {
        "linux_deb_pkexec"
    } else if norm_os == "windows" && is_exe(art) {
        "windows_silent_upgrade"
    } else if norm_os == "macos"
        && is_dmg(art)
        && capture_current_exe_path()
            .ok()
            .and_then(|p| detect_macos_app_bundle(&p))
            .and_then(|b| b.parent().map(is_dir_writable))
            .unwrap_or(false)
    {
        "macos_bundle_swap"
    } else {
        "system_package"
    }
}

fn get_meta_str(store: &SqliteStore, key: &str, default: &str) -> String {
    store
        .get_kv(key)
        .ok()
        .flatten()
        .and_then(|v| v.as_str().map(ToString::to_string))
        .unwrap_or_else(|| default.to_string())
}

fn set_meta_str(store: &SqliteStore, key: &str, val: &str) {
    let _ = store.set_kv(key, &Value::String(val.to_string()));
}

fn clear_staged_meta(store: &SqliteStore) {
    set_meta_str(store, "upd_staged_version", "");
    set_meta_str(store, "upd_staged_artifact_path", "");
    set_meta_str(store, "upd_staged_install_mode", "");
}

fn extract_origin(url: &str) -> Option<String> {
    let end = url.find("://")?;
    let rest = &url[end + 3..];
    let auth_end = rest.find('/').unwrap_or(rest.len());
    let auth = &rest[..auth_end];
    if auth.is_empty() {
        None
    } else {
        Some(format!("{}://{}", &url[..end], auth))
    }
}

fn resolve_artifact_url(art_url: &str, manifest_url: &str) -> String {
    let t = art_url.trim();
    if t.starts_with("https://") || t.starts_with("http://") {
        return t.to_string();
    }
    let origin =
        extract_origin(manifest_url).unwrap_or_else(|| "https://www.proaras.app".to_string());
    if t.starts_with('/') {
        format!("{origin}{t}")
    } else {
        format!("{origin}/{t}")
    }
}

fn sanitize_segment(raw: &str, label: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty()
        || t == "."
        || t == ".."
        || t.starts_with('.')
        || t.contains("..")
        || !t
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
    {
        return Err(format!("invalid {label} in release manifest"));
    }
    Ok(t.to_string())
}

fn build_http_client(timeout_secs: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .user_agent(format!("SBTADesktop/{APP_VERSION}"))
        .build()
        .map_err(|e| format!("failed creating update HTTP client: {e}"))
}

fn load_cached_manifest(
    store: &SqliteStore,
    allow_local_update_test: bool,
) -> Result<SignedReleaseManifest, String> {
    let raw = get_meta_str(store, "upd_signed_manifest_json", "");
    if raw.trim().is_empty() {
        return Err("No update check has completed yet. Select Check for Updates first.".to_string());
    }
    let signed: SignedReleaseManifest =
        serde_json::from_str(&raw).map_err(|e| format!("cached manifest invalid: {e}"))?;
    verify_signed_manifest(&signed, &active_verifying_key_hex(allow_local_update_test))?;
    Ok(signed)
}

pub fn get_update_status(store: &SqliteStore) -> UpdateStatusView {
    let current = APP_VERSION.to_string();
    let cur_sem = parse_semver(APP_VERSION);
    let mut latest = get_meta_str(store, "upd_latest_version", &current);
    if latest.trim().is_empty() || parse_semver(&latest) < cur_sem {
        set_meta_str(store, "upd_latest_version", APP_VERSION);
        latest = current.clone();
    }
    let verified = get_meta_str(store, "upd_manifest_verified", "true") == "true";
    let last_backup_path = get_meta_str(store, "upd_last_backup_path", "");
    let notes_raw = get_meta_str(store, "upd_release_notes", "");
    let changelog: Vec<String> = if notes_raw.trim().is_empty() {
        vec![format!(
            "Running SBTA v{current}. Select Check for Updates to check for a newer release."
        )]
    } else {
        notes_raw.lines().map(ToString::to_string).collect()
    };
    let recommended_download_url = get_meta_str(
        store,
        "upd_artifact_url",
        "https://www.proaras.app/products/sbta",
    );
    let recommended_filename = get_meta_str(store, "upd_artifact_name", "");
    let size_hint = get_meta_str(store, "upd_artifact_size", "0")
        .parse::<u64>()
        .unwrap_or(0);
    let mut staged_ver = get_meta_str(store, "upd_staged_version", "");
    let mut staged_path = get_meta_str(store, "upd_staged_artifact_path", "");
    let mut staged_mode = get_meta_str(store, "upd_staged_install_mode", "");
    if !staged_ver.trim().is_empty() && parse_semver(&staged_ver) <= cur_sem {
        clear_staged_meta(store);
        staged_ver.clear();
        staged_path.clear();
        staged_mode.clear();
    } else if staged_ver.trim().is_empty()
        && (!staged_path.trim().is_empty() || !staged_mode.trim().is_empty())
    {
        clear_staged_meta(store);
        staged_path.clear();
        staged_mode.clear();
    }

    let dl = read_download_state();
    let ready = !dl.downloading
        && !staged_ver.trim().is_empty()
        && parse_semver(&staged_ver) > cur_sem
        && !staged_path.trim().is_empty()
        && Path::new(&staged_path).is_file();

    let (downloaded_bytes, total_bytes, pct) = if dl.downloading {
        let tot = if dl.total_bytes > 0 {
            dl.total_bytes
        } else {
            size_hint
        };
        let p = if tot == 0 {
            0.0
        } else {
            ((dl.downloaded_bytes as f64 / tot as f64) * 1000.0)
                .clamp(0.0, 1000.0)
                .round()
                / 10.0
        };
        (dl.downloaded_bytes, tot, p)
    } else if ready {
        let sz = fs::metadata(&staged_path).map(|m| m.len()).unwrap_or(size_hint);
        (sz, sz, 100.0)
    } else {
        (0, size_hint, 0.0)
    };

    UpdateStatusView {
        ok: true,
        update_available: parse_semver(&latest) > parse_semver(&current),
        current_version: current,
        latest_version: latest,
        manifest_verified: verified,
        last_backup_path,
        changelog,
        recommended_download_url,
        recommended_filename,
        downloading: dl.downloading,
        download_progress_pct: pct,
        downloaded_bytes,
        total_bytes,
        ready_to_install: ready,
        staged_version: if ready { staged_ver } else { String::new() },
        install_mode: if ready && !staged_mode.is_empty() {
            staged_mode
        } else {
            "automatic".to_string()
        },
        last_error: dl.last_error,
    }
}

pub async fn check_release_manifest(
    store_arc: Arc<Mutex<SqliteStore>>,
    allow_local_update_test: bool,
) -> UpdateStatusView {
    let url = active_release_manifest_url(allow_local_update_test);
    let pubkey = active_verifying_key_hex(allow_local_update_test);
    let fetched: Result<SignedReleaseManifest, String> = async {
        let client = build_http_client(12)?;
        let resp = client
            .get(&url)
            .send()
            .await
            .map_err(|_| "Could not reach the update server. Check your internet connection.".to_string())?;
        if !resp.status().is_success() {
            return Err(format!(
                "Update server returned status {}. Please try again later.",
                resp.status().as_u16()
            ));
        }
        let signed = resp
            .json::<SignedReleaseManifest>()
            .await
            .map_err(|_| "Update server returned an unexpected response.".to_string())?;
        verify_signed_manifest(&signed, &pubkey)?;
        Ok(signed)
    }
    .await;

    let Ok(store) = store_arc.lock() else {
        let mut fallback = UpdateStatusView {
            ok: false,
            current_version: APP_VERSION.to_string(),
            latest_version: APP_VERSION.to_string(),
            update_available: false,
            manifest_verified: false,
            last_backup_path: String::new(),
            changelog: vec![],
            recommended_download_url: String::new(),
            recommended_filename: String::new(),
            downloading: false,
            download_progress_pct: 0.0,
            downloaded_bytes: 0,
            total_bytes: 0,
            ready_to_install: false,
            staged_version: String::new(),
            install_mode: String::new(),
            last_error: "Update store unavailable.".to_string(),
        };
        fallback.ok = false;
        return fallback;
    };

    match fetched {
        Ok(signed) => {
            if let Ok(raw) = serde_json::to_string(&signed) {
                set_meta_str(&store, "upd_signed_manifest_json", &raw);
            }
            set_meta_str(&store, "upd_latest_version", &signed.payload.version);
            set_meta_str(&store, "upd_manifest_verified", "true");
            set_meta_str(
                &store,
                "upd_release_notes",
                &signed.payload.notes.join("\n"),
            );
            if let Some(art) = select_artifact_for_platform(
                &signed.payload,
                std::env::consts::OS,
                std::env::consts::ARCH,
                current_exe_writable(),
            ) {
                let full_url = resolve_artifact_url(&art.url, &url);
                set_meta_str(&store, "upd_artifact_url", &full_url);
                set_meta_str(&store, "upd_artifact_name", &art.name);
                set_meta_str(&store, "upd_artifact_size", &art.size_bytes.to_string());
                set_meta_str(&store, "upd_artifact_sha256", &art.sha256);
            }
            set_download_state(|s| {
                if !s.downloading {
                    s.last_error.clear();
                }
            });
        }
        Err(err) => {
            set_meta_str(&store, "upd_manifest_verified", "false");
            if err.contains("signature") || err.contains("digest") {
                set_meta_str(&store, "upd_signed_manifest_json", "");
            }
            set_download_state(|s| {
                if !s.downloading {
                    s.last_error = err;
                }
            });
        }
    }
    get_update_status(&store)
}

fn validate_tar_listing(listing: &str) -> Result<(), String> {
    let mut count = 0usize;
    for line in listing.lines() {
        let entry = line.trim();
        if entry.is_empty() {
            continue;
        }
        count += 1;
        if entry.starts_with('/') || entry.starts_with('\\') {
            return Err("update archive rejected: absolute path entry".to_string());
        }
        for comp in Path::new(entry).components() {
            if matches!(
                comp,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            ) {
                return Err("update archive rejected: path traversal entry".to_string());
            }
        }
    }
    if count == 0 {
        return Err("update archive is empty".to_string());
    }
    Ok(())
}

fn extract_tar_live_binary(archive: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    let list = Command::new("tar")
        .arg("-tzf")
        .arg(archive)
        .output()
        .map_err(|e| format!("tar inspect failed: {e}"))?;
    if !list.status.success() {
        return Err("could not inspect update archive".to_string());
    }
    let listing = String::from_utf8(list.stdout)
        .map_err(|_| "update archive contains invalid path encoding".to_string())?;
    validate_tar_listing(&listing)?;

    if dest_dir.exists() {
        let _ = fs::remove_dir_all(dest_dir);
    }
    fs::create_dir_all(dest_dir).map_err(|e| format!("mkdir extract dir: {e}"))?;
    let ext = Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(dest_dir)
        .output()
        .map_err(|e| format!("tar extract failed: {e}"))?;
    if !ext.status.success() {
        let _ = fs::remove_dir_all(dest_dir);
        return Err("could not extract update archive".to_string());
    }

    let root = dest_dir
        .canonicalize()
        .map_err(|e| format!("canonicalize extract dir: {e}"))?;
    let mut q: VecDeque<(PathBuf, usize)> = VecDeque::new();
    q.push_back((dest_dir.to_path_buf(), 0));
    while let Some((dir, depth)) = q.pop_front() {
        if depth > 4 {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            let p = ent.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.file_type().is_dir() {
                q.push_back((p, depth + 1));
            } else if meta.file_type().is_file() {
                if let Ok(canon) = p.canonicalize() {
                    if canon.starts_with(&root)
                        && canon.file_name().and_then(|n| n.to_str()) == Some("sbta-live")
                    {
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::PermissionsExt;
                            let _ = fs::set_permissions(&canon, fs::Permissions::from_mode(0o755));
                        }
                        return Ok(canon);
                    }
                }
            }
        }
    }
    Err("verified update archive is missing sbta-live executable".to_string())
}

pub fn start_update_download(
    data_dir: PathBuf,
    store_arc: Arc<Mutex<SqliteStore>>,
    allow_local_update_test: bool,
) -> Result<UpdateStatusView, String> {
    if read_download_state().downloading {
        let store = store_arc
            .lock()
            .map_err(|_| "store lock unavailable".to_string())?;
        return Ok(get_update_status(&store));
    }

    let (target_ver, dl_url, expected_sha, expected_size, part_path, final_path, install_mode) = {
        let store = store_arc
            .lock()
            .map_err(|_| "store lock unavailable".to_string())?;
        let signed = load_cached_manifest(&store, allow_local_update_test)?;
        if parse_semver(&signed.payload.version) <= parse_semver(APP_VERSION) {
            clear_staged_meta(&store);
            return Err("SBTA is already up to date.".to_string());
        }
        let exe_writable = current_exe_writable();
        let art = select_artifact_for_platform(
            &signed.payload,
            std::env::consts::OS,
            std::env::consts::ARCH,
            exe_writable,
        )
        .ok_or_else(|| "No compatible installer found for this device.".to_string())?;
        let sha = validate_sha256_hex(&art.sha256)?;
        let safe_ver = sanitize_segment(&signed.payload.version, "version")?;
        let safe_name = sanitize_segment(&art.name, "filename")?;
        let manifest_url = active_release_manifest_url(allow_local_update_test);
        let target_ver = signed.payload.version.clone();
        let art_url = art.url.clone();
        let art_size = art.size_bytes;
        let mode = determine_install_mode(art, std::env::consts::OS, exe_writable);
        let dl_url = resolve_artifact_url(&art_url, &manifest_url);
        let vdir = updates_root_dir(&data_dir).join(safe_ver);
        (
            target_ver,
            dl_url,
            sha,
            art_size,
            vdir.join(format!("{safe_name}.part")),
            vdir.join(&safe_name),
            mode,
        )
    };

    {
        let mut g = download_state_lock()
            .lock()
            .map_err(|_| "download state poisoned".to_string())?;
        if g.downloading {
            drop(g);
            let store = store_arc
                .lock()
                .map_err(|_| "store lock unavailable".to_string())?;
            return Ok(get_update_status(&store));
        }
        g.downloading = true;
        g.downloaded_bytes = 0;
        g.total_bytes = expected_size;
        g.target_version = target_ver.clone();
        g.last_error.clear();
    }

    let store_bg = Arc::clone(&store_arc);
    tokio::spawn(async move {
        let outcome: Result<u64, String> = async {
            if let Some(parent) = part_path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("mkdir updates dir: {e}"))?;
            }
            let _ = fs::remove_file(&part_path);
            let client = build_http_client(600)?;
            let mut resp = client
                .get(&dl_url)
                .send()
                .await
                .map_err(|e| format!("download failed: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("update server returned HTTP {}", resp.status().as_u16()));
            }
            let tot = resp.content_length().filter(|&n| n > 0).unwrap_or(expected_size);
            set_download_state(|s| s.total_bytes = tot);

            let mut file = fs::File::create(&part_path)
                .map_err(|e| format!("create partial update file: {e}"))?;
            let mut hasher = Sha256::new();
            let mut written = 0u64;
            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|e| format!("download stream interrupted: {e}"))?
            {
                file.write_all(&chunk)
                    .map_err(|e| format!("disk write failed: {e}"))?;
                hasher.update(&chunk);
                written = written.saturating_add(chunk.len() as u64);
                set_download_state(|s| {
                    s.downloaded_bytes = written;
                    if s.total_bytes < written {
                        s.total_bytes = written;
                    }
                });
            }
            file.flush().map_err(|e| format!("flush failed: {e}"))?;
            let _ = file.sync_all();
            drop(file);

            let actual = hex::encode(hasher.finalize());
            if actual != expected_sha {
                let _ = fs::remove_file(&part_path);
                return Err("Downloaded update failed verification and was discarded.".to_string());
            }
            let _ = fs::remove_file(&final_path);
            fs::rename(&part_path, &final_path)
                .map_err(|e| format!("finalize update file failed: {e}"))?;

            if let Ok(store) = store_bg.lock() {
                set_meta_str(&store, "upd_staged_version", &target_ver);
                set_meta_str(
                    &store,
                    "upd_staged_artifact_path",
                    &final_path.display().to_string(),
                );
                set_meta_str(&store, "upd_staged_install_mode", install_mode);
            }
            Ok(written)
        }
        .await;

        match outcome {
            Ok(written) => set_download_state(|s| {
                s.downloading = false;
                s.downloaded_bytes = written;
                s.total_bytes = written;
                s.last_error.clear();
            }),
            Err(err) => {
                let _ = fs::remove_file(&part_path);
                set_download_state(|s| {
                    s.downloading = false;
                    s.downloaded_bytes = 0;
                    s.last_error = err;
                });
            }
        }
    });

    let store = store_arc
        .lock()
        .map_err(|_| "store lock unavailable".to_string())?;
    Ok(get_update_status(&store))
}

fn atomic_replace_binary(src: &Path, dst: &Path) -> Result<(), String> {
    let fname = dst
        .file_name()
        .ok_or_else(|| format!("target has no filename: {}", dst.display()))?;
    let mut new_name = fname.to_os_string();
    new_name.push(".new");
    let swap_tmp = dst.with_file_name(new_name);
    let _ = fs::remove_file(&swap_tmp);
    fs::copy(src, &swap_tmp).map_err(|e| format!("stage swap failed: {e}"))?;
    if let Ok(f) = fs::File::open(&swap_tmp) {
        let _ = f.sync_all();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&swap_tmp, fs::Permissions::from_mode(0o755));
    }
    fs::rename(&swap_tmp, dst).map_err(|e| {
        let _ = fs::remove_file(&swap_tmp);
        format!("atomic swap failed: {e}")
    })?;
    Ok(())
}

pub fn install_staged_update(
    data_dir: &Path,
    store: &SqliteStore,
    aras: &Aras,
    allow_local_update_test: bool,
    override_target_exe: Option<&Path>,
) -> Result<(ApplyUpdateResult, Option<RelaunchPlan>), String> {
    if read_download_state().downloading {
        return Err("An update download is still in progress.".to_string());
    }
    let signed = load_cached_manifest(store, allow_local_update_test)?;
    let target_ver = signed.payload.version.clone();
    if parse_semver(&target_ver) <= parse_semver(APP_VERSION) {
        clear_staged_meta(store);
        return Err("SBTA is already up to date.".to_string());
    }
    let staged_ver = get_meta_str(store, "upd_staged_version", "");
    let staged_str = get_meta_str(store, "upd_staged_artifact_path", "");
    if staged_ver != target_ver || staged_str.trim().is_empty() {
        return Err("Download the update first before installing.".to_string());
    }
    let staged_path = PathBuf::from(&staged_str);
    if !staged_path.is_file() {
        return Err("Staged update file is missing. Download again.".to_string());
    }

    let exe_writable = if override_target_exe.is_some() {
        true
    } else {
        current_exe_writable()
    };
    let art = select_artifact_for_platform(
        &signed.payload,
        std::env::consts::OS,
        std::env::consts::ARCH,
        exe_writable,
    )
    .ok_or_else(|| "No matching artifact found in verified manifest.".to_string())?;
    verify_file_sha256(&staged_path, &art.sha256)?;

    // Save pre-update SQLite + ARASCFI2 slab snapshots before mutating anything.
    let backup_dir = data_dir.join("backups").join(format!("pre-{}", now_unix_ms()));
    fs::create_dir_all(&backup_dir).map_err(|e| format!("mkdir backup dir: {e}"))?;
    let db_bak_path = backup_dir.join("sbta_v2.sqlite3.bak");
    let db_bytes = store
        .snapshot_sqlite_bytes(&backup_dir.join("tmp_vac.sqlite3"))
        .map_err(|e| e.to_string())?;
    fs::write(&db_bak_path, &db_bytes).map_err(|e| format!("write pre-update db bak: {e}"))?;
    let _ = aras.save_slab(&backup_dir.join("aras_core.slab.bak"));
    set_meta_str(store, "upd_last_backup_path", &db_bak_path.display().to_string());

    let mode = if override_target_exe.is_some() && is_tar_gz(art) {
        "atomic_swap"
    } else {
        determine_install_mode(art, std::env::consts::OS, exe_writable)
    };

    let mut plan: Option<RelaunchPlan> = None;
    let mut deferred_artifact = String::new();
    match mode {
        "atomic_swap" => {
            let ext_dir = staged_path
                .parent()
                .unwrap_or(data_dir)
                .join("extracted");
            let new_bin = extract_tar_live_binary(&staged_path, &ext_dir)?;
            let target_exe = match override_target_exe {
                Some(p) => p.to_path_buf(),
                None => capture_current_exe_path()?,
            };
            atomic_replace_binary(&new_bin, &target_exe)?;
            clear_staged_meta(store);
            plan = Some(RelaunchPlan::SelfRelaunch);
        }
        "linux_deb_pkexec" => {
            deferred_artifact = staged_path.display().to_string();
            plan = Some(RelaunchPlan::LinuxDebPkexec(staged_path));
        }
        "windows_silent_upgrade" => {
            deferred_artifact = staged_path.display().to_string();
            plan = Some(RelaunchPlan::WindowsSilentInstaller(staged_path));
        }
        "macos_bundle_swap" => {
            #[cfg(target_os = "macos")]
            {
                let cur_exe = capture_current_exe_path()?;
                let bundle = detect_macos_app_bundle(&cur_exe)
                    .ok_or_else(|| "SBTA.app bundle not detected".to_string())?;
                apply_macos_dmg_swap(&staged_path, &bundle)?;
                clear_staged_meta(store);
                plan = Some(RelaunchPlan::MacosAppBundleRelaunch);
            }
            #[cfg(not(target_os = "macos"))]
            {
                open_with_os_installer(&staged_path)?;
            }
        }
        _ => {
            open_with_os_installer(&staged_path)?;
        }
    }
    clear_staged_meta(store);

    Ok((
        ApplyUpdateResult {
            ok: true,
            previous_version: APP_VERSION.to_string(),
            new_version: target_ver,
            signature_verified: true,
            backup_path: db_bak_path.display().to_string(),
            relaunch_required: plan.is_some(),
            install_mode: mode.to_string(),
            staged_artifact_path: deferred_artifact,
        },
        plan,
    ))
}

#[cfg(target_os = "macos")]
fn apply_macos_dmg_swap(dmg_path: &Path, target_bundle: &Path) -> Result<(), String> {
    let mount = std::env::temp_dir().join(format!(
        "sbta-dmg-mnt-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    fs::create_dir_all(&mount).map_err(|e| format!("mkdir dmg mount: {e}"))?;
    let attach = Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mount)
        .arg(dmg_path)
        .output()
        .map_err(|e| format!("hdiutil attach failed: {e}"))?;
    if !attach.status.success() {
        let _ = fs::remove_dir_all(&mount);
        return Err("could not mount verified macOS update image".to_string());
    }
    let res = (|| -> Result<(), String> {
        let src_app = mount.join("SBTA.app");
        if !src_app.is_dir() {
            return Err("verified image is missing SBTA.app".to_string());
        }
        let parent = target_bundle
            .parent()
            .ok_or_else(|| "cannot determine SBTA.app parent".to_string())?;
        let new_app = parent.join("SBTA.app.new");
        let old_app = parent.join("SBTA.app.old");
        let _ = fs::remove_dir_all(&new_app);
        let _ = fs::remove_dir_all(&old_app);
        let st = Command::new("ditto")
            .arg(&src_app)
            .arg(&new_app)
            .status()
            .map_err(|e| format!("ditto failed: {e}"))?;
        if !st.success() {
            let _ = fs::remove_dir_all(&new_app);
            return Err("failed copying SBTA.app bundle".to_string());
        }
        fs::rename(target_bundle, &old_app)
            .map_err(|e| format!("moving previous SBTA.app failed: {e}"))?;
        if let Err(e) = fs::rename(&new_app, target_bundle) {
            let _ = fs::rename(&old_app, target_bundle);
            let _ = fs::remove_dir_all(&new_app);
            return Err(format!("activating SBTA.app failed: {e}"));
        }
        let _ = fs::remove_dir_all(&old_app);
        Ok(())
    })();
    let _ = Command::new("hdiutil")
        .args(["detach", "-force"])
        .arg(&mount)
        .output();
    let _ = fs::remove_dir_all(&mount);
    res
}

fn open_with_os_installer(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("open installer failed: {e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .spawn()
            .map_err(|e| format!("launch installer failed: {e}"))?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("open package failed: {e}"))?;
        Ok(())
    }
}

pub fn schedule_relaunch(data_dir: PathBuf, plan: RelaunchPlan) {
    let exe_path = capture_current_exe_path().ok();
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let upd_dir = updates_root_dir(&data_dir);
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(450)).await;
        if spawn_detached_relaunch(&upd_dir, &plan, exe_path.as_deref(), &args).is_ok() {
            std::process::exit(0);
        }
    });
}

fn spawn_detached_relaunch(
    updates_dir: &Path,
    plan: &RelaunchPlan,
    exe_path: Option<&Path>,
    args: &[std::ffi::OsString],
) -> Result<(), String> {
    let _ = fs::create_dir_all(updates_dir);
    let old_pid = std::process::id();

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        let target_exe = exe_path.ok_or_else(|| "exe path missing".to_string())?;
        let install_dir = target_exe.parent().unwrap_or(Path::new("."));
        let setup_opt = match plan {
            RelaunchPlan::WindowsSilentInstaller(p) => Some(p.as_path()),
            _ => None,
        };
        let q = |p: &Path| p.display().to_string().replace('\'', "''");
        let scope = if is_dir_writable(install_dir) {
            "/CURRENTUSER"
        } else {
            "/ALLUSERS"
        };
        let verb = if is_dir_writable(install_dir) {
            ""
        } else {
            " -Verb RunAs"
        };
        let mut ps = format!(
            "$ErrorActionPreference = 'Continue'\r\n\
             Wait-Process -Id {old_pid} -Timeout 20 -ErrorAction SilentlyContinue\r\n\
             Start-Sleep -Milliseconds 600\r\n"
        );
        if let Some(setup) = setup_opt {
            ps.push_str(&format!(
                "Unblock-File -LiteralPath '{}' -ErrorAction SilentlyContinue\r\n\
                 Start-Process -FilePath '{}' -ArgumentList '/SILENT','/NORESTART','/CLOSEAPPLICATIONS','/FORCECLOSEAPPLICATIONS','/SP-','{scope}','/DIR=\"{}\"' -Wait{verb}\r\n",
                q(setup),
                q(setup),
                q(install_dir)
            ));
        }
        ps.push_str(&format!(
            "if (Test-Path -LiteralPath '{}') {{ Start-Process -FilePath '{}' -WorkingDirectory '{}' }}\r\n",
            q(target_exe),
            q(target_exe),
            q(install_dir)
        ));
        let script = updates_dir.join("apply-update.ps1");
        let mut bytes = Vec::with_capacity(ps.len() + 3);
        bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        bytes.extend_from_slice(ps.as_bytes());
        fs::write(&script, bytes).map_err(|e| format!("write ps1 failed: {e}"))?;
        Command::new("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"])
            .arg(&script)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0000_0200 | 0x0800_0000)
            .spawn()
            .map_err(|e| format!("spawn ps1 failed: {e}"))?;
        let _ = args;
        return Ok(());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Stdio;
        let exe = exe_path.ok_or_else(|| "exe path missing".to_string())?;
        let mut body = String::from(
            "#!/bin/sh\nset -u\npid=$1\nshift\n\
             n=0\nwhile kill -0 \"$pid\" 2>/dev/null && [ \"$n\" -lt 150 ]; do sleep 0.1; n=$((n+1)); done\nsleep 0.2\n",
        );
        let mut argv: Vec<std::ffi::OsString> = vec![old_pid.to_string().into()];
        match plan {
            RelaunchPlan::LinuxDebPkexec(deb) => {
                body.push_str("deb=$1\nshift\npkexec dpkg -i \"$deb\" || true\nexec \"$@\"\n");
                argv.push(deb.as_os_str().to_os_string());
                argv.push(exe.as_os_str().to_os_string());
                argv.extend(args.iter().cloned());
            }
            RelaunchPlan::MacosAppBundleRelaunch => {
                #[cfg(target_os = "macos")]
                let bundle = detect_macos_app_bundle(exe)
                    .unwrap_or_else(|| PathBuf::from("/Applications/SBTA.app"));
                #[cfg(not(target_os = "macos"))]
                let bundle = PathBuf::from("/Applications/SBTA.app");
                body.push_str("app=$1\nshift\nxattr -dr com.apple.quarantine \"$app\" 2>/dev/null || true\nopen -n \"$app\" || exec \"$@\"\n");
                argv.push(bundle.into_os_string());
                argv.push(exe.as_os_str().to_os_string());
                argv.extend(args.iter().cloned());
            }
            _ => {
                body.push_str("exec \"$@\"\n");
                argv.push(exe.as_os_str().to_os_string());
                argv.extend(args.iter().cloned());
            }
        }
        let script = updates_dir.join("apply-update.sh");
        fs::write(&script, body).map_err(|e| format!("write relaunch script: {e}"))?;
        let _ = fs::set_permissions(&script, fs::Permissions::from_mode(0o700));
        Command::new("setsid")
            .arg("-f")
            .arg("/bin/sh")
            .arg(&script)
            .args(&argv)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .or_else(|_| {
                Command::new("/bin/sh")
                    .arg("-c")
                    .arg("nohup /bin/sh \"$@\" </dev/null >/dev/null 2>&1 &")
                    .arg("_")
                    .arg(&script)
                    .args(&argv)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
            })
            .map_err(|e| format!("spawn relaunch helper failed: {e}"))?;
        Ok(())
    }
}

pub fn status_json_value(view: &UpdateStatusView) -> Value {
    serde_json::to_value(view).unwrap_or_else(|_| json!({ "ok": false }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sbta_aras::ArasConfig;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn test_payload(ver: &str) -> ReleaseManifestPayload {
        ReleaseManifestPayload {
            app: "sbta-live".to_string(),
            version: ver.to_string(),
            published_at_iso: "2026-12-31T00:00:00Z".to_string(),
            notes: vec!["New release".to_string()],
            artifacts: vec![
                ReleaseArtifact {
                    name: format!("sbta_{ver}_amd64.deb"),
                    os: "linux".to_string(),
                    arch: "x64".to_string(),
                    format: "deb".to_string(),
                    size_bytes: 100,
                    sha256: "a".repeat(64),
                    url: format!("/downloads/sbta_{ver}_amd64.deb"),
                },
                ReleaseArtifact {
                    name: "sbta-linux-x64.tar.gz".to_string(),
                    os: "linux".to_string(),
                    arch: "x64".to_string(),
                    format: "tar.gz".to_string(),
                    size_bytes: 100,
                    sha256: "b".repeat(64),
                    url: "/downloads/sbta-linux-x64.tar.gz".to_string(),
                },
                ReleaseArtifact {
                    name: format!("SBTA-{ver}-Windows-x64-Setup.exe"),
                    os: "windows".to_string(),
                    arch: "x64".to_string(),
                    format: "exe".to_string(),
                    size_bytes: 100,
                    sha256: "c".repeat(64),
                    url: format!("/downloads/SBTA-{ver}-Windows-x64-Setup.exe"),
                },
                ReleaseArtifact {
                    name: format!("SBTA-{ver}-macOS-arm64.dmg"),
                    os: "macos".to_string(),
                    arch: "arm64".to_string(),
                    format: "dmg".to_string(),
                    size_bytes: 100,
                    sha256: "d".repeat(64),
                    url: format!("/downloads/SBTA-{ver}-macOS-arm64.dmg"),
                },
            ],
        }
    }

    #[test]
    fn ed25519_sign_verify_and_tamper_reject() {
        let seed_hex = hex::encode([7u8; 32]);
        let mut signed = sign_manifest_payload(test_payload("4.0.0"), &seed_hex).expect("sign");
        assert!(verify_signed_manifest(&signed, &signed.ed25519_pubkey_hex).expect("verify"));
        signed.payload.version = "9.9.9".to_string();
        assert!(verify_signed_manifest(&signed, &signed.ed25519_pubkey_hex).is_err());
    }

    #[test]
    fn semver_and_platform_artifact_selection() {
        assert!(parse_semver("4.0.0") > parse_semver("3.6.0"));
        assert!(parse_semver("4.0.1") > parse_semver("4.0.0"));
        let p = test_payload("4.0.0");
        assert_eq!(
            select_artifact_for_platform(&p, "linux", "x86_64", true)
                .map(|a| a.format.as_str()),
            Some("tar.gz")
        );
        assert_eq!(
            select_artifact_for_platform(&p, "linux", "x86_64", false)
                .map(|a| a.format.as_str()),
            Some("deb")
        );
        assert_eq!(
            select_artifact_for_platform(&p, "windows", "aarch64", false)
                .map(|a| a.format.as_str()),
            Some("exe")
        );
        assert_eq!(
            select_artifact_for_platform(&p, "macos", "aarch64", false)
                .map(|a| a.format.as_str()),
            Some("dmg")
        );
    }

    #[test]
    fn legacy_sweep_deletes_obsolete_v1_files_and_preserves_vault() {
        let tmp = std::env::temp_dir().join(format!(
            "sbta_sweep_test_{}_{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let exe_dir = tmp.join("bin");
        let root = tmp.join("sbta");
        let _ = fs::create_dir_all(&exe_dir);
        let _ = fs::create_dir_all(root.join("models"));
        let _ = fs::create_dir_all(root.join("vault"));
        let _ = fs::create_dir_all(root.join("v2"));
        let _ = fs::create_dir_all(root.join("updates/3.6.0"));
        let _ = fs::create_dir_all(root.join("updates/4.1.0"));

        let _ = fs::write(exe_dir.join("sbta-infer"), b"old-engine");
        let _ = fs::write(exe_dir.join("sbta-live"), b"keep-live");
        let _ = fs::write(root.join("models/Nanbeige4.3-3B-Q4_K_M.gguf"), b"huge-gguf");
        let _ = fs::write(root.join("models/aras-cmm-v1.bin"), b"old-cmm");
        let _ = fs::write(root.join("vault/infer_endpoint.json"), b"{}");
        let _ = fs::write(root.join("vault/secrets.enc"), b"encrypted-secret");
        let _ = fs::write(root.join("vault/vault.key"), b"key");
        let _ = fs::write(root.join("vault/ledger.sqlite3"), b"db");
        let _ = fs::write(root.join("v2/sbta_v2.sqlite3"), b"v2db");
        let _ = fs::write(root.join("updates/3.6.0/old.deb"), b"stale");
        let _ = fs::write(root.join("updates/4.1.0/new.deb"), b"future");

        let rep = sweep_legacy_in_roots(Some(&exe_dir), &root, "4.0.0");
        assert!(rep.files_removed >= 5);
        assert!(!exe_dir.join("sbta-infer").exists());
        assert!(exe_dir.join("sbta-live").exists());
        assert!(!root.join("models/Nanbeige4.3-3B-Q4_K_M.gguf").exists());
        assert!(!root.join("models/aras-cmm-v1.bin").exists());
        assert!(!root.join("vault/infer_endpoint.json").exists());
        assert!(!root.join("updates/3.6.0").exists());
        assert!(root.join("updates/4.1.0").exists());
        assert!(root.join("vault/secrets.enc").exists());
        assert!(root.join("vault/vault.key").exists());
        assert!(root.join("vault/ledger.sqlite3").exists());
        assert!(root.join("v2/sbta_v2.sqlite3").exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn tar_traversal_rejected() {
        assert!(validate_tar_listing("sbta/sbta-live\n").is_ok());
        assert!(validate_tar_listing("../evil\n").is_err());
        assert!(validate_tar_listing("/etc/passwd\n").is_err());
    }

    #[test]
    fn same_or_older_manifest_clears_stale_staged_meta_and_rejects_redownload() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(APP_VERSION, "4.1.0");

        let tmp = std::env::temp_dir().join(format!(
            "sbta_upd_redl_test_{}_{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        fs::create_dir_all(&tmp).expect("mkdir tmp");
        let fake_pkg = tmp.join("sbta_4.1.0_amd64.deb");
        fs::write(&fake_pkg, b"dummy-pkg-bytes").expect("write dummy pkg");

        let store = SqliteStore::open_in_memory().expect("mem store");

        // 1. Stale 4.0.0 staged metadata + older latest version resets cleanly on 4.1.0 boot/status.
        set_meta_str(&store, "upd_latest_version", "4.0.0");
        set_meta_str(&store, "upd_staged_version", "4.0.0");
        set_meta_str(&store, "upd_staged_artifact_path", &fake_pkg.display().to_string());
        set_meta_str(&store, "upd_staged_install_mode", "atomic_swap");

        let st_old = get_update_status(&store);
        assert_eq!(st_old.current_version, "4.1.0");
        assert_eq!(st_old.latest_version, "4.1.0");
        assert!(!st_old.update_available);
        assert!(!st_old.ready_to_install);
        assert!(st_old.staged_version.is_empty());
        assert_eq!(get_meta_str(&store, "upd_latest_version", ""), "4.1.0");
        assert_eq!(get_meta_str(&store, "upd_staged_version", ""), "");
        assert_eq!(get_meta_str(&store, "upd_staged_artifact_path", ""), "");
        assert_eq!(get_meta_str(&store, "upd_staged_install_mode", ""), "");

        // 2. Stale 4.1.0 staged metadata against a 4.1.0 manifest reports no update and clears staged meta.
        let seed_hex = hex::encode([11u8; 32]);
        let signed_410 = sign_manifest_payload(test_payload("4.1.0"), &seed_hex).expect("sign 4.1.0");
        std::env::set_var("SBTA_UPDATE_PUBKEY_HEX", &signed_410.ed25519_pubkey_hex);
        set_meta_str(
            &store,
            "upd_signed_manifest_json",
            &serde_json::to_string(&signed_410).expect("json"),
        );
        set_meta_str(&store, "upd_latest_version", "4.1.0");
        set_meta_str(&store, "upd_manifest_verified", "true");
        set_meta_str(&store, "upd_staged_version", "4.1.0");
        set_meta_str(&store, "upd_staged_artifact_path", &fake_pkg.display().to_string());
        set_meta_str(&store, "upd_staged_install_mode", "linux_deb_pkexec");

        let st_same = get_update_status(&store);
        assert_eq!(st_same.current_version, "4.1.0");
        assert_eq!(st_same.latest_version, "4.1.0");
        assert!(!st_same.update_available);
        assert!(!st_same.ready_to_install);
        assert!(st_same.staged_version.is_empty());
        assert_eq!(get_meta_str(&store, "upd_staged_version", ""), "");
        assert_eq!(get_meta_str(&store, "upd_staged_artifact_path", ""), "");
        assert_eq!(get_meta_str(&store, "upd_staged_install_mode", ""), "");

        // 3. start_update_download rejects 4.1.0 manifest when running 4.1.0 and clears any staged meta.
        set_meta_str(&store, "upd_staged_version", "4.1.0");
        set_meta_str(&store, "upd_staged_artifact_path", &fake_pkg.display().to_string());
        set_meta_str(&store, "upd_staged_install_mode", "atomic_swap");
        let store_arc = Arc::new(Mutex::new(store));
        let dl_err = start_update_download(tmp.clone(), Arc::clone(&store_arc), true)
            .expect_err("must reject re-downloading 4.1.0");
        assert_eq!(dl_err, "SBTA is already up to date.");
        {
            let g = store_arc.lock().expect("lock");
            assert_eq!(get_meta_str(&g, "upd_staged_version", ""), "");
            assert_eq!(get_meta_str(&g, "upd_staged_artifact_path", ""), "");
            assert_eq!(get_meta_str(&g, "upd_staged_install_mode", ""), "");
        }

        // 4. Older manifest (4.0.0) is also rejected by start_update_download.
        let signed_400 = sign_manifest_payload(test_payload("4.0.0"), &seed_hex).expect("sign 4.0.0");
        {
            let g = store_arc.lock().expect("lock");
            set_meta_str(
                &g,
                "upd_signed_manifest_json",
                &serde_json::to_string(&signed_400).expect("json"),
            );
        }
        let dl_old_err = start_update_download(tmp.clone(), Arc::clone(&store_arc), true)
            .expect_err("must reject downloading older 4.0.0");
        assert_eq!(dl_old_err, "SBTA is already up to date.");

        // 5. install_staged_update also rejects 4.1.0 and clears staged meta on valid 4.2.0 swap.
        {
            let g = store_arc.lock().expect("lock");
            set_meta_str(
                &g,
                "upd_signed_manifest_json",
                &serde_json::to_string(&signed_410).expect("json"),
            );
            set_meta_str(&g, "upd_staged_version", "4.1.0");
            set_meta_str(&g, "upd_staged_artifact_path", &fake_pkg.display().to_string());
            let aras = Aras::new("upd-test", 10_000_000, ArasConfig::default(), 1_796_000_000_000);
            let inst_err = install_staged_update(&tmp, &g, &aras, true, None)
                .expect_err("must reject installing 4.1.0 on 4.1.0");
            assert_eq!(inst_err, "SBTA is already up to date.");
            assert_eq!(get_meta_str(&g, "upd_staged_version", ""), "");
        }

        std::env::remove_var("SBTA_UPDATE_PUBKEY_HEX");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn install_staged_update_clears_staged_meta_immediately() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!(
            "sbta_upd_inst_clear_{}_{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let pkg_stage = tmp.join("pkg_src");
        fs::create_dir_all(&pkg_stage).expect("mkdir pkg_src");
        fs::write(pkg_stage.join("sbta-live"), b"#!/bin/sh\necho 4.2.0\n").expect("write bin");
        let tar_path = tmp.join("sbta-linux-x64.tar.gz");
        let st = Command::new("tar")
            .args(["-C"])
            .arg(&tmp)
            .args(["-czf"])
            .arg(&tar_path)
            .arg("pkg_src")
            .status()
            .expect("tar build");
        assert!(st.success());
        let tar_bytes = fs::read(&tar_path).expect("read tar");
        let tar_sha = sha256_hex(&tar_bytes);

        let mut payload = test_payload("4.2.0");
        for a in &mut payload.artifacts {
            if a.format == "tar.gz" {
                a.sha256 = tar_sha.clone();
                a.size_bytes = tar_bytes.len() as u64;
            }
        }
        let seed_hex = hex::encode([13u8; 32]);
        let signed = sign_manifest_payload(payload, &seed_hex).expect("sign 4.2.0");
        std::env::set_var("SBTA_UPDATE_PUBKEY_HEX", &signed.ed25519_pubkey_hex);

        let store = SqliteStore::open_in_memory().expect("mem store");
        set_meta_str(
            &store,
            "upd_signed_manifest_json",
            &serde_json::to_string(&signed).expect("json"),
        );
        set_meta_str(&store, "upd_latest_version", "4.2.0");
        set_meta_str(&store, "upd_manifest_verified", "true");
        set_meta_str(&store, "upd_staged_version", "4.2.0");
        set_meta_str(&store, "upd_staged_artifact_path", &tar_path.display().to_string());
        set_meta_str(&store, "upd_staged_install_mode", "atomic_swap");

        let pre = get_update_status(&store);
        assert!(pre.update_available);
        assert!(pre.ready_to_install);

        let target_exe = tmp.join("installed-sbta-live");
        fs::write(&target_exe, b"old-4.1.0").expect("write old exe");
        let aras = Aras::new("upd-swap-test", 10_000_000, ArasConfig::default(), 1_796_000_000_000);
        let (res, plan) =
            install_staged_update(&tmp, &store, &aras, true, Some(&target_exe)).expect("install");
        assert!(res.ok);
        assert_eq!(res.new_version, "4.2.0");
        assert_eq!(plan, Some(RelaunchPlan::SelfRelaunch));
        assert_eq!(get_meta_str(&store, "upd_staged_version", ""), "");
        assert_eq!(get_meta_str(&store, "upd_staged_artifact_path", ""), "");
        assert_eq!(get_meta_str(&store, "upd_staged_install_mode", ""), "");

        let post = get_update_status(&store);
        assert!(!post.ready_to_install);
        assert!(post.staged_version.is_empty());

        std::env::remove_var("SBTA_UPDATE_PUBKEY_HEX");
        let _ = fs::remove_dir_all(&tmp);
    }
}
