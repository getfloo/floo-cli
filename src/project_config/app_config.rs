use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::errors::{ErrorCode, FlooError};

use super::service_config::{
    deserialize_max_request_body_mb, deserialize_request_timeout_seconds,
    validate_max_request_body_mb, ResourceConfig, ServiceEnvContract, ServiceIngress,
};
use super::SCHEMA_URL;

/// A single scheduled cron job declared in `[cron.<name>]`.
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct CronJobConfig {
    /// Cron expression (e.g. `"0 9 * * *"` for 9am daily).
    pub schedule: String,
    /// IANA time zone the schedule reads in (e.g. `"America/New_York"`); the API checks
    /// it and reads the schedule in UTC when it is left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// Shell command to execute inside the container.
    pub command: String,
    /// Which service's image to run the command in.
    pub service: String,
    /// Maximum execution time in seconds (default 300).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
    /// Times a failed run is retried with backoff (0..5, default 2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct GitHubConfig {
    /// When false, GitHub push webhooks do not trigger automatic deploys.
    /// The agent deploys manually when ready. Defaults to true.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deploy_on_push: Option<bool>,
    /// Enable preview environments for pull requests.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_environments: Option<bool>,
    /// How many hours preview environments live before expiring.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_ttl_hours: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AppFileConfig {
    pub app: AppFileAppSection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<GitHubConfig>,
    /// Route tables pass through unchanged; the server owns their validation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<toml::Table>,
    /// `[network]` (`static_egress`, `[network.tailscale]`) passes through unchanged; the
    /// server owns its validation (getfloo/floo#4059, getfloo/floo#5057).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<toml::Table>,
    /// Preview data and deprecated aliases are validated by the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<toml::Table>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postgres: Option<ManagedServiceSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redis: Option<ManagedServiceSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<ManagedServiceSection>,
    /// Managed services declared as `[managed.<name>]` blocks — a named instance of a
    /// type (postgres/redis/storage); a type may have multiple named instances. The
    /// legacy bare `[postgres]`/`[redis]`/`[storage]` sections above remain supported as
    /// the unnamed ("default") instance of their type.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub managed: HashMap<String, ManagedServiceBlock>,
    /// Custom domains declared as `[domains."<hostname>"]` blocks (config-as-code).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub domains: HashMap<String, DomainBlock>,
    /// The app-level `[edge]` IP/CIDR firewall (#1358); per-env override in
    /// `[environments.<env>.edge]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<EdgeSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourceConfig>,
    #[serde(default)]
    pub services: HashMap<String, AppServiceEntry>,
    #[serde(default)]
    pub environments: HashMap<String, AppEnvironmentOverrides>,
    /// Scheduled cron jobs declared as `[cron.<name>]` sections.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub cron: HashMap<String, CronJobConfig>,
}

impl AppFileConfig {
    /// The access mode floo.app.toml asks for on dev, if it sets one.
    pub fn dev_access_mode(&self) -> Option<AppAccessMode> {
        self.environments
            .get("dev")
            .and_then(|env| env.access_mode)
            .or(self.app.access_mode)
    }

    /// The floo.app.toml table that sets the dev access mode; a dev override wins over `[app]`.
    pub fn dev_access_mode_table(&self) -> &'static str {
        let dev_override = self
            .environments
            .get("dev")
            .is_some_and(|env| env.access_mode.is_some());
        if dev_override {
            "[environments.dev]"
        } else {
            "[app]"
        }
    }

    /// Whether `[managed.<name>.users]` gives the app its own sign-in for its users.
    pub fn user_accounts(&self) -> bool {
        self.managed
            .values()
            .any(|block| block.users.is_some() && block.enabled != Some(false))
    }
}

#[derive(Debug, Deserialize, Serialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct ManagedServiceSection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Postgres only: `true` (awake 1 h after last use) or `"always"`. Validated by the server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_warm: Option<toml::Value>,
    /// Postgres only: the largest compute it scales to, `"micro"` to `"2xlarge"`. Validated by the server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
}

/// A `[managed.<name>]` block: a named instance of a managed service type.
#[derive(Debug, Deserialize, Serialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct ManagedServiceBlock {
    #[serde(rename = "type")]
    pub service_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Postgres only: `true` (awake 1 h after last use) or `"always"`. Validated by the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_warm: Option<toml::Value>,
    /// Postgres only: the largest compute it scales to, `"micro"` to `"2xlarge"`. Validated by the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// Postgres only: a `[managed.<name>.users]` table turns on User accounts, sign-in for
    /// an external app's own users. Validated by the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub users: Option<toml::Value>,
    /// Postgres only: `"neon"` (the same as unset) or `"hybrid"`. Preflight sends it
    /// unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
}

const VALID_MANAGED_SERVICE_TYPES: &[&str] = &["postgres", "redis", "storage"];

/// A custom domain declared as `[domains."<hostname>"]`. It belongs to prod by
/// default; `environment = "dev"` attaches it to dev instead, and that
/// environment's deploy applies it. `service` selects its backend; omission uses
/// the app default. Removing the block retires the domain while retaining its
/// certificate for seven days.
#[derive(Debug, Serialize, Default, Clone)]
pub struct DomainBlock {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<DomainEnvironment>,
}

/// The environment a custom domain attaches to; unset means prod.
#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DomainEnvironment {
    Dev,
    Prod,
}

impl<'de> Deserialize<'de> for DomainBlock {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            service: Option<String>,
            environment: Option<String>,
        }

        // Keep serde's key-specific rejection and attach migration guidance at
        // this boundary so both app and service config parsers explain removal.
        let fields = Fields::deserialize(deserializer).map_err(|err| {
            serde::de::Error::custom(format!(
                "{err}; domain blocks accept only `service` and `environment`; \
                 remove the block to remove the domain"
            ))
        })?;
        let environment = match fields.environment.as_deref() {
            None => None,
            Some("dev") => Some(DomainEnvironment::Dev),
            Some("prod") => Some(DomainEnvironment::Prod),
            Some(other) => {
                return Err(serde::de::Error::custom(format!(
                    "domain `environment` must be \"dev\" or \"prod\", got \"{other}\"; \
                     omit it to attach the domain to prod"
                )))
            }
        };
        Ok(Self {
            service: fields.service,
            environment,
        })
    }
}

