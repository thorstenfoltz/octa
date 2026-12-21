//! TypeSafe AI's System One API (the Jev model): the HTTP half of Classify
//! with Jev. The wire format lives in `data::transform::classify`; this file
//! only gets a request body to the server and the answer back.
//!
//! One JSON POST with a Bearer key, written with `ureq` like every other REST
//! call here. No SDK.
//!
//! **What goes to TypeSafe leaves the machine.** It hosts in the United States
//! only and names no retention period, so the feature is off until switched on,
//! in Settings or, for a headless install, in `settings.toml` or the
//! environment (see [`JevConfig::resolve`]).
//!
//! **Or the user's own server answers** ([`Destination`]). Kev, Laya and Von are
//! open models whose servers speak the same format, so an address is all it
//! takes. Consent and keys belong to one destination each: the TypeSafe switch
//! covers no other server, the TypeSafe key is sent to no other server, and an
//! address nothing can be sent to stops the run instead of falling back.

use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::db::rest::read_body_capped;
use crate::i18n::t;
use crate::ui::settings::AppSettings;
use crate::ui::settings::secrets;

pub const DEFAULT_BASE: &str = "https://api.typesafe.ai";

/// Where a wrong or inappropriate label is reported: TypeSafe serves the
/// model, so only they can act on what it answered. Opened by the Report AI
/// content dialog (a Microsoft Store requirement, see `ai_report.rs`).
pub const REPORT_URL: &str = "https://typesafe.ai/contact";
pub const DEFAULT_MODEL: &str = "jev-latest";
pub const DEFAULT_PARALLEL: usize = 4;
/// The most requests a run sends at once, whatever Settings says. Each is a
/// thread waiting on the network, so the ceiling is the server's rate limit
/// long before it is this machine.
pub const MAX_PARALLEL: usize = 256;

/// Key id in the keyring and the plaintext fallback map.
pub const KEY_ID: &str = "jev";
/// The variable TypeSafe's own SDKs read.
pub const KEY_ENV: &str = "TYPESAFE_API_KEY";
/// Switches the feature on without a Settings window (`1` or `true`).
pub const ENABLED_ENV: &str = "OCTA_JEV_ENABLED";
/// Names the model for whichever server answers.
pub const MODEL_ENV: &str = "OCTA_JEV_MODEL";

/// The address of the user's own server, before the one in Settings.
pub const SERVER_ENV: &str = "OCTA_JEV_SERVER";
pub const SERVER_KEY_ENV: &str = "OCTA_JEV_SERVER_KEY";
/// The own server's key is stored apart from TypeSafe's.
pub const SERVER_KEY_ID: &str = "jev-server";

/// The `[jev]` table of `settings.toml`. The key is not in here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JevSettings {
    /// Off until the user agrees to send data to TypeSafe.
    pub enabled: bool,
    pub model: String,
    /// Requests sent at once.
    pub parallel: usize,
    /// Address of the user's own server. Empty means TypeSafe answers.
    pub server: String,
    /// The model name sent to that server.
    pub server_model: String,
}

impl Default for JevSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            model: DEFAULT_MODEL.to_string(),
            parallel: DEFAULT_PARALLEL,
            server: String::new(),
            server_model: String::new(),
        }
    }
}

/// Who answers, and so where the cells go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    TypeSafe,
    Own(OwnServer),
    /// An address is given, but nothing can be sent to it.
    Unusable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnServer {
    /// Up to, but not including, `/v1`.
    pub base: String,
    /// Host and port, as shown to the user.
    pub host: String,
    /// It runs on this computer.
    pub local: bool,
}

