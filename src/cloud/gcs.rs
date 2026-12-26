//! Google Cloud Storage provider via `object_store`.
//!
//! Credentials, in order: an explicit service-account JSON path (from
//! Settings), else `from_env` (`GOOGLE_*` vars), else the user ADC file written
//! by `gcloud auth application-default login`. All resolved by object_store /
//! discovered here; no extra crate.

use std::sync::Arc;

use anyhow::{Context, Result};
use object_store::gcp::{GoogleCloudStorage, GoogleCloudStorageBuilder};

use super::{CloudConnection, ObjectStoreProvider, credentials::gcs_adc_path};

/// Build a GCS provider. `service_account_path`, when set, wins; otherwise
/// `from_env` plus the discovered ADC file provide credentials.
pub fn build_gcs_provider(
    conn: &CloudConnection,
    service_account_path: Option<&str>,
) -> Result<ObjectStoreProvider> {
    let mut builder = GoogleCloudStorageBuilder::from_env().with_bucket_name(&conn.bucket);
    if conn.anonymous {
        // Public, read-only bucket: skip signing so no credentials are needed.
        builder = builder.with_skip_signature(true);
    } else if let Some(path) = service_account_path {
        builder = builder.with_service_account_path(path);
    } else if let Some(adc) = gcs_adc_path() {
        builder = builder.with_application_credentials(adc.to_string_lossy().to_string());
    }
    let store = builder
        .build()
        .with_context(|| format!("building GCS client for bucket {}", conn.bucket))?;
    Ok(with_versions(store, conn, !conn.anonymous))
}

fn with_versions(
    store: GoogleCloudStorage,
    conn: &CloudConnection,
    signed: bool,
) -> ObjectStoreProvider {
    let store = Arc::new(store);
    let versioning = super::versions::Versioning::Gcs {
        store: signed.then(|| store.clone()),
        bucket: conn.bucket.clone(),
    };
    ObjectStoreProvider::new(store)
        .with_versioning(versioning)
        .with_store_name(conn.store_name())
}

/// Build a GCS provider authenticated with a raw OAuth bearer token (native
/// browser sign-in). The token is session-only; the caller re-mints on expiry.
pub fn build_gcs_provider_with_token(
    conn: &CloudConnection,
    token: &str,
) -> Result<ObjectStoreProvider> {
    let store = GoogleCloudStorageBuilder::from_env()
        .with_bucket_name(&conn.bucket)
        .with_bearer_token(token)
        .build()
        .with_context(|| format!("building GCS client for bucket {}", conn.bucket))?;
    Ok(with_versions(store, conn, true))
}

#[cfg(test)]
#[path = "gcs_tests.rs"]
mod tests;
