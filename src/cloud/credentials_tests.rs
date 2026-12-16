use super::*;
use std::collections::HashMap;

#[test]
fn cloud_browser_config_azure_storage_scope() {
    let mut c = CloudConnection::ephemeral_azure("acct", "cont");
    c.oauth_client_id = Some("cid".into());
    c.oauth_tenant = Some("contoso".into());
    let cfg = cloud_browser_oauth_config(&c, None).expect("azure cfg");
    assert_eq!(cfg.scope, "https://storage.azure.com/.default");
    assert!(cfg.authorize_url.contains("contoso"));
    assert!(cfg.client_secret.is_none());
}

#[test]
fn cloud_browser_config_gcs_scope_and_secret() {
    let mut c = CloudConnection::ephemeral_gcs("bucket");
    c.oauth_client_id = Some("cid".into());
    let cfg = cloud_browser_oauth_config(&c, Some("gsecret")).expect("gcs cfg");
    assert_eq!(cfg.scope, "https://www.googleapis.com/auth/cloud-platform");
    assert_eq!(cfg.token_url, "https://oauth2.googleapis.com/token");
    assert_eq!(cfg.client_secret.as_deref(), Some("gsecret"));
}

#[test]
fn cloud_browser_config_none_for_s3_or_no_client() {
    let mut s3 = CloudConnection::ephemeral_s3("b");
    s3.oauth_client_id = Some("cid".into());
    assert!(cloud_browser_oauth_config(&s3, None).is_none());
    let gcs = CloudConnection::ephemeral_gcs("bucket");
    assert!(cloud_browser_oauth_config(&gcs, None).is_none());
}

#[test]
fn resolves_keys_when_env_present() {
    let env: HashMap<&str, &str> = [
        ("AWS_ACCESS_KEY_ID", "AKIA"),
        ("AWS_SECRET_ACCESS_KEY", "secret"),
        ("AWS_SESSION_TOKEN", "tok"),
    ]
    .into_iter()
    .collect();
    let keys = s3_keys_from(|k| env.get(k).map(|s| s.to_string())).unwrap();
    assert_eq!(keys.access_key_id, "AKIA");
    assert_eq!(keys.secret_access_key, "secret");
    assert_eq!(keys.token.as_deref(), Some("tok"));
}

#[test]
fn no_keys_when_secret_missing() {
    let env: HashMap<&str, &str> = [("AWS_ACCESS_KEY_ID", "AKIA")].into_iter().collect();
    assert!(s3_keys_from(|k| env.get(k).map(|s| s.to_string())).is_none());
}

#[test]
fn hints_name_the_official_cli_per_cloud() {
    assert!(auth_hint(CloudKind::S3).contains("aws sso login"));
    assert!(auth_hint(CloudKind::AzureBlob).contains("az login"));
    assert!(auth_hint(CloudKind::Gcs).contains("gcloud auth application-default login"));
}

#[test]
fn parses_export_credentials_json() {
    let json = r#"{"Version":1,"AccessKeyId":"AKIA","SecretAccessKey":"sk","SessionToken":"tok"}"#;
    let keys = super::parse_export_credentials_json(json).unwrap();
    assert_eq!(keys.access_key_id, "AKIA");
    assert_eq!(keys.secret_access_key, "sk");
    assert_eq!(keys.token.as_deref(), Some("tok"));
}

#[test]
fn export_credentials_json_without_session_token() {
    let json = r#"{"AccessKeyId":"AKIA","SecretAccessKey":"sk"}"#;
    let keys = super::parse_export_credentials_json(json).unwrap();
    assert!(keys.token.is_none());
}