/// Validate `[domains."<hostname>"]` blocks against the same hostname rules the API parser
/// enforces (`_DOMAIN_HOSTNAME_RE` + the 255-char cap), so preflight predicts the deploy.
/// Shared by the app and single-service config paths.
pub(crate) fn validate_domain_blocks(
    domains: &HashMap<String, DomainBlock>,
) -> Result<(), FlooError> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,}$").unwrap()
    });
    for hostname in domains.keys() {
        if hostname.len() > 255 {
            return Err(FlooError::with_suggestion(
                ErrorCode::InvalidProjectConfig,
                format!("[domains.\"{hostname}\"] hostname exceeds 255 characters."),
                "Use a shorter custom-domain hostname.".to_string(),
            ));
        }
        if !re.is_match(hostname) {
            return Err(FlooError::with_suggestion(
                ErrorCode::InvalidProjectConfig,
                format!(
                    "[domains.\"{hostname}\"] is not a valid hostname. Use lowercase letters, \
                     digits, hyphens and dots, e.g. app.example.com."
                ),
                "Fix the hostname in the [domains.\"<host>\"] block.".to_string(),
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
pub struct AuthSection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_policy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redirect_uris: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branding: Option<AuthBranding>,
}

/// Login-page branding; the server validates lengths, URLs, and colors.
#[derive(Debug, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
pub struct AuthBranding {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
}

const VALID_ACCESS_POLICIES: &[&str] = &["invite", "domain", "open"];

impl AuthSection {
    pub fn validate(&self) -> Result<(), FlooError> {
        if let Some(ref policy) = self.access_policy {
            if !VALID_ACCESS_POLICIES.contains(&policy.as_str()) {
                return Err(FlooError::with_suggestion(
                    ErrorCode::InvalidProjectConfig,
                    format!(
                        "[auth] access_policy must be one of {:?}, got {policy:?}.",
                        VALID_ACCESS_POLICIES
                    ),
                    "Set access_policy to one of \"invite\", \"domain\", or \"open\".".to_string(),
                ));
            }
            // access_policy = "domain" no longer requires allowed_domains in the
            // manifest: the email allowlist is operational, managed via the
            // dashboard/API, not config-as-code (getfloo/floo#1458).
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
pub struct AppEnvironmentOverrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_mode: Option<AppAccessMode>,
    /// Per-env edge policy override: `[environments.<env>.edge]` (#1358).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<EdgeSection>,
    /// Per-env sizing override: `[environments.<env>.resources]`. Wins over every
    /// service's own sizing in that environment; the server validates values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<EnvironmentResources>,
    /// Per-env cron schedules: `[environments.<env>.cron.<name>]`, keyed by job name.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub cron: HashMap<String, EnvironmentCronSchedule>,
}

/// `[environments.<env>.cron.<name>]`: the job's schedule in that environment.
/// Only the schedule differs per environment; the server rejects any other key too.
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentCronSchedule {
    /// Replaces `[cron.<name>] schedule` in this environment.
    pub schedule: String,
}

/// The keys `[environments.<env>.resources]` accepts.
#[derive(Debug, Deserialize, Serialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentResources {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_instances: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_instances: Option<u32>,
}

/// The `[edge]` section: the IP/CIDR firewall (#1358) and `[[edge.cache]]`
/// rules. Mirrors the API's
/// config-as-code shape so a file the server accepts parses locally too;
/// full CIDR syntax is validated server-side (one authority) — the CLI
/// checks shape only.
#[derive(Debug, Deserialize, Serialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct EdgeSection {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<EdgeRuleEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// `[[edge.cache]]` paths the edge caches; path syntax and bounds are
    /// validated server-side.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cache: Vec<EdgeCacheEntry>,
}

#[derive(Debug, Deserialize, Serialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct EdgeCacheEntry {
    pub path: String,
    pub ttl: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_while_revalidate: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct EdgeRuleEntry {
    pub action: String,
    pub cidr: String,
}

impl EdgeSection {
    pub(crate) fn validate(&self, where_label: &str) -> Result<(), FlooError> {
        for rule in &self.rules {
            if rule.action != "allow" && rule.action != "deny" {
                return Err(FlooError::with_suggestion(
                    ErrorCode::InvalidProjectConfig,
                    format!(
                        "{where_label} rule has action '{}' — must be 'allow' or 'deny'.",
                        rule.action
                    ),
                    "Each [[edge.rules]] entry is { action = \"allow\"|\"deny\", cidr = \"...\" }.",
                ));
            }
            if rule.cidr.trim().is_empty() {
                return Err(FlooError::with_suggestion(
                    ErrorCode::InvalidProjectConfig,
                    format!("{where_label} rule is missing a cidr."),
                    "Each [[edge.rules]] entry is { action = \"allow\"|\"deny\", cidr = \"...\" }.",
                ));
            }
        }
        if let Some(ref default) = self.default_action {
            if default != "allow" && default != "deny" {
                return Err(FlooError::with_suggestion(
                    ErrorCode::InvalidProjectConfig,
                    format!(
                        "{where_label} default_action is '{default}' — must be 'allow' or 'deny'."
                    ),
                    "Use default_action = \"allow\" or \"deny\".",
                ));
            }
        }
        Ok(())
    }
}

/// App and environment access modes accepted by the server.
#[derive(Debug, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum AppAccessMode {
    Public,
    Accounts,
}

impl<'de> Deserialize<'de> for AppAccessMode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        match value.as_str() {
            "public" => Ok(Self::Public),
            "accounts" | "floo_accounts" => Ok(Self::Accounts),
            "password" | "sso" => Err(serde::de::Error::custom(format!(
                "access_mode='{value}' is no longer supported. Valid values: public, accounts."
            ))),
            _ => Err(serde::de::Error::custom(format!(
                "Invalid access_mode='{value}'. Valid values: public, accounts."
            ))),
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AppFileAppSection {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_mode: Option<AppAccessMode>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AppServiceEntry {
    #[serde(rename = "type")]
    pub service_type: AppServiceType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Dockerfile location relative to the repository root. Setting it moves the
    /// build context to the root, so a service can reach files outside its own
    /// directory. Required for workspace repos where a service imports shared
    /// packages; without it the context is `path` and siblings are unreachable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dockerfile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ingress: Option<ServiceIngress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<String>,
    /// Delegated overrides: `[services.<name>.resources]` > child resources > global.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourceConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_instances: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_max_request_body_mb"
    )]
    pub max_request_body_mb: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_request_timeout_seconds"
    )]
    pub request_timeout_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_instances: Option<u32>,
    /// Exact always-on instance count for a `worker` service (getfloo/floo#1801).
    ///
    /// A worker deploys as a Cloud Run Worker Pool, which has a fixed manual instance
    /// count rather than request autoscaling — so `min_instances`/`max_instances`, which
    /// are autoscaling bounds, do not describe it. Overloading `min_instances` for the
    /// manual count is what let a global `[resources] min_instances` reach every worker
    /// in an app; `instances` is per-service only and never inherited.
    ///
    /// Absent → 1 (a worker is always-on by default; one that scales to zero drains
    /// nothing). `0` is the declared, auditable way to say "this worker exists but is
    /// off". Only valid on `type = "worker"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instances: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dev_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub migrate_command: Option<String>,
    /// Production start command (overrides the image's Dockerfile CMD). Lets a worker
    /// that shares a build with web declare its own production process in
    /// version-controlled config (#185). Absent → run the Dockerfile CMD.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<ServiceEnvContract>,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum AppServiceType {
    Web,
    Api,
    Worker,
}