impl Destination {
    fn of(address: &str) -> Self {
        let address = address.trim();
        if address.is_empty() {
            return Self::TypeSafe;
        }
        let Ok(url) = url::Url::parse(address) else {
            return Self::Unusable;
        };
        let Some(host) = url.host() else {
            return Self::Unusable;
        };
        if !matches!(url.scheme(), "http" | "https")
            // A key belongs in the key field, where it is kept as a secret.
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Self::Unusable;
        }
        let name = host.to_string();
        let bare = name.trim_end_matches('.');
        // Written out or not, TypeSafe keeps its own switch and key.
        if bare == "typesafe.ai" || bare.ends_with(".typesafe.ai") {
            return Self::TypeSafe;
        }
        let local = match &host {
            url::Host::Ipv4(ip) => ip.is_loopback(),
            url::Host::Ipv6(ip) => ip.is_loopback(),
            url::Host::Domain(_) => bare == "localhost",
        };
        let host = match url.port() {
            Some(port) => format!("{name}:{port}"),
            None => name,
        };
        // Server guides show the address with or without the path.
        let mut path = url.path().trim_end_matches('/');
        for tail in ["/systemone", "/v1"] {
            path = path.strip_suffix(tail).unwrap_or(path);
        }
        Self::Own(OwnServer {
            base: format!("{}://{host}{path}", url.scheme()),
            host,
            local,
        })
    }
}

/// Where a run sends the cells: `OCTA_JEV_SERVER`, else the address in
/// Settings, else TypeSafe.
pub fn destination(settings: &AppSettings) -> Destination {
    match env(SERVER_ENV) {
        Some(address) => Destination::of(&address),
        None => Destination::of(&settings.jev.server),
    }
}

/// What the user is told about where the cells go, and whether it is a
/// warning. The same line in Settings and in the dialog.
pub fn warning(settings: &AppSettings) -> (String, bool) {
    match destination(settings) {
        Destination::TypeSafe => (t("jev.warning"), true),
        Destination::Own(own) if own.local => {
            (t("jev.warning_local").replace("{host}", &own.host), false)
        }
        Destination::Own(own) => (t("jev.warning_server").replace("{host}", &own.host), true),
        Destination::Unusable => (t(Missing::Address.i18n_key()), true),
    }
}

fn env(var: &str) -> Option<String> {
    std::env::var(var)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// What stands between the user and a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    /// The feature is switched off.
    Switch,
    /// There is no API key.
    Key,
    /// The address of the own server is not one.
    Address,
    /// The own server's model has no name.
    Model,
}

impl Missing {
    /// The reason, for a greyed control.
    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Switch => "greyed.jev_off",
            Self::Key => "greyed.jev_no_key",
            Self::Address => "greyed.jev_address",
            Self::Model => "greyed.jev_no_model",
        }
    }
}