#[test]
fn export_credentials_json_missing_fields_errors() {
    assert!(super::parse_export_credentials_json(r#"{"Version":1}"#).is_err());
}

#[test]
fn parses_sas_pairs() {
    let pairs = super::parse_sas("?sv=2021-08-06&sig=abc%3D&se=2025");
    assert_eq!(pairs.len(), 3);
    assert_eq!(pairs[0], ("sv".to_string(), "2021-08-06".to_string()));
    assert_eq!(pairs[1], ("sig".to_string(), "abc%3D".to_string()));
}

#[test]
fn adc_path_found_only_when_file_present() {
    let dir = tempfile::tempdir().unwrap();
    assert!(super::gcs_adc_path_in(dir.path()).is_none());
    std::fs::write(
        dir.path().join("application_default_credentials.json"),
        "{}",
    )
    .unwrap();
    assert!(super::gcs_adc_path_in(dir.path()).is_some());
}

#[test]
fn auth_error_displays_kind_and_hint() {
    let e = CloudAuthError {
        kind: CloudKind::S3,
        hint: auth_hint(CloudKind::S3).to_string(),
    };
    let s = e.to_string();
    assert!(s.contains("S3"));
    assert!(s.contains("aws sso login"));
}

#[test]
fn a_profile_without_the_aws_cli_says_so_and_how_to_fix_it() {
    let why = missing_cli_for_profile(Some("work"), false, false).expect("a reason");
    assert!(why.contains("AWS CLI"), "{why}");
    assert!(why.contains("'work'"), "{why}");
    assert!(why.contains("aws sso login --profile work"), "{why}");
    assert!(
        why.contains(crate::db::auth::cli_install_command("aws")),
        "the install command for this system: {why}"
    );
    assert!(why.contains("access key"), "the way without the CLI: {why}");
}

#[test]
fn only_the_case_with_no_way_forward_is_an_error() {
    // No profile: the CLI is not asked at all.
    assert!(missing_cli_for_profile(None, false, false).is_none());
    assert!(missing_cli_for_profile(Some("  "), false, false).is_none());
    // Keys in the environment still work without the CLI.
    assert!(missing_cli_for_profile(Some("work"), true, false).is_none());
    // The CLI is there: an expired sign-in is its own, later, message.
    assert!(missing_cli_for_profile(Some("work"), false, true).is_none());
}

#[test]
fn a_cli_login_is_asked_for_once_and_again_when_it_runs_out() {
    let logins: CliLogins<String> = CliLogins(Mutex::new(BTreeMap::new()));
    let ask = |name: &str, now: u64, answer: &str| {
        let fresh = || Ok((answer.to_string(), 100));
        logins.get_or_ask(name, now, fresh).unwrap()
    };
    assert_eq!(ask("dev", 10, "one"), "one");
    assert_eq!(ask("dev", 99, "two"), "one");
    assert_eq!(ask("prod", 10, "three"), "three", "a profile of its own");
    assert_eq!(ask("dev", 100, "four"), "four");
    logins.forget();
    assert_eq!(ask("dev", 10, "five"), "five");
    // A failure is not kept.
    let failed = logins.get_or_ask("new", 10, || anyhow::bail!("not signed in"));
    assert!(failed.is_err());
    assert_eq!(ask("new", 10, "six"), "six");
}

#[test]
fn az_token_expiry_is_read_from_both_spellings() {
    let new = r#"{"accessToken":"t","expiresOn":"nonsense","expires_on":1000000}"#;
    assert_eq!(parse_az_token(new).unwrap(), ("t".into(), 1_000_000 - 300));
    let at = chrono::Local::now().naive_local();
    let old = format!(r#"{{"accessToken":"t","expiresOn":"{at}"}}"#);
    let until = parse_az_token(&old).unwrap().1 + 300;
    assert!(until.abs_diff(unix_now()) < 5, "{until}");
    // No expiry at all: used once, never kept.
    assert_eq!(parse_az_token(r#"{"accessToken":"t"}"#).unwrap().1, 0);
    assert!(parse_az_token("{}").is_err());
}

#[test]
fn aws_session_keys_are_dropped_before_they_end() {
    let session = r#"{"Expiration":"1970-01-01T01:00:00+00:00"}"#;
    assert_eq!(aws_keys_until(session, 0), 45 * 60);
    assert_eq!(aws_keys_until("{}", 1000), 1600);
}