impl fmt::Display for AppServiceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Web => write!(f, "web"),
            Self::Api => write!(f, "api"),
            Self::Worker => write!(f, "worker"),
        }
    }
}

impl From<super::service_config::ServiceType> for AppServiceType {
    fn from(st: super::service_config::ServiceType) -> Self {
        match st {
            super::service_config::ServiceType::Web => AppServiceType::Web,
            super::service_config::ServiceType::Api => AppServiceType::Api,
            super::service_config::ServiceType::Worker => AppServiceType::Worker,
        }
    }
}

impl AppServiceEntry {
    /// Construct a scaffolded inline service entry for `floo init`.
    /// All optional fields default to `None` except `path`, `port`, and `ingress` (public).
    pub fn scaffold(
        service_type: AppServiceType,
        path: impl Into<String>,
        port: u16,
        env_file: Option<String>,
    ) -> Self {
        Self {
            service_type,
            path: Some(path.into()),
            dockerfile: None,
            repo: None,
            port: Some(port),
            ingress: Some(ServiceIngress::Public),
            env_file,
            cpu: None,
            resources: None,
            memory: None,
            max_instances: None,
            max_request_body_mb: None,
            request_timeout_seconds: None,
            min_instances: None,
            instances: None,
            dev_command: None,
            migrate_command: None,
            command: None,
            env: None,
        }
    }
}

pub fn load_app_config(dir: &Path) -> Result<Option<AppFileConfig>, FlooError> {
    let config_path = dir.join(super::APP_CONFIG_FILE);
    if !config_path.exists() {
        return Ok(None);
    }

    let content = std::fs::read_to_string(&config_path).map_err(|e| {
        FlooError::with_suggestion(
            ErrorCode::InvalidProjectConfig,
            format!("Failed to read {}: {e}", super::APP_CONFIG_FILE),
            format!("See {SCHEMA_URL} for the schema reference."),
        )
    })?;

    parse_app_config(&content).map(Some)
}

fn parse_app_config(content: &str) -> Result<AppFileConfig, FlooError> {
    let config: AppFileConfig = super::parse_config(super::APP_CONFIG_FILE, content)?;

    validate_app_config(&config)?;

    Ok(config)
}

/// The source table of an already-discovered managed declaration.
pub enum ManagedBlock<'a> {
    Named(&'a str),
    Legacy(&'a str),
}

/// Locate a managed declaration using TOML key spans, including quoted keys.
pub fn managed_block_line(
    path: &Path,
    block: ManagedBlock<'_>,
) -> Result<Option<usize>, FlooError> {
    #[derive(Deserialize)]
    struct Declarations {
        #[serde(default)]
        managed: HashMap<toml::Spanned<String>, ManagedServiceBlock>,
    }

    let content = std::fs::read_to_string(path).map_err(|error| {
        FlooError::new(
            ErrorCode::FileError,
            format!("Failed to read {}: {error}", path.display()),
        )
    })?;
    // The value deserializer used for schema validation discards source spans.
    // Deserialize from the source here so TOML owns syntax and location handling.
    let parse_error = |error| super::toml_parse_error(&path.display().to_string(), error);
    let span = match block {
        ManagedBlock::Named(name) => {
            let declarations: Declarations = toml::from_str(&content).map_err(parse_error)?;
            declarations
                .managed
                .keys()
                .find_map(|key| (key.get_ref() == name).then(|| key.span()))
        }
        ManagedBlock::Legacy(service_type) => {
            let tables: HashMap<toml::Spanned<String>, toml::Value> =
                toml::from_str(&content).map_err(parse_error)?;
            tables
                .keys()
                .find_map(|key| (key.get_ref() == service_type).then(|| key.span()))
        }
    };
    Ok(span.map(|span| {
        content[..span.start]
            .bytes()
            .filter(|b| *b == b'\n')
            .count()
            + 1
    }))
}

fn validate_app_config(config: &AppFileConfig) -> Result<(), FlooError> {
    if let Some(ref resources) = config.resources {
        validate_max_request_body_mb(resources.max_request_body_mb)?;
    }
    for (name, entry) in &config.services {
        validate_max_request_body_mb(entry.max_request_body_mb)?;
        // A repo declaration defaults its path to the repository root.
        if entry.path.is_none() && entry.repo.is_none() {
            return Err(FlooError::with_suggestion(
                ErrorCode::InvalidProjectConfig,
                format!(
                    "Service '{name}' in {} is missing 'path'.",
                    super::APP_CONFIG_FILE
                ),
                format!("Add path = \"./subdir\" to [services.{name}]."),
            ));
        }
        // `instances` is the Worker Pool's exact manual count; a web/api service is
        // request-autoscaled and has no such knob (getfloo/floo#1801). Reject it loudly
        // rather than accepting a key the deploy would silently ignore.
        if entry.instances.is_some() && entry.service_type != AppServiceType::Worker {
            return Err(FlooError::with_suggestion(
                ErrorCode::InvalidProjectConfig,
                format!(
                    "Service '{name}' in {} sets 'instances', which is only valid for type = \"worker\".",
                    super::APP_CONFIG_FILE
                ),
                format!(
                    "Remove instances from [services.{name}], or use min_instances/max_instances to set autoscaling bounds."
                ),
            ));
        }
        // The inverse: `min_instances` used to be the worker's instance count and is now
        // inert on that path. A silently-ignored key is how a customer ends up believing
        // a worker is pinned when nothing reads the value, so it is a hard error that
        // names its replacement. (`max_instances` on a worker stays accepted-and-advisory
        // — it predates this and floo-artifact declares it; tightening that is separate
        // cleanup, not part of #1801.)
        let min_instances = entry
            .min_instances
            .or(entry.resources.as_ref().and_then(|r| r.min_instances));
        if entry.service_type == AppServiceType::Worker && min_instances.is_some() {
            return Err(FlooError::with_suggestion(
                ErrorCode::InvalidProjectConfig,
                format!(
                    "Service '{name}' in {} is a worker and sets min_instances, which no longer controls a worker's instance count.",
                    super::APP_CONFIG_FILE
                ),
                format!("Replace it with instances = <n> in [services.{name}] (0 turns the worker off)."),
            ));
        }
        if let Some(ref env) = entry.env {
            env.validate(&format!("[services.{name}.env]"))?;
        }
    }
    if let Some(ref auth) = config.auth {
        auth.validate()?;
    }
    if let Some(ref edge) = config.edge {
        edge.validate("[edge]")?;
    }
    for (env_name, overrides) in &config.environments {
        if let Some(ref edge) = overrides.edge {
            edge.validate(&format!("[environments.{env_name}.edge]"))?;
        }
    }
    validate_managed_blocks(config)?;
    validate_domain_blocks(&config.domains)?;
    validate_worker_command_collision(config)?;
    Ok(())
}

/// Reject the silent worker-misboot class (#185 / #1009): a `worker` that shares a
/// build with a non-worker service — the same `(repo, path)` resolves to one
/// Dockerfile and therefore one CMD — but declares no production `command`. In
/// production it would boot that service's CMD instead of its own queue processor,
/// a silent failure (the queue is never drained). `command` is the version-controlled
/// differentiator. Mirrors the API gate in api/app/utils/tarball.py. No prod app uses
/// the legacy FLOO_PROCESS entrypoint switch, so there is no transitional case to
/// grandfather — clean hard error.
type ServiceBuildGroup<'a> = Vec<(&'a str, &'a AppServiceEntry)>;

/// A worker needing its own process because another service shares its build.
pub(crate) struct WorkerCommandCollision<'a> {
    pub worker_name: &'a str,
    path: String,
    others: Vec<&'a str>,
}

