//! AWS credentials and region for the engines that sign their own requests
//! (Athena, DynamoDB, Amazon OpenSearch Service): the same chain as the rest
//! of Octa's AWS support.

use anyhow::{Context, Result, bail};
use serde_json::Value;

use super::sigv4::Credentials;
use super::{DbAuth, DbConnection, auth};

/// The region for this connection: the auth mode's own, else the one in the
/// endpoint host (`athena.eu-central-1.amazonaws.com`,
/// `search-logs.eu-central-1.es.amazonaws.com`), else nothing.
pub(crate) fn region_of(conn: &DbConnection) -> Option<String> {
    if let DbAuth::AwsIam { region, .. } = &conn.auth
        && let Some(r) = region.as_deref().map(str::trim).filter(|r| !r.is_empty())
    {
        return Some(r.to_string());
    }
    // athena.eu-central-1.amazonaws.com -> eu-central-1
    conn.host
        .trim()
        .split('.')
        .nth(1)
        .filter(|r| r.contains('-'))
        .map(str::to_string)
}

/// Resolve signing credentials: the Identity Center role Octa already mints
/// when the connection is configured for it, then the environment, then the
/// `aws` CLI's own resolved credentials (which covers profiles, instance
/// roles and `aws sso login`).
pub(crate) fn credentials(conn: &DbConnection) -> Result<Credentials> {
    if auth::aws_sso_config(conn).is_some() {
        let token = auth::cached_browser_token(&conn.id).with_context(|| {
            format!(
                "sign in to AWS IAM Identity Center in Settings -> Databases for '{}', then retry",
                conn.name
            )
        })?;
        let c = auth::aws_role_credentials(conn, &token.access_token)?;
        return Ok(Credentials {
            access_key_id: c.access_key_id,
            secret_access_key: c.secret_access_key,
            session_token: c.session_token,
        });
    }
    if let (Ok(id), Ok(secret)) = (
        std::env::var("AWS_ACCESS_KEY_ID"),
        std::env::var("AWS_SECRET_ACCESS_KEY"),
    ) && !id.is_empty()
    {
        return Ok(Credentials {
            access_key_id: id,
            secret_access_key: secret,
            session_token: std::env::var("AWS_SESSION_TOKEN").unwrap_or_default(),
        });
    }
    cli_credentials()
}

/// `aws configure export-credentials`, which resolves whatever the CLI is
/// configured with (a profile, an SSO session, an instance role). One process
/// per connection, not per query.
fn cli_credentials() -> Result<Credentials> {
    let out = crate::platform::tool_command("aws")
        .args(["configure", "export-credentials", "--format", "process"])
        .output()
        .context(
            "no AWS credentials: set AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY, or install \
             the aws CLI and run `aws sso login`",
        )?;
    if !out.status.success() {
        bail!(
            "the aws CLI could not provide credentials: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let v: Value = serde_json::from_slice(&out.stdout)
        .context("the aws CLI returned something that is not credentials JSON")?;
    let field = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    Ok(Credentials {
        access_key_id: field("AccessKeyId"),
        secret_access_key: field("SecretAccessKey"),
        session_token: field("SessionToken"),
    })
}
