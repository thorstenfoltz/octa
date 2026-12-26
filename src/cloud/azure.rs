//! Azure Blob Storage provider via `object_store`.
//!
//! Credentials come from [`AzureCreds`]: the `az login` CLI token (default,
//! see [`AzLogin`]), a storage account access key, or a SAS token. Keys and
//! service principals in the environment are picked up by `from_env`.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use object_store::CredentialProvider;
use object_store::azure::{AzureConfigKey, AzureCredential, MicrosoftAzureBuilder};

use super::credentials::{AzureCreds, az_storage_token, parse_sas};
use super::{CloudConnection, ObjectStoreProvider};

/// The `az login` token, asked for before every request and shared by all
/// providers. `object_store`'s own version keeps it per store, and Octa builds
/// one per click: each ran `az` again, on Windows in a visible console window.
#[derive(Debug)]
struct AzLogin;

#[async_trait::async_trait]
impl CredentialProvider for AzLogin {
    type Credential = AzureCredential;

    async fn get_credential(&self) -> object_store::Result<Arc<AzureCredential>> {
        match az_storage_token() {
            Ok(token) => Ok(Arc::new(AzureCredential::BearerToken(token))),
            Err(e) => Err(object_store::Error::Generic {
                store: "MicrosoftAzure",
                source: e.into(),
            }),
        }
    }
}

/// Whether `from_env` found something `object_store` prefers over `az login`:
/// the same order as its `resolve_credential_auto`.
fn env_signs_in(builder: &MicrosoftAzureBuilder) -> bool {
    use AzureConfigKey::*;
    let has = |k: AzureConfigKey| builder.get_config_value(&k).is_some();
    has(CredentialType)
        || has(Token)
        || has(AccessKey)
        || has(SasKey)
        || (has(ClientId) && has(AuthorityId) && (has(ClientSecret) || has(FederatedTokenFile)))
        || (has(FabricTokenServiceUrl)
            && has(FabricWorkloadHost)
            && has(FabricSessionToken)
            && has(FabricClusterIdentifier))
}

/// Build an Azure Blob provider. `conn.account` (storage account) is required;
/// `conn.bucket` is the container.
pub fn build_azure_provider(
    conn: &CloudConnection,
    creds: &AzureCreds,
) -> Result<ObjectStoreProvider> {
    let Some(account) = &conn.account else {
        bail!(
            "Azure connection {} is missing the storage account name",
            conn.name
        );
    };
    let mut builder = MicrosoftAzureBuilder::from_env()
        .with_account(account)
        .with_container_name(&conn.bucket)
        .with_allow_http(conn.allow_http);
    builder = if conn.anonymous {
        // Public, read-only container: skip signing so an anonymous blob is
        // read directly instead of redirecting to a sign-in.
        builder.with_skip_signature(true)
    } else {
        match creds {
            AzureCreds::Cli if env_signs_in(&builder) => builder.with_use_azure_cli(true),
            AzureCreds::Cli => builder.with_credentials(Arc::new(AzLogin)),
            AzureCreds::AccessKey(k) => builder.with_access_key(k),
            AzureCreds::Sas(s) => builder.with_sas_authorization(parse_sas(s)),
            AzureCreds::BearerToken(t) => builder.with_bearer_token_authorization(t.clone()),
        }
    };
    let (base, account_name, key) = super::versions::azure_target(&builder);
    let store = Arc::new(
        builder
            .build()
            .with_context(|| format!("building Azure client for {}/{}", account, conn.bucket))?,
    );
    let versioning = super::versions::Versioning::Azure {
        store: (!conn.anonymous).then(|| store.clone()),
        base,
        account: account_name,
        key: key.filter(|_| !conn.anonymous),
    };
    Ok(ObjectStoreProvider::new(store)
        .with_versioning(versioning)
        .with_store_name(conn.store_name()))
}

#[cfg(test)]
#[path = "azure_tests.rs"]
mod tests;