/// Find missing worker commands using the same build identity as validation.
pub(crate) fn worker_command_collisions(config: &AppFileConfig) -> Vec<WorkerCommandCollision<'_>> {
    // Group services by their resolved build identity. `path` defaults to "." when
    // omitted (server behavior), so two services with no explicit path collide.
    let mut builds: HashMap<(Option<&str>, String), ServiceBuildGroup> = HashMap::new();
    for (name, entry) in &config.services {
        // Canonicalize the build path the way the API gate does (tarball.py's
        // posixpath.normpath): collapse a leading "./", trailing/duplicate slashes,
        // and interior "." segments, so "api", "api/", "./api", "api/." and "././api"
        // all bucket as "api". A partial strip (just leading "./" + trailing "/")
        // would leave "api/." distinct and under-report a collision the API still
        // blocks, breaking the mirror.
        let raw = entry.path.as_deref().unwrap_or(".");
        let parts: Vec<&str> = raw
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .collect();
        let path = if parts.is_empty() {
            ".".to_string()
        } else {
            parts.join("/")
        };
        builds
            .entry((entry.repo.as_deref(), path))
            .or_default()
            .push((name.as_str(), entry));
    }
    let mut collisions = Vec::new();
    for ((_, path), members) in &builds {
        let mut others: Vec<&str> = members
            .iter()
            .filter(|(_, e)| e.service_type != AppServiceType::Worker)
            .map(|(n, _)| *n)
            .collect();
        if others.is_empty() {
            continue;
        }
        others.sort_unstable();
        for (worker_name, _) in members.iter().filter(|(_, entry)| {
            entry.service_type == AppServiceType::Worker && entry.command.is_none()
        }) {
            collisions.push(WorkerCommandCollision {
                worker_name,
                path: path.clone(),
                others: others.clone(),
            });
        }
    }
    collisions.sort_unstable_by_key(|collision| collision.worker_name);
    collisions
}

fn validate_worker_command_collision(config: &AppFileConfig) -> Result<(), FlooError> {
    if let Some(WorkerCommandCollision {
        worker_name,
        path,
        others,
    }) = worker_command_collisions(config).first()
    {
        return Err(FlooError::with_suggestion(
            ErrorCode::InvalidProjectConfig,
            format!(
                "Worker service '{worker_name}' shares build path '{path}' with [{}] \
                 — one Dockerfile, one CMD — but declares no production 'command'. In \
                 production it would run the same command as those services instead of \
                 its own worker process, so its queue is never drained (a silent failure).",
                others.join(", ")
            ),
            format!(
                "Add a production command to the worker, e.g. command = \"bundle exec sidekiq\" under [services.{worker_name}]."
            ),
        ));
    }
    Ok(())
}

/// Mirror the API's `engine` rules: Postgres only, `"neon"` or `"hybrid"`, and hybrid
/// without the Neon settings.
fn validate_postgres_engine(name: &str, block: &ManagedServiceBlock) -> Result<(), FlooError> {
    let invalid = |message: String, suggestion: &str| {
        Err(FlooError::with_suggestion(
            ErrorCode::InvalidProjectConfig,
            message,
            suggestion.to_string(),
        ))
    };
    match block.engine.as_deref() {
        None => Ok(()),
        Some(_) if block.service_type != "postgres" => invalid(
            format!("[managed.{name}].engine applies only to postgres"),
            "Remove engine from this block.",
        ),
        Some("neon") => Ok(()),
        Some("hybrid") => {
            let neon_only = [
                ("keep_warm", block.keep_warm.is_some()),
                ("size", block.size.is_some()),
                ("tier", block.tier.is_some()),
            ];
            match neon_only.into_iter().find(|(_, set)| *set) {
                Some((key, _)) => invalid(
                    format!("[managed.{name}].{key} is not available with engine = \"hybrid\""),
                    "Remove that key, or drop engine = \"hybrid\" to keep the database on Neon.",
                ),
                None => Ok(()),
            }
        }
        Some(_) => invalid(
            format!("[managed.{name}].engine must be \"neon\" or \"hybrid\""),
            "Set engine = \"neon\" or engine = \"hybrid\".",
        ),
    }
}

