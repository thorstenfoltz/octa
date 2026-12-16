//! Build a [`CloudProvider`] from a [`CloudConnection`] + resolved credentials.
//!
//! `ProviderCreds` is the typed credential material the caller supplies (the
//! keyring/Settings layer in a later plan produces it; [`resolve_ambient_creds`]
//! produces it from the environment / CLI / ADC for the no-saved-secret case).

use anyhow::Result;

use super::credentials::{AzureCreds, StaticKeys, resolve_s3_keys};
use super::{
    CloudConnection, CloudKind, CloudProvider, build_azure_provider, build_gcs_provider,
    build_gcs_provider_with_token, build_huggingface_provider, build_s3_provider,
    build_sftp_provider, build_webdav_provider_for,
};

/// Resolved credential material for a provider, per cloud.
#[derive(Debug, Clone)]
pub enum ProviderCreds {
    /// Resolve from the ambient environment / CLI / ADC (no stored secret).
    Ambient,
    /// S3 static keys.
    S3(StaticKeys),
    /// Azure auth choice.
    Azure(AzureCreds),
    /// GCS service-account JSON file path.
    GcsServiceAccountPath(String),
    /// A raw OAuth bearer access token from native browser sign-in (Azure /
    /// GCS). Session-only; the caller re-mints on expiry.
    BrowserToken(String),
    /// SFTP password / key passphrase or WebDAV password.
    Password(String),
    /// No credentials can be had, and this is why, in words for the user.
    /// [`build_provider`] turns it into its error.
    Unavailable(String),
}

/// Resolve ambient credentials for a connection (no stored secret).
pub fn resolve_ambient_creds(conn: &CloudConnection) -> ProviderCreds {
    match conn.kind {
        CloudKind::S3 => match resolve_s3_keys(conn) {
            Some(keys) => ProviderCreds::S3(keys),
            None => match super::credentials::missing_cli_for_profile(
                conn.profile.as_deref(),
                super::credentials::s3_keys_from_env().is_some(),
                super::login::cli_available(CloudKind::S3),
            ) {
                Some(why) => ProviderCreds::Unavailable(why),
                None => ProviderCreds::Ambient,
            },
        },
        // `az login` token via the CLI is the ambient default for Azure.
        CloudKind::AzureBlob => ProviderCreds::Azure(AzureCreds::Cli),
        // GCS resolves ADC / env inside the builder.
        CloudKind::Gcs => ProviderCreds::Ambient,
        // SFTP's agent and key file are read by the SSH sign-in itself;
        // WebDAV without a saved password goes anonymous.
        CloudKind::Sftp | CloudKind::WebDav => ProviderCreds::Ambient,
        // The token the Hub's own tools read, else anonymous.
        CloudKind::HuggingFace => match super::huggingface::token_from_env() {
            Some(t) => ProviderCreds::Password(t),
            None => ProviderCreds::Ambient,
        },
    }
}

/// Build a provider for a connection with the given credentials.
pub fn build_provider(
    conn: &CloudConnection,
    creds: &ProviderCreds,
) -> Result<Box<dyn CloudProvider>> {
    if let ProviderCreds::Unavailable(why) = creds {
        anyhow::bail!("{why}");
    }
    let provider: Box<dyn CloudProvider> = match (conn.kind, creds) {
        (CloudKind::S3, ProviderCreds::S3(keys)) => Box::new(build_s3_provider(conn, Some(keys))?),
        (CloudKind::S3, _) => Box::new(build_s3_provider(conn, None)?),
        (CloudKind::AzureBlob, ProviderCreds::BrowserToken(t)) => Box::new(build_azure_provider(
            conn,
            &AzureCreds::BearerToken(t.clone()),
        )?),
        (CloudKind::AzureBlob, ProviderCreds::Azure(az)) => {
            Box::new(build_azure_provider(conn, az)?)
        }
        (CloudKind::AzureBlob, _) => Box::new(build_azure_provider(conn, &AzureCreds::Cli)?),
        (CloudKind::Gcs, ProviderCreds::BrowserToken(t)) => {
            Box::new(build_gcs_provider_with_token(conn, t)?)
        }
        (CloudKind::Gcs, ProviderCreds::GcsServiceAccountPath(p)) => {
            Box::new(build_gcs_provider(conn, Some(p))?)
        }
        (CloudKind::Gcs, _) => Box::new(build_gcs_provider(conn, None)?),
        (CloudKind::Sftp, _) => Box::new(build_sftp_provider(conn, creds)),
        (CloudKind::WebDav, _) => Box::new(build_webdav_provider_for(conn, creds)?),
        (CloudKind::HuggingFace, _) => Box::new(build_huggingface_provider(conn, creds)?),
    };
    Ok(provider)
}

/// Reach `conn` for **Test connection**: the buckets of an account-level
/// connection, else one request where it starts (see [`probe`]).
///
/// An SFTP session is opened afresh and not kept: the cached ones are keyed
/// without the password, so a session an earlier sign-in left open would
/// answer for a wrong one, and a test of unsaved values must not outlive it.
///
/// Likewise the `az` / `aws` sign-in is asked for again, not taken from memory.
pub fn test_connection(conn: &CloudConnection, creds: &ProviderCreds) -> Result<()> {
    super::forget_cli_logins();
    if conn.account_level {
        super::list_account_buckets(conn)?;
        return Ok(());
    }
    let start = conn.prefix.clone().unwrap_or_default();
    if conn.kind == CloudKind::Sftp {
        if let ProviderCreds::Unavailable(why) = creds {
            anyhow::bail!("{why}");
        }
        let sftp = build_sftp_provider(conn, creds);
        sftp.forget_session();
        let answered = probe(&sftp, conn.kind, &start);
        sftp.forget_session();
        return answered;
    }
    probe(build_provider(conn, creds)?.as_ref(), conn.kind, &start)
}

/// One request where the connection starts (user, 2026-11-29: a test says
/// the connection works, fast). An object store is asked for its first
/// object, since its one-level listing reads every page of the folder; a
/// file server lists the folder, one request there, where a walk could
/// wander down a tree of empty folders.
fn probe(provider: &dyn CloudProvider, kind: CloudKind, start: &str) -> Result<()> {
    if kind.is_file_server() {
        provider.list(start)?;
    } else {
        provider.list_recursive_until(start, 1, &std::sync::atomic::AtomicBool::new(false))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "factory_tests.rs"]
mod tests;
