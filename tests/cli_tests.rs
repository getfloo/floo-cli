#[cfg(unix)]
mod support;

use assert_cmd::Command;
use mockito::Server;
use predicates::prelude::*;

#[allow(deprecated)]
fn floo() -> Command {
    Command::cargo_bin("floo-local").unwrap()
}

// --- Help & Version ---

#[test]
fn test_help() {
    floo()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Manage and observe web apps. Deploys are git-driven.",
        ));
}

#[test]
fn db_restore_help_distinguishes_a_copy_from_replacing_later_writes() {
    floo()
        .env("FLOO_NO_UPDATE_CHECK", "1")
        .args(["db", "restore", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("With --new (floo Postgres)"))
        .stdout(predicate::str::contains(
            "both floo Postgres and Neon-backed Postgres",
        ))
        .stdout(predicate::str::contains("Every later write is replaced"))
        .stdout(predicate::str::contains("--to 2h --preflight"));
}

#[test]
fn printed_skill_matches_installed_entry_point() {
    let skill = include_str!("../plugin/skills/floo/SKILL.md");
    floo()
        .env("FLOO_NO_UPDATE_CHECK", "1")
        .args(["skills", "install", "--print"])
        .assert()
        .success()
        .stdout(skill);
}

#[test]
fn skill_install_writes_one_documentation_entry_point() {
    let target = tempfile::TempDir::new().unwrap();
    let config = tempfile::TempDir::new().unwrap();
    let result = floo()
        .env("FLOO_NO_UPDATE_CHECK", "1")
        .env("FLOO_CONFIG_DIR", config.path())
        .args([
            "skills",
            "install",
            "--path",
            target.path().to_str().unwrap(),
            "--json",
        ])
        .assert()
        .success();
    let output: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(output["data"]["plugin_skills"], serde_json::json!([]));
    assert_eq!(std::fs::read_dir(target.path()).unwrap().count(), 1);
    assert_eq!(
        std::fs::read_to_string(target.path().join("SKILL.md")).unwrap(),
        include_str!("../plugin/skills/floo/SKILL.md")
    );
}

/// Assert stdout contains a line that, when trimmed, equals exactly `tag`.
/// The regression test for `floo --version`'s stdout output needs to pin
/// the EXACT content, not just a substring — `contains("0.0.0-dev")` would
/// pass on "floo-local 0.0.0-dev\n" or "Warning: 0.0.0-dev stale\n", both
/// of which would break install.sh (which captures stdout verbatim and
/// embeds it into shell strings) even though the test would be green.
fn stdout_has_exact_line(tag: &'static str) -> impl Predicate<str> {
    predicate::function(move |s: &str| s.lines().any(|l| l.trim() == tag))
}

#[test]
fn test_version() {
    // `floo --version` is rewritten to the `version` subcommand in
    // cli::rewrite_bare_version_flag() so it hits the network, applies any
    // staged update, and refreshes SKILL.md — matching `floo version`.
    //
    // Output contract (both are load-bearing):
    //   - stdout: the bare version tag as an exact line. install.sh
    //     captures stdout from `floo --version` to verify the install
    //     worked, and Unix scripts expect `--version` on stdout. A
    //     prior revision (shipped in v2026.04.12.1) only wrote to
    //     stderr and broke install.sh in the wild — that's what the
    //     exact-line assertion below guards against.
    //   - stderr: the colored status line `✓ floo X.Y.Z`, matching the
    //     rest of floo's human output style.
    //
    // FLOO_NO_UPDATE_CHECK=1 exercises the skip-network arm so the test
    // doesn't try to reach GitHub (and, via run_update, clobber the
    // cargo test binary via install_binary).
    floo()
        .env("FLOO_NO_UPDATE_CHECK", "1")
        .arg("--version")
        .assert()
        .success()
        .stdout(stdout_has_exact_line("0.0.0-dev"))
        .stderr(predicate::str::contains("floo 0.0.0-dev"));
}

#[test]
fn test_version_command_human() {
    // Same output contract as test_version above. Uses the exact-line
    // predicate so a future prefix like "floo-local 0.0.0-dev" on stdout
    // would fail this test — install.sh captures stdout verbatim.
    floo()
        .env("FLOO_NO_UPDATE_CHECK", "1")
        .arg("version")
        .assert()
        .success()
        .stdout(stdout_has_exact_line("0.0.0-dev"))
        .stderr(predicate::str::contains("floo 0.0.0-dev"));
}

#[test]
fn test_version_command_json() {
    // JSON mode must NOT leak anything to stderr — agents parsing
    // `floo version --json` expect the entire response on stdout. The
    // empty-stderr assertion catches any future refactor that
    // accidentally reintroduces a human-mode write under --json.
    floo()
        .env("FLOO_NO_UPDATE_CHECK", "1")
        .args(["--json", "version"])
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""version":"0.0.0-dev""#))
        .stderr(predicate::str::is_empty());
}

#[test]
fn test_no_args_shows_help() {
    floo()
        .assert()
        .failure()
        .stderr(predicate::str::contains("Usage: floo"));
}

#[test]
fn test_feedback_help_documents_context_limit() {
    floo()
        .args(["feedback", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("up to 10,000 characters"));
}

#[test]
fn test_feedback_rejects_oversized_context_before_auth_or_request() {
    let context = "x".repeat(10_001);

    floo()
        .env("FLOO_NO_UPDATE_CHECK", "1")
        .args([
            "--json",
            "feedback",
            "Detailed report",
            "--context",
            &context,
        ])
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            r#""code":"FEEDBACK_CONTEXT_TOO_LONG""#,
        ))
        .stdout(predicate::str::contains(
            "Feedback context is 10001 characters; the maximum is 10000.",
        ))
        .stdout(predicate::str::contains(context.clone()).not())
        .stderr(predicate::str::is_empty());
}

// --- Offline documentation ---

fn offline_docs() -> Command {
    let mut command = floo();
    command
        .env("FLOO_NO_UPDATE_CHECK", "1")
        .env("FLOO_API_URL", "http://127.0.0.1:9")
        .env("HOME", "/tmp/floo-test-nonexistent");
    command
}

#[test]
fn test_docs_overview_works_without_api_access() {
    offline_docs()
        .arg("docs")
        .assert()
        .success()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("## Topics"))
        .stderr(predicate::str::contains("floo docs services"))
        .stderr(predicate::str::contains(
            "https://getfloo.com/docs/guides/managed-services",
        ))
        .stderr(predicate::str::contains("floo commands --json"));
}

#[test]
fn test_docs_json_exposes_versioned_topic_catalog_offline() {
    let output = offline_docs()
        .args(["--json", "docs"])
        .output()
        .expect("run floo docs --json");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let response: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("docs output must be JSON");
    let data = &response["data"];
    assert_eq!(response["success"], true);
    assert_eq!(data["schema_version"], 2);
    assert_eq!(data["cli_version"], "0.0.0-dev");
    assert_eq!(data["topic"], "overview");
    assert!(data["content"].as_str().unwrap().contains("## Topics"));
    assert!(data["topics"].as_array().unwrap().iter().any(|topic| {
        topic["name"] == "storage"
            && topic["aliases"] == serde_json::json!([])
            && topic["url"] == "https://getfloo.com/docs/guides/cloud-storage"
    }));
}

#[test]
fn test_docs_storage_json_names_canonical_topic() {
    let output = offline_docs()
        .args(["--json", "docs", "storage"])
        .output()
        .expect("run storage docs topic");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let response: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("docs output must be JSON");
    let data = &response["data"];
    assert_eq!(data["schema_version"], 2);
    assert_eq!(data["cli_version"], "0.0.0-dev");
    assert_eq!(data["topic"], "storage");
    assert_eq!(data["url"], "https://getfloo.com/docs/guides/cloud-storage");
    assert!(data.get("alias").is_none());
}

// --- `--json` arg-error contract (#1156) ---
// An agent that always passes `--json` must get JSON on EVERY terminal output,
// including clap parse failures. clap's auto-exit would otherwise dump
// plain-text usage to stderr before the parsed `--json` flag is ever applied.