/// Validate `[managed.<name>]` blocks, mirroring the API's parse rules so local
/// preflight predicts what the deploy accepts: a known type, and no duplicate
/// `(type, name)` — including collisions with the legacy `[postgres]`/`[redis]`/
/// `[storage]` sections, which the server treats as the "default" instance of a type.
///
/// Tier values are intentionally not validated here: the valid set is plan-dependent
/// and owned by the API, so the deploy stays the single source of truth for tiers.
fn validate_managed_blocks(config: &AppFileConfig) -> Result<(), FlooError> {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for (legacy_type, present) in [
        ("postgres", config.postgres.is_some()),
        ("redis", config.redis.is_some()),
        ("storage", config.storage.is_some()),
    ] {
        if present {
            seen.insert((legacy_type.to_string(), "default".to_string()));
        }
    }

    for (name, block) in &config.managed {
        if !VALID_MANAGED_SERVICE_TYPES.contains(&block.service_type.as_str()) {
            return Err(FlooError::with_suggestion(
                ErrorCode::InvalidProjectConfig,
                format!(
                    "[managed.{name}] has invalid type {:?}. Must be one of {:?}.",
                    block.service_type, VALID_MANAGED_SERVICE_TYPES
                ),
                format!("Set type to \"postgres\", \"redis\", or \"storage\" in [managed.{name}]."),
            ));
        }
        validate_postgres_engine(name, block)?;
        if !seen.insert((block.service_type.clone(), name.clone())) {
            return Err(FlooError::with_suggestion(
                ErrorCode::InvalidProjectConfig,
                format!(
                    "Duplicate managed service: {} named '{name}' is declared twice \
                     (check for a clashing legacy [{}] section).",
                    block.service_type, block.service_type
                ),
                "Remove the duplicate [managed.<name>] block or the legacy section.".to_string(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
fn write_app_config(dir: &Path, config: &AppFileConfig) -> Result<(), FlooError> {
    write_app_config_with_header(dir, config, "")
}

/// Validate the serialized candidate through the loader parser and service
/// discovery before writing `floo.app.toml`, optionally with header comments.
///
/// `floo init` uses the header to make two non-obvious things impossible
/// to miss when the user opens the file: (1) deploys happen on `git push`,
/// and (2) `access_mode` is a real toml knob that lives in `[app]` (with
/// per-environment overrides under `[environments.<name>]`). Both points
/// were reported as friction on `floo-artifact` 2026-05-01 (`88e32b22`,
/// `c9b70eb5`), where the user only discovered them by digging into the
/// hosted docs. Subsequent writes (e.g. `floo env import`) call
/// `write_app_config` with no header to avoid re-stamping comments on
/// every save.
pub fn write_app_config_with_header(
    dir: &Path,
    config: &AppFileConfig,
    header: &str,
) -> Result<(), FlooError> {
    let config_path = dir.join(super::APP_CONFIG_FILE);
    let serialized = toml::to_string_pretty(config).map_err(|e| {
        FlooError::new(
            ErrorCode::ConfigWriteError,
            format!("Failed to serialize {}: {e}", super::APP_CONFIG_FILE),
        )
    })?;
    let content = if header.is_empty() {
        serialized
    } else {
        format!("{header}\n{serialized}")
    };
    let candidate = parse_app_config(&content)?;
    super::discover_services(&super::ResolvedApp {
        app_name: candidate.app.name.clone(),
        source: super::AppSource::AppFile,
        service_config: super::load_service_config(dir)?,
        app_config: Some(candidate),
        config_dir: dir.to_path_buf(),
    })?;
    std::fs::write(&config_path, content).map_err(|e| {
        FlooError::new(
            ErrorCode::ConfigWriteError,
            format!("Failed to write {}: {e}", super::APP_CONFIG_FILE),
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn test_network_section_passes_through_to_the_server() {
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let config = parse_app_config(
            r#"[app]
name = "my-app"
[services.web]
type = "web"
path = "."
port = 8080
[network]
static_egress = true
[network.tailscale]
auth_key_secret = "TAILSCALE_AUTHKEY"
forward = ["db.corp.internal:5432"]
"#,
        )
        .unwrap();
        let serialized = toml::to_string(&config).unwrap();
        let reloaded: AppFileConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(reloaded.network, config.network);
        let network = config.network.unwrap();
        assert_eq!(network["static_egress"].as_bool(), Some(true));
        assert_eq!(
            network["tailscale"]["forward"][0].as_str(),
            Some("db.corp.internal:5432")
        );
    }

    #[test]
    fn test_max_request_body_mb_app_manifest_round_trip_and_omission() {
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let dir = TempDir::new().unwrap();
        for value in [
            None,
            Some(1),
            Some(32),
            Some(super::super::service_config::MAX_REQUEST_BODY_MB_LIMIT),
        ] {
            let resource = value.map_or(String::new(), |v| format!("max_request_body_mb = {v}"));
            fs::write(
                dir.path().join(super::super::APP_CONFIG_FILE),
                format!(
                    r#"[app]
name = "my-app"
[resources]
{resource}
[services.api]
type = "api"
path = "."
port = 8000
{resource}
"#
                ),
            )
            .unwrap();
            let config = load_app_config(dir.path()).unwrap().unwrap();
            let serialized = toml::to_string(&config).unwrap();
            assert_eq!(serialized.contains("max_request_body_mb"), value.is_some());
            let reloaded: AppFileConfig = toml::from_str(&serialized).unwrap();
            assert_eq!(reloaded.resources.unwrap().max_request_body_mb, value);
            assert_eq!(reloaded.services["api"].max_request_body_mb, value);
            let json = serde_json::to_value(&config).unwrap();
            for resource in [&json["resources"], &json["services"]["api"]] {
                assert_eq!(
                    resource.get("max_request_body_mb").is_some(),
                    value.is_some()
                );
            }
        }
    }

    #[test]
    fn test_max_request_body_mb_app_manifest_rejects_invalid_values() {
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let dir = TempDir::new().unwrap();
        let limit = super::super::service_config::MAX_REQUEST_BODY_MB_LIMIT;
        for section in ["resources", "services.api"] {
            for value in [
                "0".to_string(),
                (limit + 1).to_string(),
                "-1".to_string(),
                "1.5".to_string(),
                "true".to_string(),
                "\"32\"".to_string(),
            ] {
                let service = if section == "services.api" {
                    "type = \"api\"\npath = \".\"\nport = 8000"
                } else {
                    ""
                };
                fs::write(
                    dir.path().join(super::super::APP_CONFIG_FILE),
                    format!(
                        r#"[app]
name = "my-app"
[{section}]
{service}
max_request_body_mb = {value}
"#
                    ),
                )
                .unwrap();
                let error = load_app_config(dir.path()).unwrap_err();
                assert_eq!(error.code, ErrorCode::InvalidProjectConfig);
                assert!(
                    error.message.contains(&format!(
                        "max_request_body_mb must be an integer between 1 and {limit}"
                    )),
                    "{section}, {value}: {error}"
                );
            }
        }
    }

    #[test]
    fn test_load_app_config_with_edge_policy() {
        // codex #1358 PR 3 P2: the server accepts [edge] +
        // [environments.<env>.edge]; the CLI parser must too, or a repo
        // using config-as-code breaks every CLI command that reads config.
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[edge]
default_action = "deny"

[[edge.rules]]
action = "allow"
cidr = "203.0.113.0/24"

[environments.prod.edge]
default_action = "allow"

[[environments.prod.edge.rules]]
action = "deny"
cidr = "198.51.100.0/24"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        let edge = config.edge.as_ref().unwrap();
        assert_eq!(edge.default_action.as_deref(), Some("deny"));
        assert_eq!(edge.rules[0].cidr, "203.0.113.0/24");
        let prod_edge = config.environments["prod"].edge.as_ref().unwrap();
        assert_eq!(prod_edge.rules[0].action, "deny");
    }

    #[test]
    fn test_load_app_config_rejects_bad_edge_action() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[[edge.rules]]
action = "permit"
cidr = "10.0.0.0/8"
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert!(err.message.contains("'permit'"), "got: {}", err.message);
    }

    #[test]
    fn test_load_app_config_minimal() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.app.name, "my-app");
        assert!(config.services.is_empty());
    }

    #[test]
    fn test_load_app_config_with_floo_managed_service() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[postgres]
tier = "hobby"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert!(config.services.is_empty());
        let pg = config.postgres.unwrap();
        assert_eq!(pg.tier.as_deref(), Some("hobby"));
    }

    fn write_app_toml(dir: &TempDir, body: &str) {
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            format!("[app]\nname = \"my-app\"\n\n{body}"),
        )
        .unwrap();
    }

    #[test]
    fn test_managed_block_named_parses() {
        let dir = TempDir::new().unwrap();
        write_app_toml(
            &dir,
            "[managed.primary]\ntype = \"postgres\"\ntier = \"standard\"\n",
        );
        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.managed.len(), 1);
        let block = &config.managed["primary"];
        assert_eq!(block.service_type, "postgres");
        assert_eq!(block.tier.as_deref(), Some("standard"));
    }

    #[test]
    fn test_managed_block_multiple_named_same_type() {
        let dir = TempDir::new().unwrap();
        write_app_toml(
            &dir,
            "[managed.primary]\ntype = \"postgres\"\n\n[managed.replica]\ntype = \"postgres\"\n",
        );
        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.managed.len(), 2);
    }

    #[test]
    fn test_managed_block_invalid_type_rejected() {
        let dir = TempDir::new().unwrap();
        write_app_toml(&dir, "[managed.db]\ntype = \"mysql\"\n");
        let err = load_app_config(dir.path()).unwrap_err();
        assert!(err.message.contains("invalid type"), "got: {}", err.message);
    }

    #[test]
    fn test_managed_block_engine_hybrid_parses() {
        let dir = TempDir::new().unwrap();
        write_app_toml(
            &dir,
            "[managed.db]\ntype = \"postgres\"\nengine = \"hybrid\"\n\n[managed.db.users]\n",
        );
        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.managed["db"].engine.as_deref(), Some("hybrid"));
        // Sign-in works on both engines, as on the API.
        assert!(config.managed["db"].users.is_some());
    }

    #[test]
    fn test_managed_block_engine_rules_match_the_api() {
        for (body, expected) in [
            (
                "type = \"postgres\"\nengine = \"aurora\"\n",
                "engine must be \"neon\" or \"hybrid\"",
            ),
            (
                "type = \"postgres\"\nengine = \"hybrid\"\nsize = \"small\"\n",
                "size is not available with engine = \"hybrid\"",
            ),
            (
                "type = \"postgres\"\nengine = \"hybrid\"\ntier = \"basic\"\n",
                "tier is not available with engine = \"hybrid\"",
            ),
        ] {
            let dir = TempDir::new().unwrap();
            write_app_toml(&dir, &format!("[managed.db]\n{body}"));
            let err = load_app_config(dir.path()).unwrap_err();
            assert!(err.message.contains(expected), "got: {}", err.message);
        }
    }

    #[test]
    fn test_managed_block_engine_rejected_off_postgres() {
        let dir = TempDir::new().unwrap();
        write_app_toml(
            &dir,
            "[managed.cache]\ntype = \"redis\"\nengine = \"hybrid\"\n",
        );
        let err = load_app_config(dir.path()).unwrap_err();
        assert!(
            err.message.contains("engine applies only to postgres"),
            "got: {}",
            err.message
        );
    }

    #[test]
    fn test_managed_block_missing_type_rejected() {
        let dir = TempDir::new().unwrap();
        // `type` is required by the schema → parse fails before validation runs.
        write_app_toml(&dir, "[managed.db]\ntier = \"basic\"\n");
        assert!(load_app_config(dir.path()).is_err());
    }

    #[test]
    fn test_managed_and_legacy_coexist() {
        let dir = TempDir::new().unwrap();
        write_app_toml(
            &dir,
            "[postgres]\ntier = \"hobby\"\n\n[managed.cache]\ntype = \"redis\"\n",
        );
        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert!(config.postgres.is_some());
        assert_eq!(config.managed.len(), 1);
    }

    #[test]
    fn test_managed_duplicate_of_legacy_default_rejected() {
        let dir = TempDir::new().unwrap();
        // legacy [postgres] is (postgres, "default"); [managed.default] of type postgres clashes.
        write_app_toml(
            &dir,
            "[postgres]\n\n[managed.default]\ntype = \"postgres\"\n",
        );
        let err = load_app_config(dir.path()).unwrap_err();
        assert!(
            err.message.to_lowercase().contains("duplicate"),
            "got: {}",
            err.message
        );
    }

    #[test]
    fn test_load_app_config_with_user_managed_service_path() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.api]
type = "api"
path = "./backend"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        let api = &config.services["api"];
        assert_eq!(api.service_type, AppServiceType::Api);
        assert_eq!(api.path.as_deref(), Some("./backend"));
        assert!(api.repo.is_none());
    }

    #[test]
    fn test_load_app_config_with_user_managed_service_repo() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.api]
