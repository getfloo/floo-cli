use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process;

use crate::api_client::{EnvVarStorage, FlooClient};
use crate::api_types::ListEnvVarsResponse;
use crate::deploy_status;
use crate::errors::{ErrorCode, FlooError};
use crate::output;
use crate::project_config;
use serde::Serialize;

/// What makes changed env vars take effect. `floo deploy --restart` only
/// restarts dev; prod reads its env vars when a release reaches it.
fn deploy_hint(env: &str) -> &'static str {
    if env == "prod" {
        "Prod uses the new values from the app's next prod release: run `floo promote`, or for an app on your own GitHub repo, publish a GitHub release of a commit live in dev."
    } else {
        "Push a commit to deploy with the updated env vars. Once the app has a dev deploy, `floo deploy --restart` applies them without a code change."
    }
}
// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Validate that an `env_file` path from config stays within the project root.
///
/// Rejects absolute paths and paths that escape the project via `..`.
/// Returns the canonicalized path on success.
pub(crate) fn validate_env_file_path(
    env_file: &str,
    project_root: &Path,
) -> Result<PathBuf, String> {
    let p = Path::new(env_file);
    if p.is_absolute() {
        return Err(format!(
            "env_file must be a relative path, got absolute path: {env_file}"
        ));
    }
    let joined = project_root.join(env_file);
    let canonical = joined
        .canonicalize()
        .map_err(|e| format!("env_file '{}' could not be resolved: {e}", joined.display()))?;
    let root_canonical = project_root.canonicalize().map_err(|e| {
        format!(
            "Project root '{}' could not be resolved: {e}",
            project_root.display()
        )
    })?;
    if !canonical.starts_with(&root_canonical) {
        return Err(format!(
            "env_file '{}' resolves to '{}' which is outside the project directory.",
            env_file,
            canonical.display()
        ));
    }
    Ok(canonical)
}

/// Local attachment intent and environment shared by dev and one-shot commands.
pub(crate) struct LocalServiceEnv {
    pub managed: Option<Vec<String>>,
    required: Vec<String>,
    vars: HashMap<String, String>,
}

impl LocalServiceEnv {
    /// Load inline declarations first, then delegated config, without losing empty lists.
    pub fn load(entry: &project_config::AppServiceEntry, dir: &Path) -> Result<Self, FlooError> {
        let delegated = if entry.env.is_none() || entry.env_file.is_none() {
            project_config::load_service_config(dir)?
        } else {
            None
        };
        let contract = entry
            .env
            .as_ref()
            .or_else(|| delegated.as_ref().and_then(|c| c.env.as_ref()));
        let env_file = entry.env_file.as_deref().or_else(|| {
            delegated
                .as_ref()
                .and_then(|c| c.service.env_file.as_deref())
        });
        let mut vars = HashMap::new();
        if let Some(file) = env_file {
            let path = validate_env_file_path(file, dir)
                .map_err(|message| FlooError::new(ErrorCode::InvalidProjectConfig, message))?;
            vars.extend(read_env_file(&path)?);
        }
        // Explicit shell values override the local file; session values win at launch.
        vars.extend(std::env::vars());
        Ok(Self {
            managed: contract
                .map(|c| c.normalized_managed("local service env"))
                .transpose()?
                .flatten(),
            required: contract.map(|c| c.required.clone()).unwrap_or_default(),
            vars,
        })
    }

    /// Merge the session and dev port, then validate exactly the environment to launch.
    pub fn merge(
        &mut self,
        service: &str,
        session: &crate::api_types::DevSessionResponse,
        port: Option<u16>,
    ) -> Result<(), FlooError> {
        let session_vars = session.services.get(service).ok_or_else(|| {
            FlooError::new(
                ErrorCode::InternalError,
                format!("Dev session omitted service '{service}'."),
            )
        })?;
        self.vars.extend(session_vars.clone());
        if let Some(port) = port {
            self.vars.insert("PORT".into(), port.to_string());
        }
        let missing: Vec<&str> = self
            .required
            .iter()
            .filter(|key| self.vars.get(*key).is_none_or(String::is_empty))
            .map(String::as_str)
            .collect();
        if !missing.is_empty() {
            return Err(FlooError::new(
                ErrorCode::InvalidProjectConfig,
                format!(
                    "Service '{service}' is missing required environment variables: {}",
                    missing.join(", ")
                ),
            ));
        }
        Ok(())
    }

    /// Return the merged environment for the child process.
    pub fn vars(&self) -> &HashMap<String, String> {
        &self.vars
    }
}

fn format_target(app_name: &str, service_name: Option<&str>) -> String {
    match service_name {
        Some(sn) => format!("{app_name}/{sn}"),
        None => app_name.to_string(),
    }
}