/// Has the user allowed sending to TypeSafe, in Settings or the environment?
fn typesafe_allowed(settings: &AppSettings) -> bool {
    settings.jev.enabled
        || env(ENABLED_ENV).is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn own_model(settings: &AppSettings) -> Option<String> {
    env(MODEL_ENV).or_else(|| {
        let model = settings.jev.server_model.trim();
        (!model.is_empty()).then(|| model.to_string())
    })
}

/// What stands between the user and a run, as far as that can be told without
/// reading the keyring. For greyed controls, which ask every frame.
pub fn blocked(settings: &AppSettings) -> Option<Missing> {
    match destination(settings) {
        Destination::TypeSafe => (!typesafe_allowed(settings)).then_some(Missing::Switch),
        Destination::Own(_) => own_model(settings).is_none().then_some(Missing::Model),
        Destination::Unusable => Some(Missing::Address),
    }
}

/// Everything a run needs, resolved once.
#[derive(Debug, Clone)]
pub struct JevConfig {
    pub base: String,
    /// Always there for TypeSafe. An own server may want none.
    pub key: Option<String>,
    pub model: String,
    pub parallel: usize,
    /// The user's own server, `None` when TypeSafe answers.
    pub own: Option<OwnServer>,
}

impl JevConfig {
    /// `Err(Missing)` says what a run still needs. Reads the keyring, so call
    /// it when a run starts, not every frame.
    pub fn check(settings: &AppSettings) -> std::result::Result<Self, Missing> {
        if let Some(missing) = blocked(settings) {
            return Err(missing);
        }
        let parallel = settings.jev.parallel.clamp(1, MAX_PARALLEL);
        match destination(settings) {
            Destination::Unusable => Err(Missing::Address),
            Destination::Own(own) => Ok(Self {
                base: own.base.clone(),
                key: secrets::get_key_for(SERVER_KEY_ID, Some(SERVER_KEY_ENV), settings),
                model: own_model(settings).ok_or(Missing::Model)?,
                parallel,
                own: Some(own),
            }),
            Destination::TypeSafe => Ok(Self {
                base: DEFAULT_BASE.to_string(),
                key: Some(
                    secrets::get_key_for(KEY_ID, Some(KEY_ENV), settings).ok_or(Missing::Key)?,
                ),
                model: env(MODEL_ENV).unwrap_or_else(|| match settings.jev.model.trim() {
                    "" => DEFAULT_MODEL.to_string(),
                    m => m.to_string(),
                }),
                parallel,
                own: None,
            }),
        }
    }

    /// Who answers, for messages.
    pub fn service(&self) -> &str {
        self.own.as_ref().map_or("TypeSafe", |own| &own.host)
    }

    /// [`check`](Self::check) for the CLI and the MCP server, where nobody has
    /// a Settings window: the error says what to set and where.
    pub fn resolve(settings: &AppSettings) -> Result<Self> {
        Self::check(settings).map_err(|m| match m {
            Missing::Switch => anyhow::anyhow!(
                "Classify with Jev is switched off. It sends cell data to TypeSafe AI, whose \
                 servers are in the United States only. To allow that, switch it on in Settings \
                 > Classify with Jev, or put `enabled = true` under `[jev]` in settings.toml, or set \
                 {ENABLED_ENV}=1. A server of your own (Kev, Laya, Von) needs none of that, only \
                 its address in {SERVER_ENV}."
            ),
            Missing::Key => anyhow::anyhow!(
                "no TypeSafe API key. Set the {KEY_ENV} environment variable, or enter the key \
                 in Settings > Classify with Jev."
            ),
            // The address itself is not repeated: it may hold a password.
            Missing::Address => anyhow::anyhow!(
                "the address of your own server has to look like http://localhost:8000, with no \
                 user name or password in it. Correct `server` under `[jev]` in settings.toml, or \
                 the {SERVER_ENV} environment variable."
            ),
            Missing::Model => anyhow::anyhow!(
                "your own server needs a model name. Set the {MODEL_ENV} environment variable, \
                 or enter one in Settings > Classify with Jev."
            ),
        })
    }

    fn agent(&self) -> ureq::Agent {
        let mut config = ureq::Agent::config_builder();
        if self.own.as_ref().is_some_and(|own| own.local) {
            // ureq takes a proxy from the environment, and what is said to go
            // to a server on this computer must not pass through one.
            config = config.proxy(None);
        }
        // A model on somebody's own machine takes its time.
        let timeout = if self.own.is_some() { 300 } else { 60 };
        config
            .http_status_as_error(false)
            // The key goes to the host named here and nowhere a redirect points.
            .max_redirects(0)
            // One kept connection per worker. ureq keeps 3 per host by default,
            // so every other worker paid a new TLS handshake for each request.
            .max_idle_connections(self.parallel)
            .max_idle_connections_per_host(self.parallel)
            .timeout_global(Some(Duration::from_secs(timeout)))
            .build()
            .into()
    }

    /// The closure `classify` sends each request through. Retries a rate
    /// limit (429) or an overload (529) with a growing pause, as the API asks.
    pub fn sender(&self) -> impl Fn(&Value) -> Result<Value> + Sync + use<> {
        let agent = self.agent();
        let url = format!("{}/v1/systemone", self.base.trim_end_matches('/'));
        let auth = self.authorization();
        let service = self.service().to_string();
        move |body| {
            let mut attempt = 0u32;
            loop {
                let mut request = agent.post(&url);
                if let Some(auth) = &auth {
                    request = request.header("Authorization", auth);
                }
                let mut resp = request
                    .send_json(body)
                    .with_context(|| format!("requesting {url}"))?;
                let status = resp.status().as_u16();
                if matches!(status, 429 | 529) && attempt < MAX_RETRIES {
                    let asked = resp
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.trim().parse::<u64>().ok());
                    std::thread::sleep(retry_pause(attempt, asked));
                    attempt += 1;
                    continue;
                }
                return decode(&service, status, &read_body_capped(&mut resp)?);
            }
        }
    }

    /// No key, no header: an own server must not be told of one that is not
    /// meant for it.
    fn authorization(&self) -> Option<String> {
        self.key.as_ref().map(|key| format!("Bearer {key}"))
    }

    /// The model names on offer (`GET /v1/models`). Also the cheapest way to
    /// find out whether the key and the address work.
    pub fn list_models(&self) -> Result<Vec<String>> {
        let url = format!("{}/v1/models", self.base.trim_end_matches('/'));
        let mut request = self.agent().get(&url);
        if let Some(auth) = self.authorization() {
            request = request.header("Authorization", &auth);
        }
        let mut resp = request
            .call()
            .with_context(|| format!("requesting {url}"))?;
        let status = resp.status().as_u16();
        let body = decode(self.service(), status, &read_body_capped(&mut resp)?)?;
        let names = model_names(&body);
        if names.is_empty() {
            anyhow::bail!("{} listed no models: {body}", self.service());
        }
        Ok(names)
    }
}