type = "api"
repo = "myorg/my-api"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        let api = &config.services["api"];
        assert_eq!(api.repo.as_deref(), Some("myorg/my-api"));
        assert!(api.path.is_none());
    }

    #[test]
    fn test_load_app_config_accepts_path_and_repo() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.api]
type = "api"
path = "./backend"
port = 8000
repo = "myorg/my-api"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        let api = &config.services["api"];
        assert_eq!(api.path.as_deref(), Some("./backend"));
        assert_eq!(api.repo.as_deref(), Some("myorg/my-api"));
    }

    #[test]
    fn test_load_app_config_repo_without_path_in_inline_mode() {
        // When repo is set, path is optional (defaults to "." on the server)
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.web]
type = "web"
path = "./frontend"
port = 3000

[services.fixture]
type = "worker"
port = 9000
repo = "myorg/my-fixture"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        let fixture = &config.services["fixture"];
        assert!(fixture.path.is_none());
        assert_eq!(fixture.repo.as_deref(), Some("myorg/my-fixture"));
    }

    #[test]
    fn test_load_app_config_missing_returns_none() {
        let dir = TempDir::new().unwrap();
        let result = load_app_config(dir.path()).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_load_app_config_unknown_field_rejected() {
        let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
unknown = "bad"
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        let suggestion = err
            .suggestion
            .expect("unknown-field rejection must explain how to fix the manifest");
        assert!(
            suggestion.contains("`app.unknown`"),
            "suggestion should name the unknown key, got: {suggestion}"
        );
        assert!(
            !suggestion.contains("floo update"),
            "a typo should not suggest updating the CLI, got: {suggestion}"
        );
    }

    #[test]
    fn test_load_app_config_invalid_service_type() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.db]
type = "mysql"
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
    }

    #[test]
    fn test_write_and_reload_app_config() {
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let dir = TempDir::new().unwrap();
        let config = AppFileConfig {
            domains: Default::default(),
            app: AppFileAppSection {
                name: "roundtrip-app".to_string(),
                access_mode: None,
            },
            auth: None,
            github: None,
            routes: Vec::new(),
            network: None,
            preview: None,
            postgres: None,
            redis: None,
            storage: None,
            managed: HashMap::new(),
            edge: None,
            resources: None,
            cron: HashMap::new(),
            services: HashMap::from([(
                "web".to_string(),
                AppServiceEntry::scaffold(AppServiceType::Web, ".", 8080, None),
            )]),
            environments: HashMap::new(),
        };

        write_app_config(dir.path(), &config).unwrap();
        let loaded = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.app.name, "roundtrip-app");
        assert_eq!(loaded.services.len(), 1);
    }

    #[test]
    fn test_load_app_config_mixed_services() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "full-stack"

[postgres]

[redis]

[services.web]
type = "web"
path = "./frontend"