#[derive(Serialize)]
struct FailedEnvTarget {
    target: String,
    outcome: TargetOutcome,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum TargetOutcome {
    Rejected,
    Unknown,
    CommittedResponseUnreadable,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum EnvUpdateState {
    NotStarted,
    NotUpdated,
    Partial,
    Complete,
    Unknown,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum RestartState {
    NotRequested,
    PreflightFailed,
    NotStarted,
    AttemptCreated,
    Started,
    Failed,
    Unknown,
}

impl RestartState {
    fn started(self) -> Option<bool> {
        match self {
            Self::NotStarted | Self::PreflightFailed => Some(false),
            Self::Started | Self::Failed => Some(true),
            Self::NotRequested | Self::AttemptCreated | Self::Unknown => None,
        }
    }
}

#[derive(Serialize)]
struct EnvSetFailureData {
    env_updated: Option<bool>,
    env_update_state: EnvUpdateState,
    restart_started: Option<bool>,
    restart_state: RestartState,
    results: Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failed_target: Option<FailedEnvTarget>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unattempted_targets: Vec<String>,
}

impl EnvSetFailureData {
    fn new(
        env_updated: Option<bool>,
        env_update_state: EnvUpdateState,
        restart_state: RestartState,
        results: Vec<serde_json::Value>,
        failed_target: Option<FailedEnvTarget>,
        unattempted_targets: Vec<String>,
    ) -> Self {
        Self {
            env_updated,
            env_update_state,
            restart_started: restart_state.started(),
            restart_state,
            results,
            failed_target,
            unattempted_targets,
        }
    }
}

/// Render `--services` and `--env` scope as a parenthesized suffix for dry-run
/// previews — e.g. " (services: api, web) (env: prod)".
///
/// Codex review flagged that env dry-run previews previously hid the actual
/// scope: `floo env set KEY=val --services api --env prod --dry-run` rendered
/// as "Would set KEY on app foo." even though the real command would only
/// touch the api service in prod. The preview must reflect the target the
/// real command would mutate, otherwise an agent or human verifying a prod
/// change can't tell from the preview that prod is what they're about to
/// touch.
fn format_env_scope(service_names: &[String], env: &str) -> String {
    let mut suffix = String::new();
    if !service_names.is_empty() {
        suffix.push_str(&format!(" (services: {})", service_names.join(", ")));
    }
    if env != "dev" {
        suffix.push_str(&format!(" (env: {env})"));
    }
    suffix
}

/// Resolve `--services` names to service IDs.
///
/// Returns a list of `(Option<service_id>, Option<service_name>)` pairs.
/// - App with 0 services and no `--services` → `[(None, None)]` (app-level)
/// - 1 service, no `--services` → auto-select `[(Some(uuid), Some(name))]`
/// - 2+ services, no `--services` → error
/// - `--services` provided → resolve each name to UUID
fn resolve_service_ids(
    client: &FlooClient,
    app_id: &str,
    app_name: &str,
    service_names: &[String],
) -> Vec<(Option<String>, Option<String>)> {
    let result = match client.list_services(app_id, None) {
        Ok(r) => r,
        Err(e) => {
            output::error(&e.message, &ErrorCode::from_api(&e.code), None);
            process::exit(1);
        }
    };

    let services = &result.services;

    if service_names.is_empty() {
        match services.len() {
            0 => return vec![(None, None)],
            1 => {
                let svc = &services[0];
                return vec![(Some(svc.id.clone()), Some(svc.name.clone()))];
            }
            _ => {
                let names: Vec<&str> = services.iter().map(|s| s.name.as_str()).collect();
                output::error(
                    &format!(
                        "App '{app_name}' has multiple services. Specify which with --services."
                    ),
                    &ErrorCode::MultipleServices,
                    Some(&format!("Available services: {}", names.join(", "))),
                );
                process::exit(1);
            }
        }
    }

    service_names
        .iter()
        .map(|name| {
            let found = services.iter().find(|s| s.name == *name);
            match found {
                Some(svc) => (Some(svc.id.clone()), Some(name.clone())),
                None => {
                    let available: Vec<&str> = services.iter().map(|s| s.name.as_str()).collect();
                    output::error(
                        &format!("Service '{name}' not found on app '{app_name}'."),
                        &ErrorCode::ServiceNotFound,
                        Some(&format!("Available services: {}", available.join(", "))),
                    );
                    process::exit(1);
                }
            }
        })
        .collect()
}

fn resolve_single_service(
    client: &FlooClient,
    app_id: &str,
    app_name: &str,
    service_flag: Option<&str>,
) -> (Option<String>, Option<String>) {
    let names = match service_flag {
        Some(name) => vec![name.to_string()],
        None => vec![],
    };
    let ids = resolve_service_ids(client, app_id, app_name, &names);
    ids.into_iter().next().unwrap_or_else(|| {
        output::error(
            "Service resolution returned no results.",
            &ErrorCode::InternalError,
            Some("This is a bug. Please report it."),
        );
        process::exit(1);
    })
}

fn parse_env_file(path: &Path) -> Vec<(String, String)> {
    read_env_file(path).unwrap_or_else(|e| {
        output::error(&e.message, &e.code, e.suggestion.as_deref());
        process::exit(1);
    })
}

pub(crate) fn read_env_file(path: &Path) -> Result<Vec<(String, String)>, FlooError> {
    let content = match std::fs::read_to_string(path) {
        Ok(c) => c,
        Err(e) => {
            let msg = match e.kind() {
                std::io::ErrorKind::NotFound => {
                    format!("File not found: {}", path.display())
                }
                std::io::ErrorKind::PermissionDenied => {
                    format!("Permission denied reading: {}", path.display())
                }
                _ => format!("Failed to read {}: {e}", path.display()),
            };
            return Err(FlooError::with_suggestion(
                ErrorCode::EnvFileNotFound,
                msg,
                "Check the file path and permissions.",
            ));
        }
    };

    let mut vars = Vec::new();
    let mut bad_lines = Vec::new();

    for (line_num, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let trimmed = trimmed.strip_prefix("export ").unwrap_or(trimmed);
        match trimmed.split_once('=') {
            Some((key, value)) => {
                let key = key.trim().to_uppercase();
                let mut value = value.trim().to_string();
                if (value.starts_with('"') && value.ends_with('"'))
                    || (value.starts_with('\'') && value.ends_with('\''))
                {
                    value = value[1..value.len() - 1].to_string();
                }
                vars.push((key, value));
            }
            None => {
                bad_lines.push(line_num + 1);
            }
        }
    }

    if !bad_lines.is_empty() {
        return Err(FlooError::with_suggestion(
            ErrorCode::EnvParseError,
            format!(
                "Malformed lines in {}: line(s) {}",
                path.display(),
                bad_lines
                    .iter()
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            "Each non-comment line must be in KEY=VALUE format.",
        ));
    }

    if vars.is_empty() {
        return Err(FlooError::with_suggestion(
            ErrorCode::EnvParseError,
            format!("No valid KEY=VALUE pairs found in {}.", path.display()),
            "Ensure the file contains lines in KEY=VALUE format.",
        ));
    }

    Ok(vars)
}

/// Strip a single trailing newline (`\n` or `\r\n`) from a value read off a
/// side channel. `echo "$SECRET"` and most editors append one; stripping
/// exactly one keeps the common case ergonomic without mangling a value whose
/// content genuinely contains newlines. Documented on the `--stdin` /
/// `--value-file` flags so the behavior is not a surprise.
fn strip_one_trailing_newline(mut s: String) -> String {
    if s.ends_with('\n') {
        s.pop();
        if s.ends_with('\r') {
            s.pop();
        }
    }
    s
}

/// Read an env-var value from stdin (`--stdin`). Used to keep secrets out of
/// argv / shell history / `ps`.
///
/// At a terminal, prompt for the value with input hidden and finish on Enter,
/// so pasting a secret and pressing Enter works. Piped input is read to EOF so
/// multi-line values (PEM keys, JSON) survive.
fn read_stdin_value(key: &str) -> String {
    use std::io::{IsTerminal, Read};
    let stdin = std::io::stdin();
    let read = if stdin.is_terminal() {
        let value =
            rpassword::prompt_password(format!("Value for {key} (hidden, Enter to finish): "));
        if matches!(&value, Ok(v) if v.is_empty()) {
            output::error(
                &format!("No value entered for {key}."),
                &ErrorCode::InvalidFormat,
                Some("Paste the value, then press Enter."),
            );
            process::exit(1);
        }
        value
    } else {
        let mut buf = String::new();
        stdin
            .lock()
            .read_to_string(&mut buf)
            .map(|_| strip_one_trailing_newline(buf))
    };
    match read {
        Ok(value) => value,
        Err(e) => {
            output::error(
                &format!("Failed to read value from stdin: {e}"),
                &ErrorCode::FileError,
                Some("Pipe the value in, e.g. printf %s \"$SECRET\" | floo env set KEY --stdin"),
            );
            process::exit(1);
        }
    }
}

/// Read an env-var value from a file (`--value-file PATH`).
fn read_value_file(path: &Path) -> String {
    match std::fs::read_to_string(path) {
        Ok(c) => strip_one_trailing_newline(c),
        Err(e) => {
            let msg = match e.kind() {
                std::io::ErrorKind::NotFound => format!("Value file not found: {}", path.display()),
                std::io::ErrorKind::PermissionDenied => {
                    format!("Permission denied reading: {}", path.display())
                }
                _ => format!("Failed to read {}: {e}", path.display()),
            };
            output::error(
                &msg,
                &ErrorCode::FileError,
                Some("Check the file path and permissions."),
            );
            process::exit(1);
        }
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// Value cell for list tables: the fixed mask, with an explicit secret
/// marker so a user knows `env get` will refuse rather than return it.
fn masked_cell(ev: &crate::api_types::EnvVar) -> String {
    let base = ev.masked_value.as_deref().unwrap_or("-");
    if ev.is_secret {
        format!("{base} (secret)")
    } else {
        base.to_string()
    }
}

/// The `is_secret` that `--secret` / `--config` asked for. `None` lets the API
/// decide: a new key becomes a secret unless it has a build-time prefix, and
/// an existing key keeps its type.
pub fn requested_is_secret(secret: bool, config: bool) -> Option<bool> {
    match (secret, config) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    }
}

fn type_clause(secret: Option<bool>) -> &'static str {
    match secret {
        Some(true) => " as secret",
        Some(false) => " as config",
        None => "",
    }
}

/// Where `env set` reads the value from. `--stdin` and `--value-file` are
/// mutually exclusive in clap; this enum makes the invalid pair unrepresentable
/// past the CLI boundary.
pub enum ValueSource<'a> {
    /// Value inline in the `KEY=VALUE` positional.
    Inline,
    /// Value from stdin (`--stdin`).
    Stdin,
    /// Value from a file (`--value-file PATH`).
    File(&'a Path),
}

pub fn set(
    key_value: &str,
    app_flag: Option<&str>,
    service_names: &[String],
    restart: bool,
    env: &str,
    value_source: &ValueSource,
    storage: &EnvVarStorage,
) {
    let secret = storage.is_secret;
    let from_side_channel = !matches!(value_source, ValueSource::Inline);

    // Resolve the key. With `--stdin` / `--value-file` the positional is the
    // bare KEY and the value arrives off the command line, keeping secrets out
    // of argv, shell history, and `ps` (#1152). Otherwise it is `KEY=VALUE`.
    let key = if from_side_channel {
        if key_value.contains('=') {
            output::error(
                "With --stdin or --value-file, pass the key only (no =VALUE).",
                &ErrorCode::InvalidFormat,
                Some("Example: printf %s \"$SECRET\" | floo env set API_KEY --stdin"),
            );
            process::exit(1);
        }
        key_value.to_uppercase()
    } else {
        if !key_value.contains('=') {
            output::error(
                "Invalid format. Use KEY=VALUE (or KEY with --stdin / --value-file).",
                &ErrorCode::InvalidFormat,
                Some("Example: floo env set DATABASE_URL=postgres://..."),
            );
            process::exit(1);
        }
        key_value.split_once('=').unwrap().0.to_uppercase()
    };

    if restart && env != "dev" {
        output::error(
            "`--restart` only targets dev, so it cannot be combined with another `--env`.",
            &ErrorCode::InvalidArguments,
            Some("Set the value without `--restart`. The next release applies prod env changes."),
        );
        process::exit(1);
    }

    if output::is_dry_run_mode() {
        // Dry-run mutates nothing, so it must NOT consume stdin or read the
        // file — it previews the key/target only.
        let target = app_flag.unwrap_or("(reads from config)");
        let scope = format_env_scope(service_names, env);
        let restart_clause = if restart { " and restart" } else { "" };
        let source = match value_source {
            ValueSource::Stdin => " (value from stdin)",
            ValueSource::File(_) => " (value from file)",
            ValueSource::Inline => "",
        };
        let secret_clause = type_clause(secret);
        let preview =
            format!("Would set {key}{secret_clause} on {target}{scope}{restart_clause}{source}.");
        output::dry_run_preview(
            &preview,
            serde_json::json!({
                "action": "env_set",
                "key": key,
                "app": app_flag,
                "services": service_names,
                "env": env,
                "will_restart": restart,
                "is_secret": secret,
                "allowed_hosts": storage.allowed_hosts,
                "value_source": match value_source {
                    ValueSource::Stdin => "stdin",
                    ValueSource::File(_) => "file",
                    ValueSource::Inline => "inline",
                },
            }),
        );
        return;
    }

    super::require_auth();

    let client = super::init_client(None);
    let (app_id, app_name) = super::resolve_app_from_config(&client, app_flag);
    let targets = resolve_service_ids(&client, &app_id, &app_name, service_names);
    let target_names: Vec<String> = targets
        .iter()
        .map(|(_, service_name)| format_target(&app_name, service_name.as_deref()))
        .collect();

    if restart {
        let services = (!service_names.is_empty()).then_some(service_names);
        match client.preflight_restart(&app_id, services) {
            Ok(()) => {}
            // Compatibility with API revisions that predate restart preflight:
            // fall back only for FastAPI's generic missing-route response.
            Err(e) if e.is_missing_route() => {}
            Err(e) => {
                let is_active_deploy = e.code == "DEPLOY_IN_PROGRESS";
                let message = if is_active_deploy {
                    "Restart did not start because a deploy is already in progress. No env values were changed."
                } else {
                    "Restart preflight failed. No env values were changed."
                };
                let suggestion = if is_active_deploy {
                    "Wait for the active deploy to finish, then retry."
                } else {
                    "Resolve the restart error, then retry."
                };
                output::error_with_data(
                    message,
                    &ErrorCode::from_api(&e.code),
                    Some(suggestion),
                    Some(output::to_value(&EnvSetFailureData::new(
                        Some(false),
                        EnvUpdateState::NotStarted,
                        if is_active_deploy {
                            RestartState::NotStarted
                        } else {
                            RestartState::PreflightFailed
                        },
                        Vec::new(),
                        None,
                        target_names.clone(),
                    ))),
                );
                process::exit(1);
            }
        }
    }

    // Read the side-channel value only AFTER every "this set can't run" check
    // (auth, app/target resolution, restart preflight) has passed. Reading first
    // would prompt for an interactive `--stdin` value — or consume a secret
    // file/FIFO — for a logged-out user, an invalid target, or a blocked
    // restart, then error anyway (codex #1152, getfloo/floo#1779). Dry-run
    // already returned above without reading.
    let value: String = match value_source {
        ValueSource::Stdin => read_stdin_value(&key),
        ValueSource::File(path) => read_value_file(path),
        ValueSource::Inline => key_value.split_once('=').unwrap().1.to_string(),
    };

    let mut results: Vec<serde_json::Value> = Vec::new();
    for (index, (service_id, service_name)) in targets.iter().enumerate() {
        match client.set_env_var(&app_id, &key, &value, service_id.as_deref(), env, storage) {
            Ok(result) => {
                let target = format_target(&app_name, service_name.as_deref());
                let marker = if result.is_secret { " (secret)" } else { "" };
                results.push(output::to_value(&result));
                if !output::is_json_mode() {
                    output::success(&format!("Set {key}{marker} on {target}."), None);
                }
            }
            Err(e) => {
                let target = target_names[index].clone();
                let unattempted_targets = target_names[index + 1..].to_vec();
                let prior_count = results.len();
                let outcome = if e.code == "PARSE_ERROR" && (200..400).contains(&e.status_code) {
                    TargetOutcome::CommittedResponseUnreadable
                } else if (400..500).contains(&e.status_code) {
                    TargetOutcome::Rejected
                } else {
                    TargetOutcome::Unknown
                };
                let current_committed = outcome == TargetOutcome::CommittedResponseUnreadable;
                let has_confirmed_write = prior_count > 0 || current_committed;
                let env_updated = if has_confirmed_write {
                    Some(true)
                } else if outcome == TargetOutcome::Unknown {
                    None
                } else {
                    Some(false)
                };
                let env_update_state = if outcome == TargetOutcome::Unknown {
                    EnvUpdateState::Unknown
                } else if outcome == TargetOutcome::Rejected && has_confirmed_write {
                    EnvUpdateState::Partial
                } else if has_confirmed_write && unattempted_targets.is_empty() {
                    EnvUpdateState::Complete
                } else if has_confirmed_write {
                    EnvUpdateState::Partial
                } else {
                    EnvUpdateState::NotUpdated
                };
                let restart_suffix = if restart {
                    " Restart did not start."
                } else {
                    ""
                };
                let message = match outcome {
                    TargetOutcome::CommittedResponseUnreadable => format!(
                        "Saved {key} on {target}, but its response could not be read.{restart_suffix}"
                    ),
                    TargetOutcome::Rejected if prior_count > 0 => format!(
                        "Saved {key} on {prior_count} target(s), then the update failed on {target}: {}{restart_suffix}",
                        e.message
                    ),
                    TargetOutcome::Rejected => format!(
                        "Could not save {key} on {target}: {}{restart_suffix}",
                        e.message
                    ),
                    TargetOutcome::Unknown if prior_count > 0 => format!(
                        "Saved {key} on {prior_count} target(s). The update outcome for {target} is unknown: {}{restart_suffix}",
                        e.message
                    ),
                    TargetOutcome::Unknown => format!(
                        "The update outcome for {target} is unknown: {}{restart_suffix}",
                        e.message
                    ),
                };
                let suggestion = if outcome == TargetOutcome::Unknown {
                    Some("Check `floo env list` before retrying.")
                } else {
                    None
                };
                output::error_with_data(
                    &message,
                    &ErrorCode::from_api(&e.code),
                    suggestion,
                    Some(output::to_value(&EnvSetFailureData::new(
                        env_updated,
                        env_update_state,
                        if restart {
                            RestartState::NotStarted
                        } else {
                            RestartState::NotRequested
                        },
                        results,
                        Some(FailedEnvTarget { target, outcome }),
                        unattempted_targets,
                    ))),
                );
                process::exit(1);
            }
        }
    }

    // One invocation, one JSON object (#203): the per-target loop above only
    // prints in human mode; JSON aggregates here. A single target keeps the
    // bare-object shape existing consumers parse; multiple targets nest under
    // "results". The --restart path emits its own combined object below.
    if output::is_json_mode() && !restart {
        let data = if results.len() == 1 {
            results.remove(0)
        } else {
            serde_json::json!({"results": results})
        };
        output::success(&format!("Set {key}."), Some(data));
    }

    if !restart && !output::is_json_mode() {
        output::info(deploy_hint(env), None);
    }

    if restart {
        let svcs = if service_names.is_empty() {
            None
        } else {
            Some(service_names)
        };

        let spinner = output::Spinner::new("Restarting...");
        let deploy_data = match client.restart_app(&app_id, svcs) {
            Ok(d) => {
                spinner.finish();
                d
            }
            Err(e) => {
                spinner.finish();
                let (restart_state, message, suggestion) = match e.code.as_str() {
                        "DEPLOY_IN_PROGRESS" => (
                            RestartState::NotStarted,
                            format!(
                                "Saved {key} on {} target(s), but restart did not start: {}",
                                results.len(),
                                e.message
                            ),
                            Some("Wait for the active deploy to finish, then push a commit or run `floo deploy --restart`."),
                        ),
                        "RESTART_DISPATCH_FAILED" => (
                            RestartState::AttemptCreated,
                            format!(
                                "Saved {key} on {} target(s). A restart attempt was created, but dispatch outcome is unknown: {}",
                                results.len(),
                                e.message
                            ),
                            Some("Check `floo deploys` before retrying."),
                        ),
                        "RESTART_PIPELINE_FAILED" => (
                            RestartState::Failed,
                            format!(
                                "Saved {key} on {} target(s). Restart started and failed: {}",
                                results.len(),
                                e.message
                            ),
                            Some("Run `floo logs` for details."),
                        ),
                        "PARSE_ERROR" if (200..400).contains(&e.status_code) => (
                            RestartState::Started,
                            format!(
                                "Saved {key} on {} target(s). Restart started, but its response could not be read.",
                                results.len()
                            ),
                            Some("Check `floo deploys` before retrying."),
                        ),
                        _ => (
                            RestartState::Unknown,
                            format!(
                                "Saved {key} on {} target(s). Restart outcome is unknown: {}",
                                results.len(),
                                e.message
                            ),
                            Some("Check `floo deploys` before retrying."),
                        ),
                    };
                output::error_with_data(
                    &message,
                    &ErrorCode::from_api(&e.code),
                    suggestion,
                    Some(output::to_value(&EnvSetFailureData::new(
                        Some(true),
                        EnvUpdateState::Complete,
                        restart_state,
                        results,
                        None,
                        Vec::new(),
                    ))),
                );
                process::exit(1);
            }
        };

        let final_status = deploy_data
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let url = deploy_data
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("(no URL)");

        // Multi-target restarts previously reported only the LAST target's
        // env result; carry all of them (single target keeps the bare shape).
        let env_payload = if results.len() == 1 {
            results.remove(0)
        } else {
            serde_json::Value::Array(results)
        };
        if deploy_status::is_failure(final_status) {
            output::error_with_data(
                "Restart failed.",
                &ErrorCode::RestartFailed,
                Some("Run `floo logs` for details."),
                Some(serde_json::json!({"env": env_payload, "deploy": deploy_data})),
            );
            process::exit(1);
        }

        // A 202 response confirms the restart attempt started, not that it has
        // already reached LIVE. Keep this command to one JSON document and let
        // `floo status --wait` own completion streaming.
        let restart_msg = match final_status {
            "cancelled" => {
                "Restart cancelled: its target environment was removed before it ran.".to_string()
            }
            "superseded" => "Restart superseded by a newer deploy.".to_string(),
            "live" => format!("Restarted {url}"),
            _ => "Restart started.".to_string(),
        };
        output::success(
            &restart_msg,
            Some(serde_json::json!({"env": env_payload, "deploy": deploy_data})),
        );
    }
}

pub fn list(app_flag: Option<&str>, service_names: &[String], env: &str) {
    super::require_auth();
    let client = super::init_client(None);
    let (app_id, app_name) = super::resolve_app_from_config(&client, app_flag);

    // No `--services` => "list all env vars" (the documented behavior, and the
    // `--help` example). A multi-service app no longer errors with
    // MULTIPLE_SERVICES; it reads every service's vars plus app-level in one
    // pass (#1152). With `--services`, each named service is listed in turn.
    if service_names.is_empty() {
        list_all_services(&client, &app_id, &app_name, env);
        return;
    }

    let targets = resolve_service_ids(&client, &app_id, &app_name, service_names);

    if output::is_json_mode() {
        // One invocation, one JSON object (#203): aggregate every target's
        // rows instead of emitting one payload per service. App-level rows
        // appear in each per-service read, so dedupe by (key, service_id) —
        // the API's own uniqueness boundary. Shape stays {"env_vars": [...]},
        // identical to the single-target payload.
        let mut seen: HashSet<(String, Option<String>)> = HashSet::new();
        let mut merged = ListEnvVarsResponse {
            env_vars: Vec::new(),
        };
        for (service_id, _) in &targets {
            let result = match client.list_env_vars(&app_id, service_id.as_deref(), env) {
                Ok(r) => r,
                Err(e) => {
                    output::error(&e.message, &ErrorCode::from_api(&e.code), None);
                    process::exit(1);
                }
            };
            for ev in result.env_vars {
                if seen.insert((ev.key.clone(), ev.service_id.clone())) {
                    merged.env_vars.push(ev);
                }
            }
        }
        let msg = if merged.env_vars.is_empty() {
            "No env vars.".to_string()
        } else {
            format!("{} env var(s).", merged.env_vars.len())
        };
        output::success(&msg, Some(output::to_value(&merged)));
        return;
    }

    for (service_id, service_name) in &targets {
        let result = match client.list_env_vars(&app_id, service_id.as_deref(), env) {
            Ok(r) => r,
            Err(e) => {
                output::error(&e.message, &ErrorCode::from_api(&e.code), None);
                process::exit(1);
            }
        };

        let target = format_target(&app_name, service_name.as_deref());

        if result.env_vars.is_empty() {
            output::info(&format!("No environment variables set on {target}."), None);
            continue;
        }

        let rows: Vec<Vec<String>> = result
            .env_vars
            .iter()
            .map(|ev| vec![ev.key.clone(), masked_cell(ev)])
            .collect();

        output::table(&["Key", "Value"], &rows, Some(output::to_value(&result)));
    }
}

/// List every env var on the app — app-level plus every service's — in a single
/// read. The API returns all vars when `service_id` is omitted.
///
/// Scope labelling is by construction, not a heuristic: a row's scope (app-level
/// vs which service) is ambiguous exactly when the app HAS a service — then
/// "app-level vs service-scoped" is a real distinction every row needs spelled
/// out. A service-less app has a single possible scope (app-level), so it gets
/// the plain `Key`/`Value` table. `services.is_empty()` is the whole rule; the
/// earlier scope-count / span conditions were guard-pile refinements that each
/// left another row-shape unlabelled (#1152 architectural pause).
fn list_all_services(client: &FlooClient, app_id: &str, app_name: &str, env: &str) {
    let result = match client.list_env_vars(app_id, None, env) {
        Ok(r) => r,
        Err(e) => {
            output::error(&e.message, &ErrorCode::from_api(&e.code), None);
            process::exit(1);
        }
    };

    if result.env_vars.is_empty() {
        if output::is_json_mode() {
            output::success("No env vars.", Some(serde_json::json!({"env_vars": []})));
        } else {
            output::info(
                &format!("No environment variables set on {app_name}."),
                None,
            );
        }
        return;
    }

    let services = match client.list_services(app_id, None) {
        Ok(r) => r.services,
        Err(e) => {
            output::error(&e.message, &ErrorCode::from_api(&e.code), None);
            process::exit(1);
        }
    };

    if services.is_empty() {
        let rows: Vec<Vec<String>> = result
            .env_vars
            .iter()
            .map(|ev| vec![ev.key.clone(), masked_cell(ev)])
            .collect();
        output::table(&["Key", "Value"], &rows, Some(output::to_value(&result)));
        return;
    }

    let service_name = |service_id: &Option<String>| -> String {
        match service_id {
            Some(id) => services
                .iter()
                .find(|s| s.id == *id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "(unknown)".to_string()),
            None => "(app)".to_string(),
        }
    };

    let rows: Vec<Vec<String>> = result
        .env_vars
        .iter()
        .map(|ev| {
            vec![
                ev.key.clone(),
                service_name(&ev.service_id),
                masked_cell(ev),
            ]
        })
        .collect();

    output::table(
        &["Key", "Service", "Value"],
        &rows,
        Some(output::to_value(&result)),
    );
}

pub fn remove(key: &str, app_flag: Option<&str>, service_names: &[String], env: &str) {
    let key = key.to_uppercase();

    if output::is_dry_run_mode() {
        let target = app_flag.unwrap_or("(reads from config)");
        let scope = format_env_scope(service_names, env);
        let preview = format!("Would remove {key} from {target}{scope}.");
        output::dry_run_preview(
            &preview,
            serde_json::json!({
                "action": "env_remove",
                "key": key,
                "app": app_flag,
                "services": service_names,
                "env": env,
            }),
        );
        return;
    }

    super::require_auth();

    let client = super::init_client(None);
    let (app_id, app_name) = super::resolve_app_from_config(&client, app_flag);
    let targets = resolve_service_ids(&client, &app_id, &app_name, service_names);

    let mut removed_from: Vec<String> = Vec::new();
    for (service_id, service_name) in &targets {
        if let Err(e) = client.delete_env_var(&app_id, &key, service_id.as_deref(), env) {
            output::error(&e.message, &ErrorCode::from_api(&e.code), None);
            process::exit(1);
        }

        let target = format_target(&app_name, service_name.as_deref());
        if output::is_json_mode() {
            removed_from.push(target);
        } else {
            output::success(&format!("Removed {key} from {target}."), None);
        }
    }

    // One invocation, one JSON object (#203). Single target keeps the bare
    // {"key": ...} shape; multiple targets add where the key was removed from.
    if output::is_json_mode() {
        let data = if removed_from.len() == 1 {
            serde_json::json!({"key": key})
        } else {
            serde_json::json!({"key": key, "removed_from": removed_from})
        };
        output::success(&format!("Removed {key}."), Some(data));
    }
}

pub fn get(key: &str, app_flag: Option<&str>, service_flag: Option<&str>, env: &str) {
    let key = key.to_uppercase();
    super::require_auth();

    let client = super::init_client(None);
    let (app_id, app_name) = super::resolve_app_from_config(&client, app_flag);
    let (service_id, _service_name) =
        resolve_single_service(&client, &app_id, &app_name, service_flag);

    let result = match client.get_env_var(&app_id, &key, service_id.as_deref(), env) {
        Ok(r) => r,
        Err(e) => {
            // A secret refuses reads by design; point at the two recovery
            // paths instead of leaving a bare API error.
            let suggestion = if e.code == "ENV_VAR_WRITE_ONLY" {
                Some(format!(
                    "{key} is a secret; secrets cannot be read back. Overwrite it with `floo env set {key} --stdin` or remove it with `floo env unset {key}`."
                ))
            } else {
                None
            };
            output::error(
                &e.message,
                &ErrorCode::from_api(&e.code),
                suggestion.as_deref(),
            );
            process::exit(1);
        }
    };

    let value = result.value.as_deref().unwrap_or_else(|| {
        output::error(
            "Response missing 'value' field.",
            &ErrorCode::ParseError,
            Some("This is a bug. Please report it."),
        );
        process::exit(1);
    });

    if output::is_json_mode() {
        // JSON mode redacts secret-shaped values at the `print_json` boundary
        // (unless `--reveal-secrets`) and stamps `contains_secrets`. Leave it to
        // that chokepoint so `env get --json` matches every other command.
        output::success(
            &format!("Got {key}."),
            Some(serde_json::json!({"key": key, "value": value})),
        );
    } else if crate::redact::is_secret(&key, value) && !crate::redact::is_reveal_secrets() {
        // Human mode mirrors the JSON redactor's classifier: refuse to print a
        // secret-shaped value to the terminal (and into shell history / a
        // transcript) without an explicit opt-in. Erroring rather than printing
        // a placeholder keeps `env get`'s contract honest — it returns the
        // usable value or fails, never a lying "***REDACTED***" stand-in (#1152).
        output::error(
            &format!("{key} looks like a secret; refusing to print it in plaintext."),
            &ErrorCode::SecretRevealRequired,
            Some("Re-run with --reveal-secrets to print the value."),
        );
        process::exit(1);
    } else {
        output::raw_value(value);
    }
}

fn resolve_import_file(
    file_flag: Option<&Path>,
    app_flag: Option<&str>,
    service_names: &[String],
) -> (Option<project_config::ResolvedApp>, PathBuf) {
    let cwd = super::read_cwd_or_exit();

    // Resolve config — used for env_file default path. Missing config is OK.
    // When --app is provided, config errors in the current dir are irrelevant
    // (agent may be in an unrelated directory).
    let resolved = match project_config::resolve_app_context(&cwd, app_flag) {
        Ok(r) => Some(r),
        Err(e) if e.code == ErrorCode::NoConfigFound => None,
        Err(e) => {
            if app_flag.is_some() {
                None
            } else {
                output::error(&e.message, &e.code, e.suggestion.as_deref());
                process::exit(1);
            }
        }
    };

    let files = resolved
        .as_ref()
        .filter(|_| file_flag.is_none())
        .map(super::deploy::deploy_imported_env_files)
        .transpose()
        .unwrap_or_else(|message| {
            output::error(&message, &ErrorCode::InvalidProjectConfig, None);
            process::exit(1);
        })
        .unwrap_or_default();
    let env_file_path = match file_flag {
        Some(p) => p.to_path_buf(),
        None => {
            let configured = files.iter().find(|(name, _, _)| {
                service_names == [name.as_str()] || (service_names.is_empty() && files.len() == 1)
            });
            match configured {
                Some((_, file, base)) => {
                    validate_env_file_path(file, base).unwrap_or_else(|message| {
                        output::error(&message, &ErrorCode::InvalidPath, None);
                        process::exit(1);
                    })
                }
                None => resolved
                    .as_ref()
                    .map_or(cwd, |r| r.config_dir.clone())
                    .join(".env"),
            }
        }
    };
    (resolved, env_file_path)
}

/// Parse every file before either previewing the plan or allowing imports.
fn plan_imports(
    files: &[(Vec<String>, PathBuf)],
    app_flag: Option<&str>,
    env: &str,
    secret: Option<bool>,
) -> Option<Vec<Vec<(String, String)>>> {
    if !output::is_dry_run_mode() {
        super::require_auth();
    }
    let plan: Vec<_> = files.iter().map(|(_, path)| parse_env_file(path)).collect();
    if output::is_dry_run_mode() {
        let keys: Vec<&str> = plan.iter().flatten().map(|(key, _)| key.as_str()).collect();
        let count = keys.len();
        let service_names: Vec<String> =
            files.iter().flat_map(|(names, _)| names.clone()).collect();
        let paths: Vec<_> = files.iter().map(|(_, p)| p.display().to_string()).collect();
        let env_file_path = paths.join(", ");
        let target = app_flag.unwrap_or("(reads from config)");
        let scope = format_env_scope(&service_names, env);
        let preview = format!(
            "Would import {count} variable(s){} from {} to {target}{scope}.\nKeys: {}",
            type_clause(secret),
            env_file_path,
            keys.join(", "),
        );
        output::dry_run_preview(
            &preview,
            serde_json::json!({
                "action": "env_import",
                "file": env_file_path,
                "app": target,
                "services": service_names,
                "is_secret": secret,
                "env": env,
                "keys": keys,
                "count": count,
            }),
        );
        return None;
    }

    Some(plan)
}

pub fn import_vars(
    file_flag: Option<&Path>,
    app_flag: Option<&str>,
    service_names: &[String],
    env: &str,
    secret: Option<bool>,
) {
    let (resolved, env_file_path) = resolve_import_file(file_flag, app_flag, service_names);
    let Some(plan) = plan_imports(
        &[(service_names.to_vec(), env_file_path)],
        resolved.as_ref().map(|r| r.app_name.as_str()).or(app_flag),
        env,
        secret,
    ) else {
        return;
    };
    let vars = &plan[0];
    let count = vars.len();

    super::require_auth();

    // Use resolved app name if available, otherwise fall back to resolving from config.
    let client = super::init_client(None);
    let (app_id, app_name) = match &resolved {
        Some(r) => {
            let app = super::resolve_app_or_exit(&client, &r.app_name);
            (app.id.clone(), app.name.clone())
        }
        None => super::resolve_app_from_config(&client, app_flag),
    };

    let targets = resolve_service_ids(&client, &app_id, &app_name, service_names);

    let marker = type_clause(secret);
    let mut results: Vec<serde_json::Value> = Vec::new();
    for (service_id, service_name) in &targets {
        match client.import_env_vars(&app_id, vars, service_id.as_deref(), env, secret) {
            Ok(result) => {
                let target = format_target(&app_name, service_name.as_deref());
                if output::is_json_mode() {
                    results.push(result);
                } else {
                    output::success(
                        &format!("Imported {count} variable(s){marker} to {target}."),
                        None,
                    );
                }
            }
            Err(e) => {
                output::error(&e.message, &ErrorCode::from_api(&e.code), None);
                process::exit(1);
            }
        }
    }

    // One invocation, one JSON object (#203). Single target keeps the bare
    // API-result shape; multiple targets nest under "results" (each row
    // already carries its service_id).
    if output::is_json_mode() {
        let data = if results.len() == 1 {
            results.remove(0)
        } else {
            serde_json::json!({"results": results})
        };
        output::success(
            &format!("Imported {count} variable(s){marker}."),
            Some(data),
        );
    } else {
        output::info(deploy_hint(env), None);
    }
}

pub fn import_all_services(app_flag: Option<&str>, env: &str, secret: Option<bool>) {
    let cwd = super::read_cwd_or_exit();

    let resolved = match project_config::resolve_app_context(&cwd, app_flag) {
        Ok(r) => r,
        Err(e) => {
            output::error(&e.message, &e.code, e.suggestion.as_deref());
            process::exit(1);
        }
    };

    let files = super::deploy::deploy_imported_env_files(&resolved).unwrap_or_else(|message| {
        output::error(&message, &ErrorCode::InvalidPath, None);
        process::exit(1);
    });
    let mut env_file_entries: Vec<(String, PathBuf)> = Vec::new();
    for (svc_name, env_file, base) in files {
        match validate_env_file_path(&env_file, &base) {
            Ok(path) => env_file_entries.push((svc_name, path)),
            Err(msg) => {
                output::error(&msg, &ErrorCode::InvalidPath, None);
                process::exit(1);
            }
        }
    }

    if env_file_entries.is_empty() {
        output::error(
            "No services with env_file configured.",
            &ErrorCode::NoEnvFiles,
            Some("Add env_file to your service configs, e.g. env_file = \".env\""),
        );
        process::exit(1);
    }

    let files: Vec<_> = env_file_entries
        .iter()
        .map(|(name, path)| (vec![name.clone()], path.clone()))
        .collect();
    let Some(plan) = plan_imports(&files, Some(&resolved.app_name), env, secret) else {
        return;
    };
    super::require_auth();

    let client = super::init_client(None);
    let app = super::resolve_app_or_exit(&client, &resolved.app_name);
    let app_id = app.id.clone();
    let app_name = app.name.clone();

    // Resolve all service IDs from server
    let server_services = match client.list_services(&app_id, None) {
        Ok(r) => r.services,
        Err(e) => {
            output::error(&e.message, &ErrorCode::from_api(&e.code), None);
            process::exit(1);
        }
    };

    let mut total_imported: usize = 0;
    let mut services_imported: usize = 0;
    let mut results: Vec<serde_json::Value> = Vec::new();

    for ((svc_name, _), vars) in env_file_entries.iter().zip(&plan) {
        let count = vars.len();

        // Find service ID on server — refuse to fall back to app-scope if not found
        let service_id = server_services
            .iter()
            .find(|s| s.name == *svc_name)
            .map(|s| s.id.as_str());

        if service_id.is_none() {
            output::error(
                &format!(
                    "Service '{}' not found on server. Cannot import env vars — refusing to widen scope to app level.",
                    svc_name
                ),
                &ErrorCode::ServiceNotFound,
                Some("Deploy the app first so services are created, then re-run this command."),
            );
            process::exit(1);
        }

        match client.import_env_vars(&app_id, vars, service_id, env, secret) {
            Ok(result) => {
                let target = format!("{app_name}/{svc_name}");
                let marker = type_clause(secret);
                if output::is_json_mode() {
                    results.push(serde_json::json!({"service": svc_name, "result": result}));
                } else {
                    output::success(
                        &format!("Imported {count} variable(s){marker} to {target}."),
                        None,
                    );
                }
                total_imported += count;
                services_imported += 1;
            }
            Err(e) => {
                output::error(&e.message, &ErrorCode::from_api(&e.code), None);
                process::exit(1);
            }
        }
    }

    // One invocation, one JSON object (#203).
    if output::is_json_mode() {
        output::success(
            &format!(
                "Imported {total_imported} variable(s) across {services_imported} service(s)."
            ),
            Some(serde_json::json!({
                "total_imported": total_imported,
                "services_imported": services_imported,
                "results": results,
            })),
        );
    } else {
        if services_imported > 1 {
            output::info(
                &format!(
                    "Imported {total_imported} total variable(s) across {services_imported} service(s)."
                ),
                None,
            );
        }
        output::info(deploy_hint(env), None);
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::fs;
    use tempfile::TempDir;

    use super::*;

    fn env_var(is_secret: bool, masked: Option<&str>) -> crate::api_types::EnvVar {
        crate::api_types::EnvVar {
            key: "K".to_string(),
            value: None,
            masked_value: masked.map(String::from),
            service_id: None,
            is_secret,
        }
    }

    #[test]
    fn test_masked_cell_plain_row_is_bare_mask() {
        assert_eq!(masked_cell(&env_var(false, Some("********"))), "********");
    }

    #[test]
    fn test_masked_cell_secret_row_is_marked() {
        assert_eq!(
            masked_cell(&env_var(true, Some("********"))),
            "******** (secret)"
        );
    }

    #[test]
    fn test_masked_cell_missing_mask_falls_back_to_dash() {
        assert_eq!(masked_cell(&env_var(false, None)), "-");
        assert_eq!(masked_cell(&env_var(true, None)), "- (secret)");
    }

    fn write_env_file(dir: &TempDir, name: &str, content: &str) -> std::path::PathBuf {
        let path = dir.path().join(name);
        fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn test_parse_env_file_basic() {
        let dir = TempDir::new().unwrap();
        let path = write_env_file(&dir, ".env", "KEY=value\nOTHER=123\n");
        let vars = parse_env_file(&path);
        assert_eq!(
            vars,
            vec![
                ("KEY".to_string(), "value".to_string()),
                ("OTHER".to_string(), "123".to_string()),
            ]
        );
    }

    #[test]
    fn test_parse_env_file_comments_and_blanks() {
        let dir = TempDir::new().unwrap();
        let path = write_env_file(
            &dir,
            ".env",
            "# this is a comment\n\nKEY=value\n\n# another\nFOO=bar\n",
        );
        let vars = parse_env_file(&path);
        assert_eq!(
            vars,
            vec![
                ("KEY".to_string(), "value".to_string()),
                ("FOO".to_string(), "bar".to_string()),
            ]
        );
    }

    #[test]
    fn test_parse_env_file_quotes() {
        let dir = TempDir::new().unwrap();
        let path = write_env_file(
            &dir,
            ".env",
            "DOUBLE=\"hello world\"\nSINGLE='foo bar'\nNONE=plain\n",
        );
        let vars = parse_env_file(&path);
        assert_eq!(
            vars,
            vec![
                ("DOUBLE".to_string(), "hello world".to_string()),
                ("SINGLE".to_string(), "foo bar".to_string()),
                ("NONE".to_string(), "plain".to_string()),
            ]
        );
    }

    #[test]
    fn test_parse_env_file_export_prefix() {
        let dir = TempDir::new().unwrap();
        let path = write_env_file(&dir, ".env", "export KEY=value\nexport OTHER=123\n");
        let vars = parse_env_file(&path);
        assert_eq!(
            vars,
            vec![
                ("KEY".to_string(), "value".to_string()),
                ("OTHER".to_string(), "123".to_string()),
            ]
        );
    }

    #[test]
    fn test_parse_env_file_uppercase_keys() {
        let dir = TempDir::new().unwrap();
        let path = write_env_file(&dir, ".env", "lower_case=value\n");
        let vars = parse_env_file(&path);
        assert_eq!(vars[0].0, "LOWER_CASE");
    }

    #[test]
    fn test_parse_env_file_value_with_equals() {
        let dir = TempDir::new().unwrap();
        let path = write_env_file(
            &dir,
            ".env",
            "DATABASE_URL=postgres://user:pass@host/db?opt=val\n",
        );
        let vars = parse_env_file(&path);
        assert_eq!(vars[0].0, "DATABASE_URL");
        assert_eq!(vars[0].1, "postgres://user:pass@host/db?opt=val");
    }

    #[test]
    fn test_strip_one_trailing_newline() {
        assert_eq!(strip_one_trailing_newline("secret\n".to_string()), "secret");
        assert_eq!(
            strip_one_trailing_newline("secret\r\n".to_string()),
            "secret"
        );
        assert_eq!(strip_one_trailing_newline("secret".to_string()), "secret");
        // Only ONE trailing newline is stripped — a value that genuinely ends in
        // a blank line keeps the rest.
        assert_eq!(
            strip_one_trailing_newline("secret\n\n".to_string()),
            "secret\n"
        );
        // Interior newlines (multi-line values) are preserved.
        assert_eq!(
            strip_one_trailing_newline("line1\nline2\n".to_string()),
            "line1\nline2"
        );
        assert_eq!(strip_one_trailing_newline(String::new()), "");
    }
}