const MAX_RETRIES: u32 = 4;

/// How long to wait before retry number `attempt` (0-based): what the server
/// asked for, else 1, 2, 4, 8 seconds. Never more than half a minute.
fn retry_pause(attempt: u32, asked_secs: Option<u64>) -> Duration {
    Duration::from_secs(asked_secs.unwrap_or(1 << attempt.min(5)).min(30))
}

/// Turn a status and body into the JSON value, or an error carrying the
/// server's own reason (`detail`, a string or a list of validation problems).
fn decode(service: &str, status: u16, body: &str) -> Result<Value> {
    let value: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        if value.is_null() {
            anyhow::bail!(
                "{service} did not return JSON. The first bytes were: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        return Ok(value);
    }
    let detail = match value.get("detail") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|i| match i.get("msg").and_then(Value::as_str) {
                Some(msg) => msg.to_string(),
                None => i.to_string(),
            })
            .collect::<Vec<_>>()
            .join("; "),
        Some(other) => other.to_string(),
        None => body.chars().take(400).collect(),
    };
    let hint = match status {
        401 => " (the API key is missing or wrong)",
        429 => " (rate limit; lower the parallel requests in Settings > Classify with Jev)",
        529 => " (overloaded; try again later)",
        _ => "",
    };
    anyhow::bail!("{service} returned HTTP {status}{hint}: {detail}")
}

/// Model names out of a `/v1/models` body. The docs show the entries (`name`,
/// `description`, `release_date`) but not the envelope, so a bare array and an
/// array under `models` or `data` are all read.
fn model_names(body: &Value) -> Vec<String> {
    let list = body
        .as_array()
        .or_else(|| body.get("models").and_then(Value::as_array))
        .or_else(|| body.get("data").and_then(Value::as_array));
    list.into_iter()
        .flatten()
        .filter_map(|m| {
            m.as_str()
                .or_else(|| m.get("name").and_then(Value::as_str))
                .or_else(|| m.get("id").and_then(Value::as_str))
        })
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
#[path = "jev_tests.rs"]
mod tests;