[services.api]
type = "api"
path = "./backend"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.services.len(), 2);
        assert!(config.postgres.is_some());
        assert!(config.redis.is_some());
        assert_eq!(config.services["web"].service_type, AppServiceType::Web);
        assert_eq!(config.services["api"].service_type, AppServiceType::Api);
    }

    #[test]
    fn test_load_app_config_with_access_mode_public() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
access_mode = "public"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.app.access_mode, Some(AppAccessMode::Public));
    }

    #[test]
    fn test_load_app_config_with_access_mode_accounts() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
access_mode = "accounts"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.app.access_mode, Some(AppAccessMode::Accounts));
    }

    #[test]
    fn test_load_app_config_with_access_mode_floo_accounts_alias() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
access_mode = "floo_accounts"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.app.access_mode, Some(AppAccessMode::Accounts));
    }

    #[test]
    fn test_app_access_mode_rejects_password() {
        let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let err = parse_app_config("[app]\nname = 'my-app'\naccess_mode = 'password'").unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains(
            "access_mode='password' is no longer supported. Valid values: public, accounts."
        ));
    }

    #[test]
    fn test_app_access_mode_rejects_sso() {
        let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let err = parse_app_config("[app]\nname = 'my-app'\naccess_mode = 'sso'").unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err
            .message
            .contains("access_mode='sso' is no longer supported. Valid values: public, accounts."));
    }

    #[test]
    fn test_environment_resources_parse() {
        let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let config = parse_app_config(
            "[app]\nname = 'my-app'\n[resources]\nmin_instances = 1\n\
             [environments.dev.resources]\nmin_instances = 0\ncpu = '1'",
        )
        .unwrap();
        let dev = config.environments["dev"].resources.as_ref().unwrap();
        assert_eq!(dev.min_instances, Some(0));
        assert_eq!(dev.cpu.as_deref(), Some("1"));
    }

    #[test]
    fn test_environment_resources_reject_unknown_keys() {
        let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let err = parse_app_config(
            "[app]\nname = 'my-app'\n[environments.dev.resources]\nmax_request_body_mb = 10",
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
    }

    #[test]
    fn test_environment_access_mode_rejects_password() {
        let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let err = parse_app_config(
            "[app]\nname = 'my-app'\n[environments.preview]\naccess_mode = 'password'",
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains(
            "access_mode='password' is no longer supported. Valid values: public, accounts."
        ));
    }

    #[test]
    fn test_environment_access_mode_rejects_sso() {
        let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let err =
            parse_app_config("[app]\nname = 'my-app'\n[environments.preview]\naccess_mode = 'sso'")
                .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err
            .message
            .contains("access_mode='sso' is no longer supported. Valid values: public, accounts."));
    }

    #[test]
    fn test_load_app_config_without_access_mode_defaults_none() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert!(config.app.access_mode.is_none());
    }

    #[test]
    fn test_load_app_config_with_service_ingress() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.worker]
type = "worker"
path = "./worker"
ingress = "internal"

[services.api]
type = "api"
path = "./backend"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        let worker = &config.services["worker"];
        assert_eq!(
            worker.ingress,
            Some(super::super::service_config::ServiceIngress::Internal)
        );
        let api = &config.services["api"];
        assert!(api.ingress.is_none());
    }

    #[test]
    fn test_worker_instances_parses() {
        // The whole point of the CLI half of getfloo/floo#1801: AppServiceEntry is
        // deny_unknown_fields, so until this field exists, a manifest declaring
        // `instances` fails to parse and breaks `floo check`/`floo status`.
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.worker]
type = "worker"
path = "./worker"
instances = 0
command = "python -m worker"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.services["worker"].instances, Some(0));
    }

    #[test]
    fn test_instances_rejected_on_non_worker() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.api]
type = "api"
path = "./api"
instances = 2
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains("only valid for type = \"worker\""));
    }

    #[test]
    fn test_min_instances_rejected_on_worker() {
        // min_instances used to be the worker's instance count. Now inert on that path,
        // so it must fail loudly and name its replacement rather than be ignored.
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.worker]
type = "worker"
path = "./worker"
min_instances = 2
command = "python -m worker"
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains("no longer controls"));
    }

    #[test]
    fn test_max_instances_still_accepted_on_worker() {
        // floo-artifact declares this today; #1801 must not break its deploys.
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.worker]
type = "worker"
path = "./worker"
max_instances = 1
command = "python -m worker"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.services["worker"].max_instances, Some(1));
    }

    #[test]
    fn test_load_app_config_invalid_access_mode() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
access_mode = "private"
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
    }

    #[test]
    fn test_load_app_config_inline_services_with_port() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[resources]
cpu = "1"
memory = "2Gi"

[services.api]
type = "api"
path = "./backend"
port = 8000
ingress = "public"
env_file = ".env"
cpu = "2"
max_instances = 5

[services.web]
type = "web"
path = "./frontend"
port = 3000
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.services.len(), 2);

        let api = &config.services["api"];
        assert_eq!(api.port, Some(8000));
        assert_eq!(api.env_file.as_deref(), Some(".env"));
        assert_eq!(api.cpu.as_deref(), Some("2"));
        assert_eq!(api.max_instances, Some(5));

        let web = &config.services["web"];
        assert_eq!(web.port, Some(3000));
        assert!(web.cpu.is_none());

        let res = config.resources.unwrap();
        assert_eq!(res.cpu.as_deref(), Some("1"));
        assert_eq!(res.memory.as_deref(), Some("2Gi"));
    }

    #[test]
    fn test_load_app_config_allows_mixed_service_declarations() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.api]
type = "web"
path = "./backend"
port = 8000

[services.web]
type = "worker"
path = "./frontend"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.services["web"].port, None);
        let resolved = super::super::resolve_app_context(dir.path(), None).unwrap();
        assert_eq!(super::super::discover_services(&resolved).unwrap().len(), 2);
    }

    #[test]
    fn test_worker_sharing_build_without_command_rejected() {
        // The floo-artifact shape: web + worker share path "." (one Dockerfile/CMD)
        // and the worker declares no command — it would boot the web process (#185/#1009).
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.web]
type = "web"
path = "."
port = 3000

[services.worker]
type = "worker"
path = "."
port = 3000
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains("worker"));
        assert!(err.message.contains("command"));
    }

    #[test]
    fn test_worker_with_command_accepted() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.web]
type = "web"
path = "."
port = 3000

[services.worker]
type = "worker"
path = "."
port = 3000
command = "bundle exec sidekiq"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(
            config.services["worker"].command.as_deref(),
            Some("bundle exec sidekiq")
        );
    }

    #[test]
    fn test_worker_collision_normalizes_equivalent_paths() {
        // web at "." and a command-less worker at "./" are the SAME build — the gate
        // must catch it (mirroring the API's path normalization), not be fooled by the
        // spelling. Without normalization the API blocks this but the local check passes.
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.web]
type = "web"
path = "."
port = 3000

