//! Per-connection cloud secret storage, mirroring [`super::secrets`]: keyring
//! first, plaintext `cloud_secrets` fallback, never hard-fails. Includes
//! deleting a stored secret (the cloud analogue of `delete_api_key`).

use super::AppSettings;
use super::secrets::KeyStorage;
use crate::cloud::{CloudConnection, CloudSecret, ProviderCreds, resolve_ambient_creds};

const KEYRING_SERVICE: &str = "octa";

fn keyring_entry(connection_id: &str) -> Result<keyring::Entry, keyring::Error> {
    // Honour the same OCTA_NO_KEYRING escape hatch as the chat keys, so a
    // container without D-Bus takes the plaintext path immediately rather
    // than waiting for a Secret Service lookup to fail.
    if super::secrets::keyring_disabled() {
        return Err(keyring::Error::NoStorageAccess(Box::new(
            std::io::Error::other("keyring disabled by OCTA_NO_KEYRING"),
        )));
    }
    keyring::Entry::new(KEYRING_SERVICE, &format!("cloud.{connection_id}.secret"))
}

/// Read a connection's stored secret: keyring first, then the plaintext map.
pub fn get_cloud_secret(connection_id: &str, settings: &AppSettings) -> Option<CloudSecret> {
    if let Ok(entry) = keyring_entry(connection_id)
        && let Ok(pw) = entry.get_password()
        && !pw.trim().is_empty()
        && let Ok(secret) = serde_json::from_str::<CloudSecret>(&pw)
    {
        return Some(secret);
    }
    settings
        .cloud_secrets
        .get(connection_id)
        .and_then(|v| serde_json::from_str::<CloudSecret>(v).ok())
}

/// Store a secret. Keyring first; on failure fall back to the plaintext map
/// (the caller persists settings). `Ok(true)` = keyring, `Ok(false)` = plaintext.
pub fn set_cloud_secret(
    connection_id: &str,
    secret: &CloudSecret,
    settings: &mut AppSettings,
) -> Result<bool, String> {
    let json = serde_json::to_string(secret).map_err(|e| e.to_string())?;
    match keyring_entry(connection_id).and_then(|e| e.set_password(&json)) {
        Ok(()) => {
            settings.cloud_secrets.remove(connection_id);
            Ok(true)
        }
        Err(_) => {
            settings
                .cloud_secrets
                .insert(connection_id.to_string(), json);
            Ok(false)
        }
    }
}

/// Delete a connection's secret, and its HMAC key pair, from both the
/// keyring and the plaintext map.
pub fn delete_cloud_secret(connection_id: &str, settings: &mut AppSettings) {
    for id in [connection_id.to_string(), hmac_id(connection_id)] {
        if let Ok(entry) = keyring_entry(&id) {
            let _ = entry.delete_credential();
        }
        settings.cloud_secrets.remove(&id);
    }
}

/// The entry a GCS connection's HMAC key pair is kept under.
pub fn hmac_id(connection_id: &str) -> String {
    format!("{connection_id}#hmac")
}

/// A GCS connection's HMAC key pair (access id, secret), if one is stored.
pub fn get_gcs_hmac(connection_id: &str, settings: &AppSettings) -> Option<(String, String)> {
    match get_cloud_secret(&hmac_id(connection_id), settings)? {
        CloudSecret::GcsHmac { access_id, secret } => Some((access_id, secret)),
        _ => None,
    }
}

/// Store a GCS connection's HMAC key pair, as [`set_cloud_secret`] does.
pub fn set_gcs_hmac(
    connection_id: &str,
    access_id: &str,
    secret: &str,
    settings: &mut AppSettings,
) -> Result<bool, String> {
    let pair = CloudSecret::GcsHmac {
        access_id: access_id.to_string(),
        secret: secret.to_string(),
    };
    set_cloud_secret(&hmac_id(connection_id), &pair, settings)
}

/// Where a connection's secret currently resolves from (for the Settings UI).
pub fn cloud_secret_storage(connection_id: &str, settings: &AppSettings) -> KeyStorage {
    if let Ok(entry) = keyring_entry(connection_id)
        && entry
            .get_password()
            .map(|p| !p.trim().is_empty())
            .unwrap_or(false)
    {
        return KeyStorage::Keyring;
    }
    if settings
        .cloud_secrets
        .get(connection_id)
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
    {
        return KeyStorage::Plaintext(super::secrets::plaintext_path());
    }
    KeyStorage::None
}

/// Resolve the credentials to build a provider for `conn`: a stored secret if
/// present, otherwise the ambient environment / CLI / ADC chain.
pub fn resolve_creds(conn: &CloudConnection, settings: &AppSettings) -> ProviderCreds {
    // A cached browser token wins (checked first: a stored GCS OAuth client
    // secret resolves to Ambient, not a usable credential, so it must not
    // shadow the token).
    if let Some(t) = crate::cloud::cached_cloud_browser_token(&conn.id) {
        return ProviderCreds::BrowserToken(t.access_token);
    }
    if let Some(secret) = get_cloud_secret(&conn.id, settings) {
        return secret.to_provider_creds();
    }
    resolve_ambient_creds(conn)
}

#[cfg(test)]
#[path = "cloud_secrets_tests.rs"]
mod tests;