#[test]
fn test_doctor_json_missing_subcommand_emits_json_error() {
    // The exact case from #1156: `floo doctor --json` with no subcommand.
    floo()
        .args(["doctor", "--json"])
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""success":false"#))
        .stdout(predicate::str::contains(r#""code":"INVALID_ARGUMENTS""#))
        .stdout(predicate::str::contains("requires a subcommand"))
        // JSON mode must not leak human text to stderr — agents read stdout.
        .stderr(predicate::str::is_empty());
}

#[test]
fn test_doctor_missing_subcommand_human_unchanged() {
    // Without `--json`, the human path is untouched: clap renders usage/help,
    // and nothing JSON-shaped appears on stdout.
    floo()
        .arg("doctor")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""success""#).not());
}

#[test]
fn test_unknown_subcommand_with_json_emits_json_error() {
    // The fix is the whole class, not just `doctor`: any parse failure under
    // `--json` becomes a JSON error.
    floo()
        .args(["--json", "definitely-not-a-command"])
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""success":false"#))
        .stdout(predicate::str::contains(r#""code":"INVALID_ARGUMENTS""#));
}

#[test]
fn test_help_with_json_still_human() {
    // `--help`/`--version` are explicit requests for human text and are left
    // to clap even under `--json` (they exit 0 and write to stdout).
    floo()
        .args(["--help", "--json"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Manage and observe web apps. Deploys are git-driven.",
        ))
        .stdout(predicate::str::contains(r#""success""#).not());
}

// --- Auth subcommand ---

#[test]
fn test_auth_help() {
    floo()
        .args(["auth", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Authenticate and manage your account",
        ));
}

#[test]
fn test_auth_login_help() {
    floo()
        .args(["auth", "login", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Authenticate with the floo API"));
}

/// Regression: the dev stack has no WorkOS, so `floo-dev auth login`
/// (no --api-key) must fail FAST with the API-key instruction instead
/// of running the doomed device flow and dying mid-spinner with a
/// misleading "check your network" message — the symptom reported as
/// "nothing happening". Uses an isolated empty FLOO_CONFIG_DIR so no
/// real credential short-circuits it via Path 2.
#[test]
fn test_floo_dev_auth_login_without_key_fails_with_api_key_instruction() {
    let cfg = tempfile::tempdir().unwrap();
    #[allow(deprecated)]
    Command::cargo_bin("floo-dev")
        .unwrap()
        .args(["auth", "login"])
        .env("FLOO_NO_UPDATE_CHECK", "1")
        .env("FLOO_CONFIG_DIR", cfg.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("dev stack is API-key-only"))
        .stderr(predicate::str::contains("--api-key <FLOO_SMOKE_KEY_DEV>"));
}

#[test]
fn test_auth_whoami_not_authenticated() {
    floo()
        .args(["auth", "whoami"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_auth_whoami_json_not_authenticated() {
    floo()
        .args(["--json", "auth", "whoami"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NOT_AUTHENTICATED"#));
}

#[test]
fn test_auth_logout_succeeds() {
    floo()
        .args(["auth", "logout"])
        .env("HOME", "/tmp/floo-test-logout")
        .assert()
        .success()
        .stderr(predicate::str::contains("Logged out."));
}

#[test]
fn test_auth_logout_json() {
    floo()
        .args(["--json", "auth", "logout"])
        .env("HOME", "/tmp/floo-test-logout-json")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#));
}

#[test]
fn test_auth_whoami_help() {
    floo()
        .args(["auth", "whoami", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Show the currently authenticated user",
        ));
}

// --- Apps (unauthenticated) ---

#[test]
fn test_apps_list_not_authenticated() {
    floo()
        .args(["apps", "list"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_apps_list_json_not_authenticated() {
    floo()
        .args(["--json", "apps", "list"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NOT_AUTHENTICATED"#));
}

// --- Subcommand help ---

#[test]
fn test_apps_help() {
    floo()
        .args(["apps", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Manage your apps"));
}

#[test]
fn test_env_help() {
    floo()
        .args(["env", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Manage environment variables"));
}

#[test]
fn test_domains_help() {
    floo()
        .args(["domains", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Inspect custom domains"));
}

#[test]
fn test_services_help() {
    floo()
        .args(["services", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Manage services for an app"));
}

#[test]
fn test_edge_routes_help() {
    floo()
        .args(["edge", "routes", "list", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("List the effective route table"))
        .stdout(predicate::str::contains("--env"));
}

#[test]
fn test_deploy_help() {
    floo()
        .args(["deploys", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Deploy history for an app"));
}

#[test]
fn test_promote_help() {
    floo()
        .args(["promote", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Release the version live on dev to prod",
        ));
}

#[test]
fn test_removed_commands_name_their_replacement() {
    floo()
        .args(["apps", "github", "connect", "acme/shop"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains(
            "`floo apps github connect` was removed. Use `floo connect owner/repo`.",
        ));
    let output = floo()
        .args(["--json", "releases", "promote", "--app", "shop"])
        .assert()
        .code(2)
        .get_output()
        .stdout
        .clone();
    let output: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(output["error"]["code"], "COMMAND_REMOVED");
    assert_eq!(output["error"]["replacement"], "floo promote");
    assert_eq!(output["error"]["removed"], "floo releases promote");
}

#[test]
fn test_update_help() {
    floo()
        .args(["update", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Update the CLI binary in-place"));
}

// --- Deploy (unauthenticated) ---
// Preflight (config resolution) runs before auth, so without a config file
// the error is NO_CONFIG_FOUND rather than NOT_AUTHENTICATED.

#[test]
fn test_deploy_not_authenticated() {
    let project = tempfile::TempDir::new().unwrap();
    floo()
        .arg("deploy")
        .current_dir(project.path())
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("No floo.app.toml in"));
}

#[test]
fn test_deploy_json_not_authenticated() {
    let project = tempfile::TempDir::new().unwrap();
    floo()
        .args(["--json", "deploy"])
        .current_dir(project.path())
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NO_CONFIG_FOUND"#));
}

// --- Env (unauthenticated) ---

#[test]
fn test_env_set_not_authenticated() {
    floo()
        .args(["env", "set", "KEY=value", "--app", "test"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_env_list_not_authenticated() {
    floo()
        .args(["env", "list", "--app", "test"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_env_unset_not_authenticated() {
    floo()
        .args(["env", "unset", "MY_KEY", "--app", "test"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_env_get_not_authenticated() {
    floo()
        .args(["env", "get", "MY_KEY", "--app", "test"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_env_import_not_authenticated() {
    floo()
        .args(["env", "import", "--app", "test"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

// --- Domains (unauthenticated) ---

#[test]
fn test_domains_list_not_authenticated() {
    floo()
        .args(["domains", "list", "--app", "test"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

// --- Services (unauthenticated) ---

#[test]
fn test_services_show_not_authenticated() {
    floo()
        .args(["services", "show", "db", "--app", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_services_show_json_not_authenticated() {
    floo()
        .args(["--json", "services", "show", "db", "--app", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NOT_AUTHENTICATED"#));
}

// --- Env format validation ---

#[test]
fn test_env_set_invalid_format() {
    // Create a fake config with an API key so we get past the auth check
    let home = tempfile::TempDir::new().unwrap();
    let config_dir = home.path().join(".floo-local");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        r#"{"api_key": "floo_test123", "api_url": "https://api.test.local"}"#,
    )
    .unwrap();

    floo()
        .args(["env", "set", "NOEQUALS", "--app", "test"])
        .env("HOME", home.path().to_str().unwrap())
        .assert()
        .failure()
        .stderr(predicate::str::contains("Invalid format. Use KEY=VALUE"));
}

#[test]
fn test_env_set_invalid_format_json() {
    let home = tempfile::TempDir::new().unwrap();
    let config_dir = home.path().join(".floo-local");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        r#"{"api_key": "floo_test123", "api_url": "https://api.test.local"}"#,
    )
    .unwrap();

    floo()
        .args(["--json", "env", "set", "NOEQUALS", "--app", "test"])
        .env("HOME", home.path().to_str().unwrap())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"INVALID_FORMAT"#));
}

// --- Deploy subcommands ---

#[test]
fn test_deploy_list_help() {
    floo()
        .args(["deploys", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Deploy history for an app"))
        .stdout(predicate::str::contains("--env"))
        .stdout(predicate::str::contains("--limit"))
        .stdout(predicate::str::contains("--cursor"));
}

#[test]
fn test_deploy_list_not_authenticated() {
    floo()
        .args(["deploys", "--app", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_deploy_list_json_not_authenticated() {
    floo()
        .args(["--json", "deploys", "--app", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NOT_AUTHENTICATED"#));
}

#[test]
fn test_status_wait_help() {
    floo()
        .args(["status", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--wait"))
        .stdout(predicate::str::contains("Follow the deploy"));
}

#[test]
fn test_deploy_rollback_help() {
    floo()
        .args(["rollback", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Roll an app back to a previous deploy",
        ));
}

#[test]
fn test_deploy_rollback_not_authenticated() {
    floo()
        .args(["rollback", "my-app", "some-deploy-id"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_deploy_rollback_json_not_authenticated() {
    floo()
        .args(["--json", "rollback", "my-app", "some-deploy-id"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NOT_AUTHENTICATED"#));
}

// --- Logs ---

#[test]
fn test_logs_help() {
    floo()
        .args(["logs", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("View runtime logs"));
}

#[test]
fn test_logs_query_help() {
    floo()
        .args(["logs", "query", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Query stored runtime logs"))
        .stdout(predicate::str::contains("--deployment"))
        .stdout(predicate::str::contains("--cursor"))
        .stdout(predicate::str::contains("--limit"));
}

#[test]
fn test_logs_tail_help() {
    floo()
        .args(["logs", "tail", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Tail runtime logs continuously"));
}

#[test]
fn test_logs_preview_before_query_rejects_env_after_it() {
    floo()
        .args([
            "--json",
            "logs",
            "--preview",
            "feat-x",
            "query",
            "--env",
            "prod",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .code(2)
        .stdout(predicate::str::contains(r#""code":"INVALID_ARGUMENTS""#));
}

#[test]
fn test_logs_not_authenticated() {
    floo()
        .args(["logs", "--app", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_logs_json_not_authenticated() {
    floo()
        .args(["--json", "logs", "--app", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NOT_AUTHENTICATED"#));
}

// --- Config file validation ---

#[test]
fn test_deploy_legacy_floo_toml() {
    let home = tempfile::TempDir::new().unwrap();
    let config_dir = home.path().join(".floo-local");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        r#"{"api_key": "floo_test123", "api_url": "https://api.test.local"}"#,
    )
    .unwrap();

    // Create a project dir with a legacy floo.toml and a recognizable project file
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"test"}"#).unwrap();
    std::fs::write(
        project.path().join("floo.toml"),
        r#"[app]
name = "my-app"

[[services]]
name = "web"
type = "web"
path = "."
port = 3000
ingress = "public"
"#,
    )
    .unwrap();

    floo()
        .args(["deploy", project.path().to_str().unwrap()])
        .env("HOME", home.path().to_str().unwrap())
        .assert()
        .failure()
        .stderr(predicate::str::contains("no longer supported"));
}

#[test]
fn test_deploy_legacy_floo_toml_json() {
    let home = tempfile::TempDir::new().unwrap();
    let config_dir = home.path().join(".floo-local");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        r#"{"api_key": "floo_test123", "api_url": "https://api.test.local"}"#,
    )
    .unwrap();

    // Create a project dir with a legacy floo.toml and a recognizable project file
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"test"}"#).unwrap();
    std::fs::write(
        project.path().join("floo.toml"),
        r#"[app]
name = "my-app"

[[services]]
name = "web"
type = "web"
path = "."
port = 3000
ingress = "public"
"#,
    )
    .unwrap();

    floo()
        .args(["--json", "deploy", project.path().to_str().unwrap()])
        .env("HOME", home.path().to_str().unwrap())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"LEGACY_CONFIG"#));
}

#[test]
fn test_deploy_invalid_service_config() {
    let home = tempfile::TempDir::new().unwrap();
    let config_dir = home.path().join(".floo-local");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        r#"{"api_key": "floo_test123", "api_url": "https://api.test.local"}"#,
    )
    .unwrap();

    // Create a project dir with an invalid floo.service.toml
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"test"}"#).unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"my-app\"\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join("floo.service.toml"),
        r#"[app]
name = "my-app"

[service]
name = "web"
type = "database"
port = 3000
ingress = "public"
"#,
    )
    .unwrap();

    floo()
        .args(["deploy", "--preflight", project.path().to_str().unwrap()])
        .env("HOME", home.path().to_str().unwrap())
        .assert()
        .failure()
        .stderr(predicate::str::contains("Invalid floo.service.toml"));
}

#[test]
fn test_deploy_invalid_service_config_json() {
    let home = tempfile::TempDir::new().unwrap();
    let config_dir = home.path().join(".floo-local");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        r#"{"api_key": "floo_test123", "api_url": "https://api.test.local"}"#,
    )
    .unwrap();

    // Create a project dir with an invalid floo.service.toml
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"test"}"#).unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"my-app\"\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join("floo.service.toml"),
        r#"[app]
name = "my-app"

[service]
name = "web"
type = "database"
port = 3000
ingress = "public"
"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", home.path().to_str().unwrap())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            r#""code":"INVALID_PROJECT_CONFIG"#,
        ));
}

// --- Top-level login/logout/whoami removed ---

#[test]
fn test_top_level_login_removed() {
    floo()
        .arg("login")
        .assert()
        .failure()
        .stderr(predicate::str::contains("unrecognized subcommand"));
}

#[test]
fn test_top_level_logout_removed() {
    floo()
        .arg("logout")
        .assert()
        .failure()
        .stderr(predicate::str::contains("unrecognized subcommand"));
}

#[test]
fn test_top_level_whoami_removed() {
    floo()
        .arg("whoami")
        .assert()
        .failure()
        .stderr(predicate::str::contains("unrecognized subcommand"));
}

// --- Deploy non-interactive (piped stdin) ---

#[test]
fn test_deploy_no_config_piped_errors() {
    let home = tempfile::TempDir::new().unwrap();
    let config_dir = home.path().join(".floo-local");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        r#"{"api_key": "floo_test123", "api_url": "https://api.test.local"}"#,
    )
    .unwrap();

    // Empty project dir with a recognizable file but no floo config
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"test"}"#).unwrap();

    // assert_cmd pipes stdin (no TTY), so this should error with NO_CONFIG_FOUND
    floo()
        .args(["deploy", project.path().to_str().unwrap()])
        .env("HOME", home.path().to_str().unwrap())
        .assert()
        .failure()
        .stderr(
            predicate::str::contains("NO_CONFIG_FOUND").or(predicate::str::contains("floo init")),
        );
}

#[test]
fn test_deploy_no_config_piped_json_errors() {
    let home = tempfile::TempDir::new().unwrap();
    let config_dir = home.path().join(".floo-local");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        r#"{"api_key": "floo_test123", "api_url": "https://api.test.local"}"#,
    )
    .unwrap();

    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"test"}"#).unwrap();

    floo()
        .args(["--json", "deploy", project.path().to_str().unwrap()])
        .env("HOME", home.path().to_str().unwrap())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NO_CONFIG_FOUND"#));
}

// --- Init command ---

#[test]
fn test_init_help() {
    floo()
        .args(["init", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Initialize a new floo project"));
}

#[test]
fn test_init_creates_config_json() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("package.json"),
        r#"{"dependencies": {"next": "^14.0.0"}}"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "init",
            "myapp",
            "--path",
            project.path().to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""app_name":"myapp"#))
        .stdout(predicate::str::contains("floo deploy --preflight --json"))
        .stdout(predicate::str::contains("commit the generated files"))
        .stdout(predicate::str::contains("floo deploy --json"))
        .stdout(predicate::str::contains(r#""success":true"#));

    // Service is now inline in floo.app.toml — no separate floo.service.toml
    assert!(project.path().join("floo.app.toml").exists());
    assert!(!project.path().join("floo.service.toml").exists());

    let agents = std::fs::read_to_string(project.path().join("AGENTS.md")).unwrap();
    assert!(agents.contains("floo commands --json"));
    assert!(agents.contains("https://getfloo.com/docs/guides/agent-setup"));
    assert!(agents.contains("floo docs quickstart"));
    assert!(agents.contains("floo docs --json"));
}

#[test]
fn test_init_links_config_docs_and_puts_commit_before_deploy() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("package.json"),
        r#"{"dependencies": {"next": "^14.0.0"}}"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "init",
            "myapp",
            "--path",
            project.path().to_str().unwrap(),
        ])
        .assert()
        .success();

    let toml = std::fs::read_to_string(project.path().join("floo.app.toml")).unwrap();
    assert!(
        toml.starts_with("# floo.app.toml"),
        "header should lead the file"
    );
    // The commit-then-deploy step and the push auto-deploy contract are explicit.
    assert!(
        toml.contains("Commit this file, then run `floo deploy`"),
        "header must put the committed config before the first deploy"
    );
    assert!(
        toml.contains("every push to your default branch"),
        "push contract must be in header"
    );
    assert!(toml.contains("https://getfloo.com/docs/reference/config-spec.md"));
    assert!(toml.contains("https://getfloo.com/docs/introduction"));
    // Output toml after the header is still parseable — sanity-check that
    // we didn't break TOML by prepending comments without a trailing newline.
    let cfg: toml::Value = toml::from_str(&toml).unwrap();
    assert_eq!(cfg["app"]["name"].as_str(), Some("myapp"));
}

#[test]
fn test_init_requires_name_in_json_mode() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"test"}"#).unwrap();

    floo()
        .args(["--json", "init", "--path", project.path().to_str().unwrap()])
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"MISSING_APP_NAME"#));
}

#[test]
fn test_init_refuses_existing_config() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"test"}"#).unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"existing\"\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "init",
            "myapp",
            "--path",
            project.path().to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"CONFIG_EXISTS"#));
}

// --- Deploy --dry-run (replaces floo check) ---

#[test]
fn test_deploy_dry_run_valid_config() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"myapp\"\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join("floo.service.toml"),
        r#"[app]
name = "myapp"

[service]
name = "web"
type = "web"
port = 3000
ingress = "public"
"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""valid":true"#));
}

#[test]
fn test_preflight_requires_port_without_child_service_file() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.api]
type = "api"
path = "./api"
"#,
    )
    .unwrap();
    // Create the dir but NOT the service toml
    std::fs::create_dir(project.path().join("api")).unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            r#""code":"INVALID_PROJECT_CONFIG""#,
        ));
}

#[test]
fn test_deploy_dry_run_port_mismatch_warning() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"myapp\"\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join("floo.service.toml"),
        r#"[app]
name = "myapp"

[service]
name = "web"
type = "web"
port = 3000
ingress = "public"
"#,
    )
    .unwrap();
    // Dockerfile with different EXPOSE
    std::fs::write(
        project.path().join("Dockerfile"),
        "FROM node:18\nEXPOSE 8080\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains("EXPOSE 8080"));
}

#[test]
fn test_preflight_warns_for_rails_cloudsql_socket_database_url() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "railsapp"

[postgres]
tier = "basic"

[services.web]
type = "web"
path = "."
port = 3000
ingress = "public"
"#,
    )
    .unwrap();
    std::fs::write(
        project.path().join("Gemfile"),
        "source \"https://rubygems.org\"\ngem \"rails\"\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join(".env"),
        "DATABASE_URL=postgresql://user:pass@/floo_apps?host=/cloudsql/project:region:instance\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains("socket-style DATABASE_URL"))
        .stdout(predicate::str::contains("Rails parses DATABASE_URL"));
}

#[test]
fn test_preflight_json_shows_managed_env_injection_plan() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[postgres]
tier = "basic"

[redis]
tier = "basic"

[storage]
tier = "basic"

[services.web]
type = "web"
path = "./web"
port = 3000
ingress = "public"

[services.web.env]
managed = []

[services.api]
type = "api"
path = "./api"
port = 8000
ingress = "internal"

[services.api.env]
required = ["STRIPE_SECRET_KEY"]
managed = ["postgres", "redis", "storage"]
"#,
    )
    .unwrap();
    std::fs::create_dir(project.path().join("web")).unwrap();
    std::fs::create_dir(project.path().join("api")).unwrap();

    floo()
        .args(["--json", "deploy", "--preflight", project.path().to_str().unwrap()])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""env_injection_plan""#))
        .stdout(predicate::str::contains(r#""mode":"explicit""#))
        .stdout(predicate::str::contains(r#""service":"api""#))
        .stdout(predicate::str::contains(r#""handle":"postgres""#))
        .stdout(predicate::str::contains(
            r#""keys":["DATABASE_URL","PGHOST""#,
        ))
        .stdout(predicate::str::contains(
            r#""handle":"storage","keys":["STORAGE_BUCKET","STORAGE_S3_ENDPOINT","STORAGE_S3_ACCESS_KEY_ID","STORAGE_S3_SECRET_ACCESS_KEY","STORAGE_S3_REGION"]"#,
        ))
        .stdout(predicate::str::contains(
            r#""managed":[],"optional":[],"required":[],"service":"web""#,
        ));
}

// --- #1154: preflight must fail/warn on guaranteed-to-fail configs ---

/// A service whose `path` doesn't exist on disk has no build context — the
/// deploy is guaranteed to fail. Preflight must error (exit 1, valid:false),
/// not greenlight.
#[test]
fn test_preflight_errors_on_nonexistent_service_path() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.api]
type = "api"
path = "./does-not-exist"
port = 8000
ingress = "public"
"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""valid":false"#))
        .stdout(predicate::str::contains(
            r#""code":"SERVICE_PATH_NOT_FOUND""#,
        ))
        .stdout(predicate::str::contains(r#""severity":"error""#));
}

/// Service paths resolve against the CONFIG dir, not the invocation dir. When
/// preflight runs from a subdirectory, `resolve_app_context` walks up to the
/// config; a valid `path = "./api"` must not false-error SERVICE_PATH_NOT_FOUND.
#[test]
fn test_deploy_preflight_checks_service_paths_from_the_repository_root() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.api]
type = "api"
path = "./api"
port = 8000
ingress = "public"
"#,
    )
    .unwrap();
    std::fs::create_dir(project.path().join("api")).unwrap();
    let subdir = project.path().join("api").join("nested");
    std::fs::create_dir(&subdir).unwrap();

    floo()
        .args(["--json", "deploy", "--preflight"])
        .current_dir(&subdir)
        .arg(project.path())
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""valid":true"#))
        .stdout(predicate::str::contains("SERVICE_PATH_NOT_FOUND").not());
    // floo deploy builds the repository from floo.app.toml at its root.
    floo()
        .args(["--json", "deploy", "--preflight"])
        .arg(&subdir)
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NO_CONFIG_FOUND""#));
}

/// A migrate_command with no managed Postgres and no local DATABASE_URL warns —
/// the migration step will fail. Warning (not error) because DATABASE_URL may
/// be set server-side, which local preflight can't see. Still exits 0.
#[test]
fn test_preflight_warns_migrate_command_without_database() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.api]
type = "api"
path = "."
port = 8000
ingress = "public"
migrate_command = "alembic upgrade head"
"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""valid":true"#))
        .stdout(predicate::str::contains(
            r#""code":"MIGRATE_COMMAND_NO_DATABASE""#,
        ))
        .stdout(predicate::str::contains(r#""severity":"warning""#));
}

/// A migrate_command is satisfied once managed Postgres is attached (it injects
/// DATABASE_URL), so the warning must NOT fire.
#[test]
fn test_preflight_migrate_command_satisfied_by_managed_postgres() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[postgres]
tier = "basic"

[services.api]
type = "api"
path = "."
port = 8000
ingress = "public"
migrate_command = "alembic upgrade head"
"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""valid":true"#))
        .stdout(predicate::str::contains("MIGRATE_COMMAND_NO_DATABASE").not());
}

/// A declared `required` env var that no managed service injects and no local
/// env file defines warns. Warning because it may be set server-side.
#[test]
fn test_preflight_warns_unsatisfied_required_env() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.api]
type = "api"
path = "."
port = 8000
ingress = "public"

[services.api.env]
required = ["STRIPE_SECRET_KEY"]
"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""code":"REQUIRED_ENV_UNSATISFIED""#,
        ))
        .stdout(predicate::str::contains("STRIPE_SECRET_KEY"));
}

/// A required env var present in the CONFIGURED env_file is satisfied — the
/// deploy imports that file, so preflight must not warn.
#[test]
fn test_preflight_required_env_satisfied_by_configured_env_file() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"myapp\"\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join("floo.service.toml"),
        r#"[app]
name = "myapp"

[service]
name = "api"
type = "api"
port = 8000
ingress = "public"
env_file = ".env"

[env]
required = ["STRIPE_SECRET_KEY"]
"#,
    )
    .unwrap();
    std::fs::write(
        project.path().join(".env"),
        "STRIPE_SECRET_KEY=sk_test_local\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains("REQUIRED_ENV_UNSATISFIED").not());
}

/// A required env var found only in an UNCONFIGURED `.env` (no `env_file` set)
/// must still warn — the deploy only imports the configured env_file, so that
/// var would be missing server-side. Regression guard for the false-negative
/// where preflight scanned conventional `.env*` the deploy never imports.
#[test]
fn test_preflight_unconfigured_env_file_does_not_satisfy_required() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.api]
type = "api"
path = "."
port = 8000
ingress = "public"

[services.api.env]
required = ["STRIPE_SECRET_KEY"]
"#,
    )
    .unwrap();
    // A conventional .env the deploy will NOT import (no env_file configured).
    std::fs::write(
        project.path().join(".env"),
        "STRIPE_SECRET_KEY=sk_test_local\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""code":"REQUIRED_ENV_UNSATISFIED""#,
        ));
}

/// Inline env files are imported, so their keys satisfy required vars.
#[test]
fn test_preflight_inline_env_file_satisfies_required() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.api]
type = "api"
path = "."
port = 8000
ingress = "public"
env_file = ".floo.env"

[services.api.env]
required = ["STRIPE_SECRET_KEY"]
"#,
    )
    .unwrap();
    std::fs::write(
        project.path().join(".floo.env"),
        "STRIPE_SECRET_KEY=sk_test_local\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""code":"REQUIRED_ENV_UNSATISFIED""#).not());
}

/// A service sourced from an external `repo` builds from that repo, not the
/// local checkout — its `path` won't exist locally and preflight must NOT
/// hard-error SERVICE_PATH_NOT_FOUND on it.
#[test]
fn test_preflight_external_repo_service_skips_local_path_check() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.api]
type = "api"
repo = "getfloo/external-svc"
path = "services/api"
port = 8000
ingress = "public"
"#,
    )
    .unwrap();
    // No local `services/api` dir — it lives in the external repo.

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""valid":true"#))
        .stdout(predicate::str::contains("SERVICE_PATH_NOT_FOUND").not());
}

/// An external-`repo` web service must NOT have a local `.env` scanned for
/// secrets — that file is not part of the external service's source, so
/// emitting SECRET_IN_WEB_SERVICE / contains_secrets for it is a false positive.
#[test]
fn test_preflight_external_repo_service_skips_secret_scan() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.web]
type = "web"
repo = "getfloo/external-web"
path = "."
port = 3000
ingress = "public"
"#,
    )
    .unwrap();
    std::fs::write(
        project.path().join(".env"),
        "STRIPE_SECRET_KEY=sk_live_abc\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains("SECRET_IN_WEB_SERVICE").not())
        .stdout(predicate::str::contains("contains_secrets").not());
}

/// The config-only `MIGRATE_COMMAND_NO_DATABASE` warning STILL runs for an
/// external-`repo` service (it reads managed keys, not disk) — a migrate step
/// with no DB fails wherever the source lives. It stays a warning (valid:true).
#[test]
fn test_preflight_external_repo_service_still_warns_migrate_without_db() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.api]
type = "api"
repo = "getfloo/external-api"
path = "services/api"
port = 8000
ingress = "public"
migrate_command = "alembic upgrade head"
"#,
    )
    .unwrap();
    // No local `services/api` dir and no [postgres] — external-repo source, but
    // the migrate step still has no reachable database.

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""valid":true"#))
        .stdout(predicate::str::contains(
            r#""code":"MIGRATE_COMMAND_NO_DATABASE""#,
        ))
        // The disk checks are still skipped for external-repo.
        .stdout(predicate::str::contains("SERVICE_PATH_NOT_FOUND").not())
        .stdout(predicate::str::contains("REQUIRED_ENV_UNSATISFIED").not());
}

/// An external-`repo` service WITH managed Postgres does not warn — the migrate
/// check is satisfied by the managed DATABASE_URL injection.
#[test]
fn test_preflight_external_repo_service_migrate_satisfied_by_postgres() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[postgres]
tier = "basic"

[services.api]
type = "api"
repo = "getfloo/external-api"
path = "services/api"
port = 8000
ingress = "public"
migrate_command = "alembic upgrade head"
"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""valid":true"#))
        .stdout(predicate::str::contains("MIGRATE_COMMAND_NO_DATABASE").not());
}

/// A required env var present but EMPTY (`FOO=`) in the CONFIGURED env_file is
/// NOT satisfied — the deploy treats empty as missing, so preflight must warn.
#[test]
fn test_preflight_required_env_empty_value_still_warns() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"myapp\"\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join("floo.service.toml"),
        r#"[app]
name = "myapp"

[service]
name = "api"
type = "api"
port = 8000
ingress = "public"
env_file = ".env"

[env]
required = ["STRIPE_SECRET_KEY"]
"#,
    )
    .unwrap();
    std::fs::write(project.path().join(".env"), "STRIPE_SECRET_KEY=\n").unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""code":"REQUIRED_ENV_UNSATISFIED""#,
        ));
}

/// The web-secret scan covers a service's configured `env_file`, not only the
/// conventional `.env*` names — a secret in `.floo.env` must still be flagged.
#[test]
fn test_preflight_scans_configured_env_file_for_web_secrets() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.web]
type = "web"
path = "."
port = 3000
ingress = "public"
env_file = ".floo.env"
"#,
    )
    .unwrap();
    std::fs::write(
        project.path().join(".floo.env"),
        "STRIPE_SECRET_KEY=sk_live_abc\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""code":"SECRET_IN_WEB_SERVICE""#,
        ))
        .stdout(predicate::str::contains(r#""contains_secrets":true"#));
}

/// Security findings must be surfaced for SINGLE-service apps too — pre-#1154
/// the internet-facing note only appeared once a 2nd service existed.
#[test]
fn test_preflight_security_findings_for_single_service() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.web]
type = "web"
path = "."
port = 3000
ingress = "public"
"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""code":"SERVICE_INTERNET_FACING""#,
        ));
}

fn preflight_json(manifest: &str) -> String {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("floo.app.toml"), manifest).unwrap();
    let output = floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap()
}

const POSTGRES_APP: &str = r#"[app]
name = "myapp"

[postgres]
tier = "basic"

[services.web]
type = "web"
path = "."
port = 3000
ingress = "public"
"#;

/// One web service with a database is the most common setup: its credentials
/// stay server-side, so preflight stays quiet whether attachment is implicit
/// or explicit.
#[test]
fn test_preflight_managed_creds_quiet_for_single_web_service() {
    let explicit = format!("{POSTGRES_APP}\n[services.web.env]\nmanaged = [\"postgres\"]\n");
    for manifest in [POSTGRES_APP.to_string(), explicit] {
        let stdout = preflight_json(&manifest);
        assert!(stdout.contains(r#""success":true"#), "{stdout}");
        assert!(!stdout.contains("MANAGED_CREDS_TO_WEB"), "{stdout}");
    }
}

/// With several services, implicit attachment hands the database to all of
/// them, so preflight suggests scoping it.
#[test]
fn test_preflight_managed_creds_warns_for_implicit_multi_service() {
    let manifest = format!("{POSTGRES_APP}\n[services.worker]\ntype = \"worker\"\npath = \".\"\ncommand = \"node worker.js\"\n");
    let stdout = preflight_json(&manifest);
    assert!(
        stdout.contains(r#""code":"MANAGED_CREDS_TO_WEB""#),
        "{stdout}"
    );
}

/// A secret-shaped var in a web service's .env stamps the documented top-level
/// `contains_secrets` marker AND emits a typed SECRET_IN_WEB_SERVICE finding.
#[test]
fn test_preflight_emits_contains_secrets_marker() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.web]
type = "web"
path = "."
port = 3000
ingress = "public"
"#,
    )
    .unwrap();
    std::fs::write(
        project.path().join(".env"),
        "STRIPE_SECRET_KEY=sk_live_abc\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""contains_secrets":true"#))
        .stdout(predicate::str::contains(
            r#""code":"SECRET_IN_WEB_SERVICE""#,
        ));
}

/// Several web services may deliberately share one root env file. Preflight
/// reports the real file once, names every affected service, and never invents
/// a backend service for the remedy.
#[test]
fn test_preflight_deduplicates_shared_web_env_file_warning() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.web]
type = "web"
path = "."
port = 3000
ingress = "public"

[services.blog]
type = "web"
path = "."
port = 3001
ingress = "public"

[services.publisher]
type = "web"
path = "."
port = 3002
ingress = "public"

[services.mcp]
type = "api"
path = "."
port = 8000
ingress = "public"
"#,
    )
    .unwrap();
    let env_path = project.path().join(".env");
    std::fs::write(&env_path, "STRIPE_SECRET_KEY=sk_live_abc\n").unwrap();

    let output = floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .output()
        .unwrap();
    assert!(output.status.success());

    let payload: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("preflight output must be JSON");
    let secret_findings: Vec<&serde_json::Value> = payload["data"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["code"] == "SECRET_IN_WEB_SERVICE")
        .collect();
    assert_eq!(secret_findings.len(), 1);

    let finding = secret_findings[0];
    let expected_path = env_path.canonicalize().unwrap().display().to_string();
    assert_eq!(finding["path"], expected_path);
    let message = finding["message"].as_str().unwrap();
    assert!(message.contains(&expected_path));
    assert!(message.contains("used by web services: blog, publisher, web"));
    assert!(!message.contains("web/.env"));
    assert!(!message.contains("blog/.env"));
    assert!(!message.contains("publisher/.env"));
    assert!(!message.contains("--service api"));
}

/// An allowlisted public key (`PUBLIC_KEY`) must NOT be flagged as a secret —
/// preflight's scan uses the same allowlist as the redaction boundary, so it
/// doesn't stamp `contains_secrets` for a value the redactor would let through.
#[test]
fn test_preflight_does_not_flag_allowlisted_public_key() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.web]
type = "web"
path = "."
port = 3000
ingress = "public"
"#,
    )
    .unwrap();
    std::fs::write(project.path().join(".env"), "PUBLIC_KEY=pk_abc\n").unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains("SECRET_IN_WEB_SERVICE").not())
        .stdout(predicate::str::contains("contains_secrets").not());
}

/// A lower/mixed-case secret name is still flagged: deploy-sync uppercases keys
/// on import, so `stripe_secret_key` becomes the secret STRIPE_SECRET_KEY at
/// runtime. Preflight normalizes before the secret check to match.
#[test]
fn test_preflight_flags_lowercase_secret_in_web_service() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.web]
type = "web"
path = "."
port = 3000
ingress = "public"
"#,
    )
    .unwrap();
    std::fs::write(
        project.path().join(".env"),
        "stripe_secret_key=sk_live_abc\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""code":"SECRET_IN_WEB_SERVICE""#,
        ))
        .stdout(predicate::str::contains(r#""contains_secrets":true"#));
}

/// The configured `env_file` resolves from `floo.service.toml` too (not only
/// `floo.app.toml`), so a secret in a service-file-declared env file is flagged.
#[test]
fn test_preflight_scans_service_file_env_file_for_web_secrets() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"myapp\"\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join("floo.service.toml"),
        r#"[app]
name = "myapp"

[service]
name = "web"
type = "web"
port = 3000
ingress = "public"
env_file = ".floo.env"
"#,
    )
    .unwrap();
    std::fs::write(
        project.path().join(".floo.env"),
        "STRIPE_SECRET_KEY=sk_live_abc\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""code":"SECRET_IN_WEB_SERVICE""#,
        ))
        .stdout(predicate::str::contains(r#""contains_secrets":true"#));
}

// --- #1154: [cron.*] validation and listing ---

/// An invalid cron schedule deploys fine but never runs — preflight must error.
#[test]
fn test_preflight_errors_on_invalid_cron_schedule() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.web]
type = "web"
path = "."
port = 3000
ingress = "public"

[cron.nightly]
schedule = "every night at 9"
command = "./cleanup.sh"
service = "web"
"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""valid":false"#))
        .stdout(predicate::str::contains(
            r#""code":"CRON_INVALID_SCHEDULE""#,
        ));
}

/// A cron job referencing a service that doesn't exist in a multi-service app is
/// silently skipped server-side — preflight must error.
#[test]
fn test_preflight_errors_on_cron_unknown_service_multiservice() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.web]
type = "web"
path = "./web"
port = 3000
ingress = "public"

[services.api]
type = "api"
path = "./api"
port = 8000
ingress = "internal"

[cron.nightly]
schedule = "0 9 * * *"
command = "./cleanup.sh"
service = "worker"
"#,
    )
    .unwrap();
    std::fs::create_dir(project.path().join("web")).unwrap();
    std::fs::create_dir(project.path().join("api")).unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""valid":false"#))
        .stdout(predicate::str::contains(
            r#""code":"CRON_SERVICE_NOT_FOUND""#,
        ))
        .stdout(predicate::str::contains(r#""severity":"error""#));
}

/// A valid cron job is listed in the JSON `cron` array and produces no findings.
#[test]
fn test_preflight_lists_valid_cron_in_json() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.web]
type = "web"
path = "."
port = 3000
ingress = "public"

[cron.nightly]
schedule = "0 9 * * *"
command = "./cleanup.sh"
service = "web"
"#,
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""valid":true"#))
        .stdout(predicate::str::contains(r#""cron":[{"#))
        .stdout(predicate::str::contains(r#""name":"nightly""#))
        .stdout(predicate::str::contains("CRON_INVALID_SCHEDULE").not())
        .stdout(predicate::str::contains("CRON_SERVICE_NOT_FOUND").not());
}

/// Invalid-config preflight in --json emits exactly ONE JSON object (the prior
/// code emitted both a success and an error object, breaking agent parsing).
#[test]
fn test_preflight_invalid_json_is_single_object() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        r#"[app]
name = "myapp"

[services.api]
type = "api"
path = "./missing"
port = 8000
ingress = "public"
"#,
    )
    .unwrap();

    let output = floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .output()
        .unwrap();

    let stdout = String::from_utf8(output.stdout).unwrap();
    // Exactly one parseable JSON object on stdout.
    let parsed: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout must be a single JSON object");
    assert_eq!(parsed["success"], false);
    assert_eq!(parsed["data"]["valid"], false);
    assert!(parsed["error"]["code"].is_string());
}

// --- Dry-run matrix ---
//
// Every command that advertises --dry-run gets two assertions:
//   - JSON mode: stdout has the structured action payload (real preview)
//   - Human mode: stderr has both the standardized "Dry run" header AND a
//     "Would <verb>" preview line that names the action (no theater).
//
// The "Would" line is what blocks regression to the prior bug where dry-run
// human output was just "✓ Dry run — no changes made." with the data dropped.

#[test]
fn test_dry_run_env_set() {
    floo()
        .args([
            "--json",
            "--dry-run",
            "env",
            "set",
            "KEY=value",
            "--app",
            "test",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"env_set"#))
        .stdout(predicate::str::contains(r#""success":true"#));
}

#[test]
fn test_dry_run_db_branch() {
    floo()
        .args(["--json", "--dry-run", "db", "branch", "--app", "test"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"db_branch"#));
    floo()
        .args(["--dry-run", "db", "branch", "--app", "test"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains("Dry run"))
        .stderr(predicate::str::contains("Would copy the dev database"));
}

#[test]
fn test_dry_run_env_set_is_secret_flags() {
    // The requested is_secret flows into the dry-run payload and the human
    // preview, so the operator sees it before committing. No flag leaves
    // it to the API (`null`).
    for (flag, is_secret, clause) in [
        (None, "null", ""),
        (Some("--secret"), "true", " as secret"),
        (Some("--config"), "false", " as config"),
    ] {
        let mut args = vec!["--dry-run", "env", "set", "KEY=value", "--app", "test"];
        args.extend(flag);
        floo()
            .arg("--json")
            .args(&args)
            .env("HOME", "/tmp/floo-test-nonexistent")
            .assert()
            .success()
            .stdout(predicate::str::contains(format!(
                r#""is_secret":{is_secret}"#
            )));
        floo()
            .args(&args)
            .env("HOME", "/tmp/floo-test-nonexistent")
            .assert()
            .success()
            .stderr(predicate::str::contains(format!(
                "Would set KEY{clause} on test"
            )));
    }
}

#[test]
fn test_env_set_rejects_secret_with_config() {
    floo()
        .args([
            "--dry-run",
            "env",
            "set",
            "KEY=value",
            "--secret",
            "--config",
            "--app",
            "test",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn test_env_import_accepts_is_secret_flags() {
    // The dry-run preview resolves the file, so give it a real one.
    let dir = tempfile::tempdir().unwrap();
    let env_file = dir.path().join(".env");
    std::fs::write(&env_file, "A_KEY=one\n").unwrap();
    for (flag, is_secret) in [("--secret", "true"), ("--config", "false")] {
        floo()
            .args([
                "--json",
                "--dry-run",
                "env",
                "import",
                env_file.to_str().unwrap(),
                "--app",
                "test",
                flag,
            ])
            .env("HOME", "/tmp/floo-test-nonexistent")
            .assert()
            .success()
            .stdout(predicate::str::contains(format!(
                r#""is_secret":{is_secret}"#
            )));
    }
}

#[test]
fn test_dry_run_env_set_human_has_preview() {
    floo()
        .args(["--dry-run", "env", "set", "KEY=value", "--app", "test"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains("Dry run"))
        .stderr(predicate::str::contains("Would set KEY on test"));
}

#[test]
fn test_dry_run_env_set_human_includes_services_and_prod_scope() {
    // Codex review: dry-run preview must reflect --services and non-default
    // --env so an operator verifying a prod or service-specific change sees
    // the real scope, not just the app name.
    floo()
        .args([
            "--dry-run",
            "env",
            "set",
            "KEY=value",
            "--app",
            "test",
            "--services",
            "api",
            "--env",
            "prod",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Would set KEY on test (services: api) (env: prod).",
        ));
}

#[test]
fn test_dry_run_env_unset_human_includes_services_and_prod_scope() {
    floo()
        .args([
            "--dry-run",
            "env",
            "unset",
            "KEY",
            "--app",
            "test",
            "--services",
            "api",
            "--env",
            "prod",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Would remove KEY from test (services: api) (env: prod).",
        ));
}

#[test]
fn test_dry_run_env_set_restart_human() {
    floo()
        .args([
            "--dry-run",
            "env",
            "set",
            "KEY=value",
            "--app",
            "test",
            "--restart",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Would set KEY on test and restart.",
        ));
}

#[test]
fn test_dry_run_env_unset() {
    floo()
        .args([
            "--json",
            "--dry-run",
            "env",
            "unset",
            "KEY",
            "--app",
            "test",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"env_remove"#));
}

#[test]
fn test_dry_run_env_unset_human_has_preview() {
    floo()
        .args(["--dry-run", "env", "unset", "KEY", "--app", "test"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains("Dry run"))
        .stderr(predicate::str::contains("Would remove KEY from test"));
}

#[test]
fn test_dry_run_env_import() {
    let dir = tempfile::TempDir::new().unwrap();
    let env_file = dir.path().join(".env");
    std::fs::write(&env_file, "KEY=value\nFOO=bar\n").unwrap();

    floo()
        .args([
            "--json",
            "--dry-run",
            "env",
            "import",
            env_file.to_str().unwrap(),
            "--app",
            "test",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"env_import"#))
        .stdout(predicate::str::contains(r#""count":2"#));
}

#[test]
fn test_dry_run_env_import_human_has_preview() {
    let dir = tempfile::TempDir::new().unwrap();
    let env_file = dir.path().join(".env");
    std::fs::write(&env_file, "KEY=value\nFOO=bar\n").unwrap();

    floo()
        .args([
            "--dry-run",
            "env",
            "import",
            env_file.to_str().unwrap(),
            "--app",
            "test",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains("Would import 2 variable(s)"))
        .stderr(predicate::str::contains("Keys: KEY, FOO"));
}

#[test]
fn test_dry_run_apps_delete() {
    floo()
        .args(["--json", "--dry-run", "apps", "delete", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"delete"#))
        .stdout(predicate::str::contains("floo-managed GitHub repository"))
        .stdout(predicate::str::contains(
            "Connected customer-owned repositories are retained",
        ));
}

#[test]
fn test_dry_run_apps_delete_human_has_preview() {
    floo()
        .args(["--dry-run", "apps", "delete", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Would permanently delete app 'my-app'",
        ));
}

#[test]
fn test_dry_run_cron_run() {
    floo()
        .args([
            "--json",
            "--dry-run",
            "cron",
            "run",
            "myjob",
            "--app",
            "test",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"run_cron_job"#));
}

#[test]
fn test_dry_run_cron_run_human_has_preview() {
    floo()
        .args(["--dry-run", "cron", "run", "myjob", "--app", "test"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Would trigger cron job 'myjob' on test",
        ));
}

// Without --app, the dry-run resolves the app from local config and validates
// the cron name against the declared [cron.<name>] set (#152). An undeclared
// name must fail the preview instead of echoing "Would trigger".
#[test]
fn test_dry_run_cron_run_unknown_name_errors_from_config() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"my-app\"\n\n[cron.daily]\nschedule = \"0 9 * * *\"\ncommand = \"./r.sh\"\nservice = \"web\"\n",
    )
    .unwrap();

    floo()
        .args(["--json", "--dry-run", "cron", "run", "does-not-exist"])
        .current_dir(project.path())
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"CRON_JOB_NOT_FOUND"#));
}

// A declared name still previews (and exits 0) on the config-resolved path.
#[test]
fn test_dry_run_cron_run_declared_name_previews_from_config() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"my-app\"\n\n[cron.daily]\nschedule = \"0 9 * * *\"\ncommand = \"./r.sh\"\nservice = \"web\"\n",
    )
    .unwrap();

    floo()
        .args(["--dry-run", "cron", "run", "daily"])
        .current_dir(project.path())
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains("Would trigger cron job 'daily'"));
}

#[test]
fn test_cron_show_not_authenticated() {
    floo()
        .args(["cron", "show", "myjob", "--app", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_cron_show_json_not_authenticated() {
    floo()
        .args(["--json", "cron", "show", "myjob", "--app", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NOT_AUTHENTICATED"#));
}

#[test]
fn test_cron_run_not_authenticated() {
    floo()
        .args(["cron", "run", "myjob", "--app", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Not logged in."));
}

#[test]
fn test_cron_run_json_not_authenticated() {
    floo()
        .args(["--json", "cron", "run", "myjob", "--app", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NOT_AUTHENTICATED"#));
}

#[test]
fn test_dry_run_rollback() {
    floo()
        .args(["--json", "--dry-run", "rollback", "my-app", "deploy-123"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"rollback"#));
}

#[test]
fn test_dry_run_rollback_human_has_preview() {
    floo()
        .args(["--dry-run", "rollback", "my-app", "deploy-123"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Would roll back app 'my-app' to deploy deploy-123",
        ));
}

#[test]
fn test_dry_run_deploy_restart() {
    floo()
        .args([
            "--json",
            "--dry-run",
            "deploy",
            "--restart",
            "--app",
            "test-app",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"restart"#));
}

#[test]
fn test_dry_run_deploy_restart_human_has_preview() {
    floo()
        .args(["--dry-run", "deploy", "--restart", "--app", "test-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains("Would restart app 'test-app'"));
}

#[test]
fn test_dry_run_deploy_rebuild() {
    floo()
        .args([
            "--json",
            "--dry-run",
            "deploy",
            "--rebuild",
            "--app",
            "test-app",
        ])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"rebuild"#));
}

#[test]
fn test_dry_run_deploy_rebuild_human_has_preview() {
    floo()
        .args(["--dry-run", "deploy", "--rebuild", "--app", "test-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success()
        .stderr(predicate::str::contains("Would rebuild app 'test-app'"));
}

/// Outside the folder, --rebuild and --restart need --app, and say so.
#[test]
fn test_deploy_rebuild_without_config_names_the_app_flag() {
    let project = tempfile::TempDir::new().unwrap();
    for flag in ["--rebuild", "--restart"] {
        floo()
            .args(["--json", "deploy", flag, project.path().to_str().unwrap()])
            .env("HOME", "/tmp/floo-test-nonexistent")
            .assert()
            .failure()
            .stdout(predicate::str::contains(r#""code":"NO_CONFIG_FOUND""#))
            .stdout(predicate::str::contains(format!(
                "floo deploy {flag} --app <name>"
            )));
    }
    floo()
        .args(["--json", "redeploy", "--app", "shop"])
        .assert()
        .code(2)
        .stdout(predicate::str::contains(
            r#""replacement":"floo deploy --rebuild""#,
        ));
}

#[test]
fn test_db_migrate_is_rejected_as_unknown_subcommand() {
    floo()
        .args(["db", "migrate"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains(
            "unrecognized subcommand 'migrate'",
        ));
}

#[test]
fn test_dry_run_init_emits_preview() {
    // `floo init --dry-run` is a supported, non-interactive preview that lists
    // the files it would create (see init::init_dry_run; "init" is in
    // DRY_RUN_SUPPORTED_COMMANDS). It must succeed and emit a structured plan,
    // not be rejected as unsupported.
    floo()
        .args(["--json", "--dry-run", "init", "my-app"])
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"init"#));
}

/// Regression for the prior contract bug: human dry-run output was
/// just "✓ Dry run — no changes made." with the data dropped, while JSON
/// mode emitted a real preview. Ensure no command we just fixed reverts to
/// printing the legacy "✓ Dry run — no changes made." sentinel without a
/// "Would …" preview line above it.
#[test]
fn test_dry_run_human_never_emits_legacy_no_preview_line() {
    let cmd = floo()
        .args(["--dry-run", "apps", "delete", "my-app"])
        .env("HOME", "/tmp/floo-test-nonexistent")
        .assert()
        .success();
    let stderr = String::from_utf8(cmd.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("Would permanently delete"),
        "expected human preview, got stderr:\n{stderr}",
    );
    assert!(
        !stderr.contains("Dry run — no changes made."),
        "human dry-run output should not emit the legacy preview-less sentinel; got:\n{stderr}",
    );
}

// --- Env Import --all ---

#[test]
fn test_env_import_all_conflicts_with_file() {
    floo()
        .args(["env", "import", ".env", "--all"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn test_env_import_all_conflicts_with_services() {
    floo()
        .args(["env", "import", "--all", "--services", "web"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

// --- Version check disabled in JSON mode ---

fn stage_test_update(home: &std::path::Path, profile: &str) -> std::path::PathBuf {
    let staged = home.join(format!(".{profile}")).join("staged-update");
    std::fs::create_dir_all(&staged).unwrap();
    std::fs::write(staged.join("binary"), b"test update").unwrap();
    std::fs::write(
        staged.join("metadata.json"),
        r#"{"version":"v9999.0.0","staged_at":0}"#,
    )
    .unwrap();
    staged
}

#[test]
#[allow(deprecated)]
fn test_json_version_never_updates_automatically() {
    let home = tempfile::tempdir().unwrap();
    let staged = stage_test_update(home.path(), "floo");
    let target = home.path().join("install/floo");
    let mut server = Server::new();
    let check = server
        .mock("HEAD", mockito::Matcher::Any)
        .expect(0)
        .create();
    let result = Command::cargo_bin("floo")
        .unwrap()
        .args(["--json", "version"])
        .current_dir(home.path())
        .env("HOME", home.path())
        .env_remove("FLOO_CONFIG_DIR")
        .env_remove("FLOO_NO_UPDATE_CHECK")
        .env("FLOO_UPDATE_TARGET_PATH", &target)
        .env("FLOO_UPDATE_RELEASES_BASE", server.url())
        .assert()
        .success()
        .stderr(predicate::str::is_empty());
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(json["success"], true);
    assert!(
        staged.join("metadata.json").exists(),
        "startup must not consume staging"
    );
    assert!(
        !target.exists(),
        "neither startup nor post-command may install"
    );
    check.assert();
}

#[test]
#[cfg(unix)]
#[allow(deprecated)]
fn test_automatic_update_gate_table() {
    use std::process::Stdio;
    // This HTTP-only gate test must not spend its 500ms exit window loading OS trust.
    let trust = tempfile::tempdir().unwrap();
    // Agent sessions (no terminal) and --json runs update like a terminal does.
    for (profile, json, tty, disabled, expected) in [
        ("floo", false, true, false, true),
        ("floo", true, true, false, true),
        ("floo", false, false, false, true),
        ("floo", true, false, false, true),
        ("floo", false, true, true, false),
        ("floo", true, false, true, false),
        ("floo-local", false, true, false, false),
        ("floo-dev", false, true, false, false),
    ] {
        let home = tempfile::tempdir().unwrap();
        let staged = stage_test_update(home.path(), profile);
        // Obsolete staging is removed only if startup application runs. This
        // also works with Cargo's 0.0.0-dev version, which cannot install updates.
        std::fs::write(
            staged.join("metadata.json"),
            r#"{"version":"v0.0.0","staged_at":0}"#,
        )
        .unwrap();
        let target = home.path().join("install/floo");
        let mut server = Server::new();
        let [check, _tag_page] =
            support::mock_latest_release(&mut server, "", "v0.0.0", usize::from(expected));
        let (_master, slave) = support::stdout_terminal();
        let mut command = std::process::Command::new(assert_cmd::cargo::cargo_bin(profile));
        command
            .args(["init", "example", "--dry-run"])
            .current_dir(home.path())
            .env("HOME", home.path())
            .env_remove("SSL_CERT_FILE")
            .env("SSL_CERT_DIR", trust.path())
            .env_remove("FLOO_CONFIG_DIR")
            .env_remove("FLOO_NO_UPDATE_CHECK")
            .env("FLOO_UPDATE_TARGET_PATH", &target)
            .env("FLOO_UPDATE_RELEASES_BASE", server.url())
            .stdout(if tty {
                Stdio::from(slave)
            } else {
                Stdio::piped()
            })
            .stderr(Stdio::piped());
        if json {
            command.arg("--json");
        }
        if disabled {
            command.env("FLOO_NO_UPDATE_CHECK", "");
        }
        let result = command.output().unwrap();
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert!(
            result.status.success(),
            "{profile}, json={json}, tty={tty}: {stderr}"
        );
        assert!(!target.exists());
        assert_eq!(
            staged.exists(),
            !expected,
            "{profile}, json={json}, tty={tty}, disabled={disabled}"
        );
        assert!(!stderr.contains("Updated floo"), "{stderr}");
        if json {
            assert!(stderr.is_empty(), "{stderr}");
        }
        if json && !tty {
            let payload: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(payload["success"], true);
        }
        check.assert();
    }
}

#[test]
#[cfg(unix)]
#[allow(deprecated)]
fn test_version_and_explicit_update_gate_table() {
    use std::process::Stdio;
    for (subcommand, json, tty, requests) in [
        ("version", true, true, 0),
        ("version", false, false, 0),
        ("version", false, true, 1),
        ("update", true, false, 1),
        ("update", false, true, 1),
    ] {
        let home = tempfile::tempdir().unwrap();
        let staged = stage_test_update(home.path(), "floo");
        let target = home.path().join("install/floo");
        let mut server = Server::new();
        let [check, _tag_page] =
            support::mock_latest_release(&mut server, "", "v9999.0.0", requests);
        // The release has no assets uploaded yet.
        let _no_assets = server
            .mock("GET", mockito::Matcher::Any)
            .with_status(404)
            .create();
        let (_master, slave) = support::stdout_terminal();
        let mut command = std::process::Command::new(assert_cmd::cargo::cargo_bin("floo"));
        command
            .arg(subcommand)
            .current_dir(home.path())
            .env("HOME", home.path())
            .env_remove("FLOO_CONFIG_DIR")
            .env_remove("FLOO_NO_UPDATE_CHECK")
            .env("FLOO_UPDATE_TARGET_PATH", &target)
            .env("FLOO_UPDATE_RELEASES_BASE", server.url())
            .stdout(if tty {
                Stdio::from(slave)
            } else {
                Stdio::piped()
            })
            .stderr(Stdio::piped());
        if json {
            command.arg("--json");
        }
        let result = command.output().unwrap();
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.success(), subcommand == "version", "{stderr}");
        // Neither command may consume staged data via the automatic startup path.
        assert!(staged.exists());
        assert!(!target.exists());
        if json {
            assert!(stderr.is_empty(), "{stderr}");
            if !tty {
                let payload: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
                assert_eq!(payload["error"]["code"], "RELEASE_ASSET_MISSING");
            }
        } else if subcommand == "update" {
            assert!(
                stderr.contains("No binary asset"),
                "explicit update must retain diagnostics: {stderr}"
            );
        } else if !tty {
            assert!(!stderr.contains("Checking for floo updates"), "{stderr}");
        }
        check.assert();
    }
}

#[test]
fn test_no_update_check_env_var() {
    // With FLOO_NO_UPDATE_CHECK set, no version check messages should appear
    floo()
        .args(["version"])
        .env("HOME", "/tmp/floo-test-no-update-check")
        .env("FLOO_NO_UPDATE_CHECK", "1")
        .assert()
        .success()
        .stderr(predicate::str::contains("Update").not())
        .stderr(predicate::str::contains("downloaded").not());
}

#[test]
fn test_version_no_warning_when_release_assets_not_yet_uploaded() {
    // Regression: during the ~3-minute window between a GitHub release being
    // created and the CI workflow finishing the binary uploads, `floo version`
    // was showing "Update check failed: No binary asset found for ..." to the
    // user. ReleaseAssetMissing is a transient race — silently skip it.
    let mut server = Server::new();
    let _latest = support::mock_latest_release(&mut server, "", "v9999.99.99", 1);
    let _no_assets = server
        .mock("GET", mockito::Matcher::Any)
        .with_status(404)
        .create();

    floo()
        .args(["version"])
        .env("HOME", "/tmp/floo-test-version-no-asset-warning")
        .env("FLOO_UPDATE_RELEASES_BASE", format!("{}/", server.url()))
        .assert()
        .success()
        .stderr(predicate::str::contains("Update check failed").not())
        .stderr(predicate::str::contains("No binary asset").not());
}

// --- Init env file detection ---

#[test]
fn test_init_detects_floo_env() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"test"}"#).unwrap();
    std::fs::write(project.path().join(".floo.env"), "SECRET=abc\n").unwrap();

    floo()
        .args([
            "--json",
            "init",
            "myapp",
            "--path",
            project.path().to_str().unwrap(),
        ])
        .assert()
        .success();

    let app_toml = std::fs::read_to_string(project.path().join("floo.app.toml")).unwrap();
    assert!(
        app_toml.contains(r#"env_file = ".floo.env""#),
        "Expected env_file = \".floo.env\" in floo.app.toml, got:\n{app_toml}"
    );
}

#[test]
fn test_init_falls_back_to_dot_env() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"test"}"#).unwrap();
    std::fs::write(project.path().join(".env"), "KEY=value\n").unwrap();

    floo()
        .args([
            "--json",
            "init",
            "myapp",
            "--path",
            project.path().to_str().unwrap(),
        ])
        .assert()
        .success();

    let app_toml = std::fs::read_to_string(project.path().join("floo.app.toml")).unwrap();
    assert!(
        app_toml.contains(r#"env_file = ".env""#),
        "Expected env_file = \".env\" in floo.app.toml, got:\n{app_toml}"
    );
}

#[test]
fn test_init_prefers_floo_env_over_dot_env() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"test"}"#).unwrap();
    std::fs::write(project.path().join(".env"), "LOCAL=dev\n").unwrap();
    std::fs::write(project.path().join(".floo.env"), "CLOUD=prod\n").unwrap();

    floo()
        .args([
            "--json",
            "init",
            "myapp",
            "--path",
            project.path().to_str().unwrap(),
        ])
        .assert()
        .success();

    let app_toml = std::fs::read_to_string(project.path().join("floo.app.toml")).unwrap();
    assert!(
        app_toml.contains(r#"env_file = ".floo.env""#),
        "Expected .floo.env to win over .env, got:\n{app_toml}"
    );
}

#[test]
fn test_preflight_max_request_body_mb_valid_and_invalid_manifests() {
    for section in ["resources", "services.api", "service-file"] {
        for value in [1, 32, 100, 0, 101] {
            let project = tempfile::TempDir::new().unwrap();
            let (file, manifest) = if section == "service-file" {
                (
                    "floo.service.toml",
                    format!(
                        r#"[app]
name = "myapp"
[service]
name = "api"
type = "api"
port = 8000
[resources]
max_request_body_mb = {value}
"#
                    ),
                )
            } else {
                let resource = format!("max_request_body_mb = {value}");
                let global = if section == "resources" {
                    resource.as_str()
                } else {
                    ""
                };
                let inline = if section == "services.api" {
                    resource.as_str()
                } else {
                    ""
                };
                (
                    "floo.app.toml",
                    format!(
                        r#"[app]
name = "myapp"
[resources]
{global}
[services.api]
type = "api"
path = "."
port = 8000
{inline}
"#
                    ),
                )
            };
            std::fs::write(project.path().join(file), manifest).unwrap();
            if file == "floo.service.toml" {
                // floo deploy reads the app from floo.app.toml at the root.
                std::fs::write(
                    project.path().join("floo.app.toml"),
                    "[app]\nname = \"myapp\"\n",
                )
                .unwrap();
            }
            std::fs::write(project.path().join("Dockerfile"), "FROM scratch\n").unwrap();
            let output = floo()
                .args([
                    "--json",
                    "deploy",
                    "--preflight",
                    project.path().to_str().unwrap(),
                ])
                .env("HOME", project.path())
                .output()
                .unwrap();
            let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            if (1..=100).contains(&value) {
                assert!(output.status.success(), "{section}, {value}: {json}");
                assert_eq!(json["data"]["valid"], true);
            } else {
                assert!(!output.status.success(), "{section}, {value}: {json}");
                assert_eq!(json["success"], false);
                assert!(
                    json.to_string()
                        .contains("max_request_body_mb must be an integer between 1 and 100"),
                    "{json}"
                );
            }
        }
    }
}

#[test]
fn domains_add_is_not_a_command() {
    floo()
        .args(["domains", "add", "example.com"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unrecognized subcommand"));
}

#[test]
fn domains_verify_is_not_a_command() {
    floo()
        .args(["domains", "verify", "example.com"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unrecognized subcommand"));
}

#[test]
fn domains_remove_is_not_a_command() {
    floo()
        .args(["domains", "remove", "example.com"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unrecognized subcommand"));
}

// App resolution (#288): all preflight checks below use an empty local config.
fn local_preflight(project: &std::path::Path) -> Command {
    let mut command = floo();
    command
        .args(["--json", "deploy", "--preflight"])
        .current_dir(project)
        .env("FLOO_CONFIG_DIR", project.join(".test-config"))
        .env("FLOO_NO_UPDATE_CHECK", "1");
    command
}

#[test]
fn server_supported_keys_pass_preflight_and_deploy_validation() {
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        include_str!("fixtures/manifests/valid/server_supported_keys.toml"),
    )
    .unwrap();
    std::fs::create_dir(project.path().join("api")).unwrap();
    std::fs::create_dir(project.path().join("worker")).unwrap();
    std::fs::write(project.path().join("Dockerfile"), "FROM scratch\n").unwrap();
    std::fs::write(project.path().join(".env"), "APP_SETTING=example\n").unwrap();
    std::fs::write(
        project.path().join("api/floo.service.toml"),
        r#"
[app]
name = "parity-app"
[service]
name = "api"
type = "api"
port = 8000
command = "npm start"
"#,
    )
    .unwrap();

    let preflight = local_preflight(project.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""valid":true"#))
        .get_output()
        .stdout
        .clone();
    let payload: serde_json::Value = serde_json::from_slice(&preflight).unwrap();
    assert_eq!(
        payload["data"]["managed_services"],
        serde_json::json!([
            {"name": "postgres:db", "tier": "basic"},
            {"name": "postgres", "tier": "basic"},
            {"name": "redis:cache", "tier": "basic"},
            {"name": "storage", "tier": "basic"}
        ])
    );
}

#[test]
fn test_preflight_does_not_walk_past_git_directory() {
    let parent = tempfile::TempDir::new().unwrap();
    std::fs::write(
        parent.path().join("floo.app.toml"),
        "[app]\nname = 'outside'",
    )
    .unwrap();
    let repo = parent.path().join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let child = repo.join("child");
    std::fs::create_dir(&child).unwrap();

    local_preflight(&child)
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NO_CONFIG_FOUND""#));
}

#[test]
fn test_preflight_does_not_walk_past_worktree_git_file() {
    let parent = tempfile::TempDir::new().unwrap();
    std::fs::write(parent.path().join("floo.toml"), "[app]\nname = 'outside'").unwrap();
    let repo = parent.path().join("worktree");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join(".git"), "gitdir: ../metadata/worktrees/test\n").unwrap();

    local_preflight(&repo)
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NO_CONFIG_FOUND""#));
}

#[test]
fn test_deploy_preflight_name_keeps_inline_service_paths() {
    let repo = tempfile::TempDir::new().unwrap();
    std::fs::create_dir(repo.path().join(".git")).unwrap();
    std::fs::write(
        repo.path().join("floo.app.toml"),
        "[app]\nname = 'configured'\n[services.api]\npath = './api'\ntype = 'api'\nport = 8000\n",
    )
    .unwrap();
    std::fs::create_dir(repo.path().join("api")).unwrap();

    local_preflight(repo.path())
        .args(["--name", "override"])
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""app":"override""#))
        .stdout(predicate::str::contains(r#""name":"api""#))
        .stdout(predicate::str::contains(r#""valid":true"#));
}

#[test]
fn test_deploy_preflight_name_preserves_delegated_service_discovery() {
    let repo = tempfile::TempDir::new().unwrap();
    std::fs::create_dir(repo.path().join(".git")).unwrap();
    std::fs::write(
        repo.path().join("floo.app.toml"),
        "[app]\nname = 'configured'\n[services.api]\npath = './api'\ntype = 'api'\n",
    )
    .unwrap();
    std::fs::create_dir(repo.path().join("api")).unwrap();
    std::fs::write(
        repo.path().join("api/floo.service.toml"),
        "[app]\nname = 'configured'\n[service]\nname = 'api'\ntype = 'api'\nport = 8000\ningress = 'public'\n",
    )
    .unwrap();

    local_preflight(repo.path())
        .args(["--name", "override"])
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""app":"override""#))
        .stdout(predicate::str::contains(r#""name":"api""#))
        .stdout(predicate::str::contains(r#""valid":true"#));
}

fn conflicting_app_manifests() -> tempfile::TempDir {
    let repo = tempfile::TempDir::new().unwrap();
    std::fs::write(
        repo.path().join("floo.app.toml"),
        "[app]\nname = 'app-name'",
    )
    .unwrap();
    std::fs::write(
        repo.path().join("floo.service.toml"),
        "[app]\nname = 'service-name'\n[service]\nname = 'api'\ntype = 'api'\nport = 8000\ningress = 'public'\n",
    )
    .unwrap();
    repo
}

#[test]
fn test_preflight_rejects_conflicting_colocated_app_names() {
    let repo = conflicting_app_manifests();

    local_preflight(repo.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"APP_NAME_MISMATCH""#))
        .stdout(predicate::str::contains("app-name"))
        .stdout(predicate::str::contains("service-name"))
        .stdout(predicate::str::contains("floo.app.toml"))
        .stdout(predicate::str::contains("floo.service.toml"));
}

#[test]
fn test_deploy_preflight_name_cannot_hide_conflicting_colocated_app_names() {
    let repo = conflicting_app_manifests();

    local_preflight(repo.path())
        .args(["--name", "service-name"])
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"APP_NAME_MISMATCH""#));
}

#[test]
fn test_deploy_preflight_name_cannot_hide_legacy_config() {
    let repo = tempfile::TempDir::new().unwrap();
    std::fs::write(repo.path().join("floo.toml"), "[app]\nname = 'old'").unwrap();
    std::fs::write(repo.path().join("floo.app.toml"), "[app]\nname = 'new'").unwrap();

    local_preflight(repo.path())
        .args(["--name", "override"])
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"LEGACY_CONFIG""#));
}

#[test]
fn update_errors_keep_connection_cause_without_request_secrets() {
    for json in [false, true] {
        let config = tempfile::tempdir().unwrap();
        let mut command = floo();
        command
            .args(["update", "--preflight"])
            .env("FLOO_CONFIG_DIR", config.path())
            .env_remove("SSL_CERT_FILE")
            .env_remove("SSL_CERT_DIR")
            .env("NO_PROXY", "*")
            .env("no_proxy", "*")
            .env(
                "FLOO_UPDATE_RELEASES_BASE",
                "http://user:request-secret@127.0.0.1:0/releases?signature=signed-secret",
            );
        if json {
            command.arg("--json");
        }
        let result = command.assert().failure();
        let output = result.get_output();
        let message = if json {
            let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(value["error"]["code"], "RELEASE_LOOKUP_FAILED");
            value["error"]["message"].as_str().unwrap().to_owned()
        } else {
            String::from_utf8(output.stderr.clone()).unwrap()
        };
        assert!(message.to_lowercase().contains("connect"), "{message}");
        assert!(!message.contains("request-secret"));
        assert!(!message.contains("signed-secret"));
    }
}

#[test]
fn storage_remove_preflight_aliases_preview_without_auth_or_api_calls() {
    for flag in ["--preflight", "--dry-run"] {
        let mut server = Server::new();
        let config = tempfile::TempDir::new().unwrap();
        let reads = server.mock("GET", mockito::Matcher::Any).expect(0).create();
        let deletes = server
            .mock("DELETE", mockito::Matcher::Any)
            .expect(0)
            .create();
        let result = floo()
            .env("FLOO_CONFIG_DIR", config.path())
            .env("FLOO_API_URL", server.url())
            .env("FLOO_NO_UPDATE_CHECK", "1")
            .args([
                "storage",
                "rm",
                "assets/logo.png",
                "--app",
                "my-app",
                "--env",
                "prod",
                flag,
                "--json",
            ])
            .assert()
            .success();
        reads.assert();
        deletes.assert();
        let preview: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(preview["success"], true);
        assert_eq!(preview["data"]["action"], "storage_rm");
        assert_eq!(preview["data"]["app"], "my-app");
        assert_eq!(preview["data"]["env"], "prod");
        assert_eq!(preview["data"]["path"], "assets/logo.png");
        assert!(preview["data"].get("deleted").is_none());
    }
}