[services.worker]
type = "worker"
path = "./"
port = 3000
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains("worker"));
        assert!(err.message.contains("command"));
    }

    #[test]
    fn test_worker_collision_normalizes_interior_dot_segments() {
        // web at "api" and a command-less worker at "api/." are the SAME build dir.
        // A partial strip would leave "api/." distinct and slip the gate; canonicalizing
        // interior "." segments (mirroring the API's posixpath.normpath) catches it.
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.web]
type = "web"
path = "api"
port = 3000

[services.worker]
type = "worker"
path = "api/."
port = 3000
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains("worker"));
        assert!(err.message.contains("command"));
    }

    #[test]
    fn test_worker_distinct_build_path_accepted() {
        // The floo-crm shape: each service its own path → its own Dockerfile/CMD.
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.web]
type = "web"
path = "./web"
port = 3000

[services.worker]
type = "worker"
path = "./worker"
port = 3000
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.services.len(), 2);
    }

    #[test]
    fn test_load_app_config_with_auth_redirect_uris() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
access_mode = "accounts"

[auth]
redirect_uris = ["http://localhost:3000/callback", "https://myapp.com/callback"]
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.app.access_mode, Some(AppAccessMode::Accounts));
        let auth = config.auth.unwrap();
        let uris = auth.redirect_uris.unwrap();
        assert_eq!(uris.len(), 2);
        assert_eq!(uris[0], "http://localhost:3000/callback");
    }

    #[test]
    fn test_load_app_config_with_auth_access_policy_open() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
access_mode = "accounts"

[auth]
access_policy = "open"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        let auth = config.auth.unwrap();
        assert_eq!(auth.access_policy.as_deref(), Some("open"));
    }

    #[test]
    fn test_load_app_config_rejects_unknown_access_policy() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
access_mode = "accounts"

[auth]
access_policy = "unknown"
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains("access_policy"));
    }

    #[test]
    fn test_load_app_config_domain_policy_without_domains_ok() {
        // access_policy = "domain" no longer requires allowed_domains in the
        // manifest (getfloo/floo#1458): the email allowlist is operational,
        // managed via the dashboard/API, so a manifest may declare the policy
        // and manage the domain list off-repo.
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
access_mode = "accounts"

[auth]
access_policy = "domain"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        let auth = config.auth.unwrap();
        assert_eq!(auth.access_policy.as_deref(), Some("domain"));
    }

    #[test]
    fn test_load_app_config_with_domains_block() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[domains."app.example.com"]
service = "web"

[domains."api.example.com"]

[domains."dev.example.com"]
environment = "dev"

[domains."www.example.com"]
environment = "prod"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert_eq!(config.domains.len(), 4);
        assert_eq!(
            config.domains["app.example.com"].service.as_deref(),
            Some("web")
        );
        assert_eq!(config.domains["app.example.com"].environment, None);
        assert_eq!(config.domains["api.example.com"].environment, None);
        assert_eq!(
            config.domains["dev.example.com"].environment,
            Some(DomainEnvironment::Dev)
        );
        assert_eq!(
            config.domains["www.example.com"].environment,
            Some(DomainEnvironment::Prod)
        );

        // An omitted environment stays omitted, so existing files round-trip unchanged.
        let serialized = toml::to_string(&config.domains["app.example.com"]).unwrap();
        assert_eq!(serialized.trim(), r#"service = "web""#);
        let serialized = toml::to_string(&config.domains["dev.example.com"]).unwrap();
        assert_eq!(serialized.trim(), r#"environment = "dev""#);
    }

    #[test]
    fn test_load_app_config_rejects_unknown_domain_environment() {
        let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"[app]
name = "my-app"
[domains."app.example.com"]
environment = "preview"
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(
            err.message
                .contains(r#"domain `environment` must be "dev" or "prod", got "preview""#),
            "got: {}",
            err.message
        );
        assert!(!err.suggestion.unwrap().contains("floo update"));
    }

    #[test]
    fn test_load_app_config_rejects_domain_enabled_with_removal_guidance() {
        let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"[app]
name = "my-app"
[domains."app.example.com"]
enabled = false
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains("unknown field `enabled`"));
        assert!(err
            .message
            .contains("remove the block to remove the domain"));
        assert!(!err.suggestion.unwrap().contains("floo update"));
    }

    #[test]
    fn test_load_app_config_rejects_domain_serving_with_removal_guidance() {
        let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"[app]
name = "my-app"
[domains."app.example.com"]
serving = "external"
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains("unknown field `serving`"));
        assert!(err
            .message
            .contains("remove the block to remove the domain"));
        assert!(!err.suggestion.unwrap().contains("floo update"));
    }

    #[test]
    fn test_load_app_config_rejects_invalid_domain_hostname() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[domains."NOT a hostname"]
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains("hostname"));
    }

    #[test]
    fn test_load_app_config_without_auth_section() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert!(config.auth.is_none());
    }

    #[test]
    fn test_load_app_config_with_github_section() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[github]
deploy_on_push = false
preview_environments = true
preview_ttl_hours = 48
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        let gh = config.github.unwrap();
        assert_eq!(gh.deploy_on_push, Some(false));
        assert_eq!(gh.preview_environments, Some(true));
        assert_eq!(gh.preview_ttl_hours, Some(48));
    }

    #[test]
    fn test_load_app_config_github_section_defaults_none() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        assert!(config.github.is_none());
    }

    #[test]
    fn test_load_app_config_github_unknown_field_rejected() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[github]
unknown_field = true
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
    }

    #[test]
    fn test_load_app_config_auth_unknown_field_rejected() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[auth]
bad_field = true
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
    }

    #[test]
    fn test_load_app_config_inline_service_with_env_contract() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.api]
type = "api"
path = "./backend"
port = 8000

[services.api.env]
required = ["STRIPE_SECRET_KEY", "JWT_SECRET"]
optional = ["SENTRY_DSN"]
managed = ["postgres", "redis:cache"]
"#,
        )
        .unwrap();

        let config = load_app_config(dir.path()).unwrap().unwrap();
        let api = config.services.get("api").expect("api service present");
        let env = api.env.as_ref().expect("env contract present");
        assert_eq!(env.required, vec!["STRIPE_SECRET_KEY", "JWT_SECRET"]);
        assert_eq!(env.optional, vec!["SENTRY_DSN"]);
        assert_eq!(
            env.normalized_managed("[services.api.env]").unwrap(),
            Some(vec!["postgres".to_string(), "redis:cache".to_string()])
        );
    }

    #[test]
    fn test_load_app_config_inline_service_env_contract_rejects_invalid_name() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(super::super::APP_CONFIG_FILE),
            r#"
[app]
name = "my-app"

[services.api]
type = "api"
path = "./backend"
port = 8000

[services.api.env]
required = ["BAD-NAME"]
"#,
        )
        .unwrap();

        let err = load_app_config(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        assert!(err.message.contains("[services.api.env]"));
        assert!(err.message.contains("'BAD-NAME'"));
    }
}
