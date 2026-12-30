#[cfg(unix)]
mod support;

use assert_cmd::Command;
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use mockito::{Matcher, Mock, Server};
use predicates::prelude::*;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const TEST_APP_ID: &str = "app-uuid-1234";
const TEST_APP_NAME: &str = "my-app";
const TEST_ORG_ID: &str = "org-uuid-5678";
const UPDATE_SUCCESS_SIGNATURE_B64: &str = "J6XvKzQVWSMxsnLl4sAkqMhCXAtDI7AZ/ckGf7BeD+KSiM2YtCjQlsV7cwpNypzRyCd9HU87U5sGeuG4NiJ4TqMHpLdoljLuhR9zXuyDyGgqasRSvqawmbpkrs+YsDaD7scj80uA/eUOKH0XmWu6yJA15gUXq97H+XJSXI1aciDN5jeOdqaMAgZfYhIvINzxi2O59iTnv4+EdFeBT4MHWdO5WknsAhk13kQYMLoUbbXBQmWjGTrLlJhLiNcfsub8yJvJG347It2To4/Bz6oUrfNyS8jAmxUhYoJjn+8dOOd8x8rmzHyCa7sCuUgk3UThTEzkKhHjhAieMVatm/+L8W3bE3LKIKYwQlclNmAdXcHlUmwXLxJnVBbJdf1juqqsPh8Nz0/0BqSu5WmxA4/w/WoRCXfegsiM8fUeacbpx44DjLDhye8zkc/LnXrqkL5u+x5TOwlb+GRu5x+BvyocXp4xBF8Yw/kExWk54fSPSNUkGZSFACqSSHY9CkBtqQy1";

#[allow(deprecated)]
fn floo() -> Command {
    Command::cargo_bin("floo-local").unwrap()
}

/// Create temp HOME with config pointing at mock server.
fn setup_config(server: &Server) -> TempDir {
    let home = TempDir::new().unwrap();
    let config_dir = home.path().join(".floo-local");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        format!(
            r#"{{"api_key":"floo_test123","api_url":"{}"}}"#,
            server.url()
        ),
    )
    .unwrap();
    home
}

/// App JSON fixture used across resolve_app and list mocks.
fn app_json() -> String {
    format!(
        r#"{{"id":"{TEST_APP_ID}","name":"{TEST_APP_NAME}","org_id":"{TEST_ORG_ID}","status":"live","url":"https://test.floo.app","runtime":"nodejs","created_at":"2024-01-01T00:00:00Z"}}"#
    )
}

/// Org JSON fixture for org lookup mocks.
fn org_json() -> String {
    format!(
        r#"{{"id":"{TEST_ORG_ID}","name":"Test Org","slug":"test-org","spend_cap":null,"current_period_spend_cents":0,"spend_cap_exceeded":false}}"#
    )
}

/// Mock GET /v1/orgs/me for human-mode list.
fn mock_org_me(server: &mut Server) -> Mock {
    server
        .mock("GET", "/v1/orgs/me")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(org_json())
        .create()
}

fn update_asset_name() -> Option<String> {
    let target = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("linux", "x86_64") => "x86_64-unknown-linux-musl",
        ("linux", "aarch64") => "aarch64-unknown-linux-musl",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc.exe",
        _ => return None,
    };
    Some(format!("floo-{target}"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn update_success_signature() -> Vec<u8> {
    BASE64_STANDARD
        .decode(UPDATE_SUCCESS_SIGNATURE_B64)
        .expect("test update signature decodes")
}

/// Write a floo.service.toml to the project dir (required for --json deploy).
/// floo.app.toml naming the app, plus a root floo.service.toml: what `floo deploy` reads.
fn write_app_and_service_config(project: &TempDir, app_name: &str) {
    std::fs::write(
        project.path().join("floo.app.toml"),
        format!("[app]\nname = \"{app_name}\"\n"),
    )
    .unwrap();
    write_service_config(project, app_name);
}

fn write_service_config(project: &TempDir, app_name: &str) {
    std::fs::write(
        project.path().join("floo.service.toml"),
        format!(
            r#"[app]
name = "{app_name}"

[service]
name = "web"
type = "web"
port = 3000
ingress = "public"
"#
        ),
    )
    .unwrap();
}

/// Mock resolve_app (name-based): list -> found.
fn mock_resolve_app(server: &mut Server) -> Vec<Mock> {
    let m = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"apps":[{app}]}}"#, app = app_json()))
        .create();
    vec![m]
}

const TEST_NONPROD_SA: &str = "floo-test-np@tenant.iam.gserviceaccount.com";

/// Mock GET /v1/apps/{id}/envs: dev has a dedicated identity, prod does not.
fn mock_list_envs(server: &mut Server) -> Mock {
    server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/envs").as_str())
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"envs":[{{"name":"dev","url":"https://test-dev.floo.app","runtime_service_account":"{TEST_NONPROD_SA}"}},{{"name":"prod","url":"https://test.floo.app","runtime_service_account":null}}],"total":2}}"#
        ))
        .create()
}

/// Mock a single user-managed service (web).
fn mock_services_single(server: &mut Server) -> Mock {
    mock_services_single_for_env(server, None)
}

fn mock_services_single_env(server: &mut Server, environment: &str) -> Mock {
    mock_services_single_for_env(server, Some(environment))
}

fn mock_services_single_for_env(server: &mut Server, environment: Option<&str>) -> Mock {
    let mut query = vec![
        Matcher::UrlEncoded("page".into(), "1".into()),
        Matcher::UrlEncoded("per_page".into(), "100".into()),
    ];
    if let Some(environment) = environment {
        query.push(Matcher::UrlEncoded("env".into(), environment.into()));
    }
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/services").as_str(),
        )
        .match_query(Matcher::AllOf(query))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"services":[{"id":"svc-web-1","name":"web","type":"web","status":"live","url":"https://my-app-dev-web.on.getfloo.com","port":3000,"cpu":"2","memory":"1Gi","max_instances":10,"min_instances":1,"instances":null,"max_request_body_mb":32,"request_timeout_seconds":3600,"runtime_plan":{"env":"dev","service_type":"web","availability":"warm","declared":{"cpu":"2","memory":"1Gi","min_instances":1,"max_instances":10,"instances":null},"effective":{"cpu":"2","memory":"1Gi","min_instances":1,"max_instances":10,"instances":null},"sources":{"cpu":"configured","memory":"configured","min_instances":"configured","max_instances":"configured","instances":null},"cpu_allocation":"request_based","cpu_allocation_reason":"http_request_scoped","warnings":[]}}]}"#)
        .create()
}

/// Mock GET managed-services with an empty set — `services list` always calls it.
fn mock_managed_services_empty(server: &mut Server) -> Mock {
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"managed_services":[],"total":0}"#)
        .create()
}

fn edge_routes_json() -> &'static str {
    r#"{"routes":[{"id":"route-1","host":"my-app.on.getfloo.com","path_prefix":"/","env_id":"env-prod","env":"prod","env_slug":"prod","service_id":"svc-web-1","service_name":"web","service_type":"web","access_mode":"accounts","api_key_enabled":true,"required_scope":"app:read","source":"deploy","source_of_truth":"gateway_routes","propagation_status":"unknown","created_at":"2026-07-03T10:00:00Z","updated_at":"2026-07-03T10:05:00Z"}],"total":1}"#
}

fn preview_branch_json(name: &str, status: &str, reset_eligible: bool) -> String {
    let blocked = if reset_eligible {
        "null".to_string()
    } else {
        r#""latest deploy is building""#.to_string()
    };
    format!(
        r#"{{
            "id":"resource-{name}",
            "managed_service_id":"ms-{name}",
            "resource_type":"postgres",
            "name":"{name}",
            "resource_key":"postgres:{name}",
            "source_env":"dev",
            "preview_slug":"feat-db-abcde",
            "resource_status":"{status}",
            "hydration_mode":"clone-dev",
            "schema_name":"app_default_preview_feat_db_abcde",
            "role_name":"floo_app_default_preview_feat_db_abcde",
            "base_schema_name":"app_default_dev",
            "base_role_name":"floo_app_default_dev",
            "database_id":null,
            "bucket_name":null,
            "created_at":"2026-06-24T10:00:00Z",
            "updated_at":"2026-06-24T10:01:00Z",
            "expires_at":"2026-06-27T10:00:00Z",
            "reset_eligible":{reset_eligible},
            "reset_blocked_reason":{blocked},
            "dev_prod_untouched":true
        }}"#
    )
}

fn preview_redis_branch_json(name: &str, status: &str, reset_eligible: bool) -> String {
    let blocked = if reset_eligible {
        "null".to_string()
    } else {
        r#""Preview Redis reset is not implemented.""#.to_string()
    };
    format!(
        r#"{{
            "id":"redis-resource-{name}",
            "managed_service_id":"redis-ms-{name}",
            "resource_type":"redis",
            "name":"{name}",
            "resource_key":"redis:{name}",
            "source_env":"dev",
            "preview_slug":"feat-db-abcde",
            "resource_status":"{status}",
            "hydration_mode":"clone-dev",
            "schema_name":null,
            "role_name":null,
            "base_schema_name":null,
            "base_role_name":null,
            "database_id":"preview-redis-{name}",
            "bucket_name":null,
            "created_at":"2026-06-24T10:00:00Z",
            "updated_at":"2026-06-24T10:01:00Z",
            "expires_at":"2026-06-27T10:00:00Z",
            "reset_eligible":{reset_eligible},
            "reset_blocked_reason":{blocked},
            "dev_prod_untouched":true
        }}"#
    )
}

fn preview_detail_json(branches: &str) -> String {
    format!(
        r#"{{
            "id":"env-preview-1",
            "app_id":"{TEST_APP_ID}",
            "slug":"feat-db-abcde",
            "source_branch":"feat/db-branch",
            "pr_number":42,
            "url":"https://my-app-preview-feat-db-abcde.on.getfloo.com",
            "latest_deploy_id":"deploy-preview-1",
            "latest_deploy_status":"live",
            "latest_commit_sha":"abc123",
            "ttl_hours":72,
            "expires_at":"2026-06-27T10:00:00Z",
            "resources":[],
            "database_branches":[{branches}],
            "managed_resource_branches":[{branches}]
        }}"#
    )
}

// ───────────────────────── Apps ─────────────────────────

#[test]
fn test_apps_list_json() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let _m = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "50".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"apps":[{app}]}}"#, app = app_json()))
        .create();

    floo()
        .args(["--json", "apps", "list"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""apps":[{"#))
        .stdout(predicate::str::contains(TEST_APP_NAME))
        .stdout(predicate::str::contains(TEST_ORG_ID));
}

#[test]
fn test_org_flag_runs_one_command_in_that_org_and_saves_nothing() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let config_path = home.path().join(".floo-local").join("config.json");
    let saved_before = std::fs::read_to_string(&config_path).unwrap();
    let _orgs = server
        .mock("GET", "/v1/orgs")
        .match_header("x-floo-org-id", Matcher::Missing)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"orgs":[{}],"total":1}}"#, org_json()))
        .create();
    let apps = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::Any)
        .match_header("x-floo-org-id", TEST_ORG_ID)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"apps":[{app}]}}"#, app = app_json()))
        .expect(2)
        .create();

    // Before the subcommand or after it: the flag is global.
    for args in [
        ["--json", "--org", "test-org", "apps", "list"],
        ["--json", "apps", "list", "--org", TEST_ORG_ID],
    ] {
        floo()
            .args(args)
            .env("HOME", home.path())
            .assert()
            .success()
            .stdout(predicate::str::contains(TEST_APP_NAME));
    }
    apps.assert();
    assert_eq!(std::fs::read_to_string(&config_path).unwrap(), saved_before);
}

#[test]
fn test_org_flag_unknown_org_fails_before_the_command() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _orgs = server
        .mock("GET", "/v1/orgs")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"orgs":[{}],"total":1}}"#, org_json()))
        .create();
    let apps = server.mock("GET", "/v1/apps").expect(0).create();

    floo()
        .args(["--json", "--org", "another-org", "apps", "list"])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"ORG_NOT_FOUND""#));
    apps.assert();
}

#[test]
fn test_api_requests_name_the_cli_release() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let m = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::Any)
        .match_header("user-agent", Matcher::Regex(r"^floo-cli/\S+$".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"apps":[]}"#)
        .create();

    floo()
        .args(["--json", "apps", "list"])
        .env("HOME", home.path())
        .assert()
        .success();
    m.assert();
}

#[test]
fn test_billing_spend_cap_get_json_uses_cents_key() {
    // #1161: `spend-cap get` emits the cap as `spend_cap_cents`, consistent
    // with `billing usage` and every other *_cents field. The bare `spend_cap`
    // key that drifted between the two commands is gone.
    let mut server = Server::new();
    let home = setup_config(&server);

    let _m = server
        .mock("GET", "/v1/orgs/me")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"id":"{TEST_ORG_ID}","name":"Test Org","slug":"test-org","spend_cap":5000,"current_period_spend_cents":1200,"spend_cap_exceeded":false}}"#
        ))
        .create();

    floo()
        .args(["--json", "billing", "spend-cap", "get"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""spend_cap_cents":5000"#))
        .stdout(predicate::str::contains(
            r#""current_period_spend_cents":1200"#,
        ))
        // The drifted bare key (`"spend_cap":`) must not reappear.
        .stdout(predicate::str::contains(r#""spend_cap":"#).not());
}

#[test]
fn test_billing_usage_period_scopes_derived_fields() {
    // #1161: `--period` must scope every period-derived field. The org's
    // always-current-month columns (current_period_spend_cents=9000,
    // spend_cap_exceeded=false) must NOT leak into a `--period last_month`
    // view — that view's spend and exceeded flag come from the period-scoped
    // breakdown (total_cost_usd=120.0 -> 12000c, over the 10000c cap).
    let mut server = Server::new();
    let home = setup_config(&server);

    let _org = server
        .mock("GET", "/v1/orgs/me")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"id":"{TEST_ORG_ID}","name":"Test Org","slug":"test-org","plan":"paygo","spend_cap":10000,"current_period_spend_cents":9000,"spend_cap_exceeded":false}}"#
        ))
        .create();

    let _limits = server
        .mock("GET", "/v1/billing/limits")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"plan":"paygo","max_spend_cap_cents":20000}"#)
        .create();

    let _breakdown = server
        .mock("GET", "/v1/billing/orgs/me/cost-breakdown")
        .match_query(Matcher::UrlEncoded("period".into(), "last_month".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"period":{"start":"2026-05-01T00:00:00Z","end":"2026-06-01T00:00:00Z","label":"Last month"},"total_cost_usd":120.0,"included_cost_usd":0.0,"apps":[]}"#,
        )
        .create();

    floo()
        .args(["--json", "billing", "usage", "--period", "last_month"])
        .env("HOME", home.path())
        .assert()
        .success()
        // Period-scoped spend from the breakdown (12000c), not the org's 9000c.
        .stdout(predicate::str::contains(r#""period_spend_cents":12000"#))
        // Period-scoped exceeded (12000 >= 10000 cap), not the org's current false.
        .stdout(predicate::str::contains(r#""spend_cap_exceeded":true"#))
        // The stale current-month key is gone from `usage`.
        .stdout(predicate::str::contains("current_period_spend_cents").not());
}

// Each invocation starts a fresh CLI process with output modes reset.
#[test]
fn test_orgs_list_current_memberships_and_read_only_config() {
    // Put the API default second, so choosing the first membership cannot pass.
    // Also exercise a server resolution differing from a valid saved preference.
    for (saved, current_id) in [
        (None, "org-second"),
        (Some("org-first"), "org-first"),
        (Some("org-first"), "org-second"),
        (Some("org-stale"), "org-second"),
    ] {
        for json_mode in [false, true] {
            let mut server = Server::new();
            let home = setup_config(&server);
            let config_path = home.path().join(".floo-local/config.json");
            let mut config: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&config_path).unwrap()).unwrap();
            if let Some(saved) = saved {
                config["default_org"] = saved.into();
            }
            config["unknown_preserved_field"] = "keep me".into();
            std::fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
            let before = std::fs::read(&config_path).unwrap();
            let header = saved.map_or(Matcher::Missing, |id| Matcher::Exact(id.to_string()));
            let memberships = server
                .mock("GET", "/v1/orgs")
                .match_header("authorization", "Bearer floo_test123")
                .match_header("x-floo-org-id", header.clone())
                .with_status(200)
                .with_header("content-type", "application/json")
                .with_body(r#"{"orgs":[{"id":"org-first","name":"First Org","slug":"first","my_role":"admin"},{"id":"org-second","name":"Second Org","slug":"second"}],"total":2}"#)
                .expect(1)
                .create();
            let current = server
                .mock("GET", "/v1/orgs/me")
                .match_header("authorization", "Bearer floo_test123")
                .match_header("x-floo-org-id", header)
                .with_status(200)
                .with_header("content-type", "application/json")
                .with_body(serde_json::json!({"id": current_id}).to_string())
                .expect(1)
                .create();

            let mut cmd = floo();
            cmd.args(["orgs", "list"])
                .env("HOME", home.path())
                .env_remove("FLOO_CONFIG_DIR")
                .env_remove("FLOO_API_URL")
                .env_remove("FORCE_COLOR");
            if json_mode {
                cmd.arg("--json");
            }
            let assertion = cmd.assert().success();
            let output = assertion.get_output();
            let stale = saved == Some("org-stale");
            if json_mode {
                // Parsing the entire stdout rejects multiple JSON envelopes.
                let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(value["success"], true);
                let data = &value["data"];
                assert_eq!(
                    data["orgs"],
                    serde_json::json!([
                        {"id":"org-first", "name":"First Org", "slug":"first", "role":"admin", "current": current_id == "org-first"},
                        {"id":"org-second", "name":"Second Org", "slug":"second", "role":null, "current": current_id == "org-second"}
                    ])
                );
                assert_eq!(data["total"], 2);
                assert_eq!(data["current_org_id"], current_id);
                if stale {
                    let warning = data["warning"].as_str().unwrap();
                    assert!(warning.contains("org-stale"));
                    assert!(warning.contains("not in your organization memberships"));
                    assert!(warning.contains("floo orgs switch"));
                } else {
                    assert!(data["warning"].is_null());
                }
                assert!(output.stderr.is_empty());
            } else {
                assert!(output.stdout.is_empty());
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(stderr.contains(&format!("Current org: {current_id} ({current_id})")));
                assert!(stderr.contains("CURRENT"));
                for id in ["org-first", "org-second"] {
                    let row = stderr
                        .lines()
                        .find(|line| line.contains('│') && line.contains(id))
                        .unwrap();
                    assert_eq!(row.contains('*'), id == current_id);
                    if id == "org-first" {
                        assert!(
                            row.contains("First Org")
                                && row.contains("first")
                                && row.contains("admin")
                        );
                    } else {
                        assert!(
                            row.contains("Second Org")
                                && row.contains("second")
                                && row.contains('-')
                        );
                    }
                }
                assert_eq!(
                    stderr.contains("not in your organization memberships"),
                    stale
                );
                assert_eq!(stderr.contains("floo orgs switch"), stale);
            }
            memberships.assert();
            current.assert();
            assert_eq!(std::fs::read(&config_path).unwrap(), before);
        }
    }
}

#[test]
fn test_orgs_list_empty_memberships_skips_current_org_lookup() {
    for saved in [None, Some("org-stale")] {
        for json_mode in [false, true] {
            let mut server = Server::new();
            let home = setup_config(&server);
            let config_path = home.path().join(".floo-local/config.json");
            if let Some(saved) = saved {
                let mut config: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&config_path).unwrap()).unwrap();
                config["default_org"] = saved.into();
                std::fs::write(&config_path, config.to_string()).unwrap();
            }
            let before = std::fs::read(&config_path).unwrap();
            let memberships = server
                .mock("GET", "/v1/orgs")
                .match_header(
                    "x-floo-org-id",
                    saved.map_or(Matcher::Missing, |id| Matcher::Exact(id.to_string())),
                )
                .with_status(200)
                .with_body(r#"{"orgs":[],"total":0}"#)
                .expect(1)
                .create();
            // With no memberships, resolving a current org would fail. It must
            // not be requested at all, even with a stale saved preference.
            let current = server
                .mock("GET", "/v1/orgs/me")
                .with_status(403)
                .with_body(
                    r#"{"detail":{"code":"ORG_ACCESS_DENIED","message":"No organization."}}"#,
                )
                .expect(0)
                .create();
            let mut cmd = floo();
            cmd.args(["orgs", "list"])
                .env("HOME", home.path())
                .env_remove("FLOO_CONFIG_DIR")
                .env_remove("FLOO_API_URL");
            if json_mode {
                cmd.arg("--json");
            }
            let assertion = cmd.assert().success();
            let output = assertion.get_output();
            let warning = saved.map(|id| format!(
                "Saved default org '{id}' is not in your organization memberships. Run 'floo orgs switch <slug-or-id>' to select an available org."
            ));
            if json_mode {
                let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(
                    value,
                    serde_json::json!({
                        "success": true,
                        "data": {
                            "orgs": [], "total": 0, "current_org_id": null, "warning": warning
                        }
                    })
                );
                assert!(output.stderr.is_empty());
            } else {
                assert!(output.stdout.is_empty());
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(stderr.contains("No organization memberships found."));
                assert!(!stderr.contains("Current org:"));
                if let Some(warning) = warning {
                    assert!(stderr.contains(&warning));
                } else {
                    assert!(!stderr.contains("Saved default org"));
                }
            }
            memberships.assert();
            current.assert();
            assert_eq!(std::fs::read(&config_path).unwrap(), before);
        }
    }
}

#[test]
fn test_orgs_list_stale_default_resolution_error_does_not_guess_or_write() {
    for json_mode in [false, true] {
        let mut server = Server::new();
        let home = setup_config(&server);
        let config_path = home.path().join(".floo-local/config.json");
        let config = serde_json::json!({
            "api_key": "floo_test123", "api_url": server.url(), "default_org": "org-stale"
        });
        std::fs::write(&config_path, config.to_string()).unwrap();
        let before = std::fs::read(&config_path).unwrap();
        let memberships = server
            .mock("GET", "/v1/orgs")
            .match_header("x-floo-org-id", "org-stale")
            .with_status(200)
            .with_body(format!(r#"{{"orgs":[{}],"total":1}}"#, org_json()))
            .create();
        let current = server
            .mock("GET", "/v1/orgs/me")
            .match_header("x-floo-org-id", "org-stale")
            .with_status(403)
            .with_body(r#"{"detail":{"code":"ORG_ACCESS_DENIED","message":"Organization access denied."}}"#)
            .create();
        let mut cmd = floo();
        cmd.args(["orgs", "list"])
            .env("HOME", home.path())
            .env_remove("FLOO_CONFIG_DIR")
            .env_remove("FLOO_API_URL");
        if json_mode {
            cmd.arg("--json");
        }
        let assertion = cmd.assert().failure();
        let output = assertion.get_output();
        let diagnostic = if json_mode {
            let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(value["success"], false);
            assert_eq!(value["error"]["message"], "Organization access denied.");
            assert!(value.get("data").is_none());
            value["error"]["suggestion"].as_str().unwrap().to_string()
        } else {
            assert!(output.stdout.is_empty());
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();
            assert!(!stderr.contains("Current org:"));
            stderr
        };
        assert!(diagnostic.contains("org-stale"));
        assert!(diagnostic.contains("not in your organization memberships"));
        assert!(diagnostic.contains("floo orgs switch"));
        memberships.assert();
        current.assert();
        assert_eq!(std::fs::read(&config_path).unwrap(), before);
    }
}

#[test]
fn test_orgs_invite_json_assigns_role_and_redacts_url() {
    // #1161: `orgs invite` resolves the current org, POSTs email + role in one
    // step, and returns a one-time invite_url that is secret-shaped (redacted
    // in JSON, never printed raw).
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = mock_org_me(&mut server);

    let _invite = server
        .mock("POST", format!("/v1/orgs/{TEST_ORG_ID}/invites").as_str())
        .match_body(Matcher::PartialJson(serde_json::json!({
            "email": "alice@example.com",
            "role": "admin",
        })))
        .with_status(201)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"inv-1","org_id":"org-uuid-5678","email":"alice@example.com","role":"admin","status":"pending","invited_by_id":"u-1","expires_at":"2026-07-01T00:00:00Z","created_at":"2026-06-26T00:00:00Z","invite_url":"https://app.getfloo.com/invite/secret-token-xyz"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "orgs",
            "invite",
            "alice@example.com",
            "--role",
            "admin",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""role":"admin""#))
        // The one-time invite_url is secret-shaped: redacted, never raw.
        .stdout(predicate::str::contains("secret-token-xyz").not())
        .stdout(predicate::str::contains("contains_secrets"));
}

fn sso_status_json() -> &'static str {
    r#"{"id":"sso-config-1","lifecycle":"enabled","status":"active","provider_type":"saml","domains":[{"domain":"example.com","state":"verified"}],"enforcement_ready":true,"enforcement_policy":"optional","recovery_ready":true,"observed_at":"2026-08-28T12:00:00Z"}"#
}

#[test]
fn test_orgs_sso_status_json_uses_exact_org_header() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = mock_org_me(&mut server);
    let _status = server
        .mock(
            "GET",
            format!("/v1/organizations/{TEST_ORG_ID}/sso").as_str(),
        )
        .match_header("x-floo-org-id", TEST_ORG_ID)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(sso_status_json())
        .create();

    floo()
        .args(["--json", "orgs", "sso", "status"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""status":"active""#))
        .stdout(predicate::str::contains(
            r#""enforcement_policy":"optional""#,
        ))
        .stdout(predicate::str::contains("example.com"));
}

#[test]
fn test_orgs_sso_doctor_json_preserves_codes_and_drops_unknown_provider_ids() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = mock_org_me(&mut server);
    let _doctor = server
        .mock(
            "GET",
            format!("/v1/organizations/{TEST_ORG_ID}/sso/doctor").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"credential_status":"not_exact_current_sso","credential_reason":"POLICY_ENFORCED_CREDENTIAL_INCOMPATIBLE","enforcement_access":"step_up_required","provider_reachability":"reachable","next_action":"CLI_REAUTHENTICATE_WITH_ORG_SSO","status":null,"workos_organization_id":"org_provider_secret"}"#,
        )
        .create();

    floo()
        .args(["--json", "orgs", "sso", "doctor"])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(
            r#""next_action":"CLI_REAUTHENTICATE_WITH_ORG_SSO""#,
        ))
        .stdout(predicate::str::contains("org_provider_secret").not());
}

#[test]
fn test_orgs_sso_doctor_healthy_json_exits_zero() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = mock_org_me(&mut server);
    let _doctor = server
        .mock(
            "GET",
            format!("/v1/organizations/{TEST_ORG_ID}/sso/doctor").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"credential_status":"exact_current_sso","credential_reason":"EXACT_CURRENT_BINDING","enforcement_access":"allowed","provider_reachability":"reachable","next_action":null,"status":{}}}"#,
            sso_status_json()
        ))
        .create();

    floo()
        .args(["--json", "orgs", "sso", "doctor"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(
            r#""enforcement_access":"allowed""#,
        ));
}

#[test]
fn test_orgs_sso_portal_json_returns_short_lived_url_once() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = mock_org_me(&mut server);
    let _portal = server
        .mock(
            "POST",
            format!("/v1/organizations/{TEST_ORG_ID}/sso/portal-session").as_str(),
        )
        .match_header("x-floo-org-id", TEST_ORG_ID)
        .match_body(Matcher::Json(serde_json::json!({})))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"sso-config-1","url":"https://setup.example.test/launch/ephemeral","expires_in_seconds":300}"#,
        )
        .create();

    floo()
        .args(["--json", "orgs", "sso", "portal"])
        .env("HOME", home.path())
        .assert()
        .success()
        // The portal link opens a live setup session: redacted unless revealed.
        .stdout(predicate::str::contains("launch/ephemeral").not())
        .stdout(predicate::str::contains("contains_secrets"))
        .stdout(predicate::str::contains(r#""expires_in_seconds":300"#));
}

#[test]
fn test_orgs_sso_directory_json_reveals_the_portal_url_only_when_asked() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = mock_org_me(&mut server);
    let _portal = server
        .mock(
            "POST",
            format!("/v1/organizations/{TEST_ORG_ID}/sso/directory/portal-session").as_str(),
        )
        .match_header("x-floo-org-id", TEST_ORG_ID)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"sso-config-1","url":"https://setup.example.test/launch/dsync","expires_in_seconds":300}"#,
        )
        .create();

    floo()
        .args(["--json", "--reveal-secrets", "orgs", "sso", "directory"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""portal_url":"https://setup.example.test/launch/dsync""#,
        ))
        .stdout(predicate::str::contains("contains_secrets"));
}

#[test]
fn test_orgs_sso_status_shows_the_directory_and_its_issue() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = mock_org_me(&mut server);
    let body = sso_status_json().replace(
        r#""observed_at":"2026-08-28T12:00:00Z"}"#,
        r#""observed_at":"2026-08-28T12:00:00Z","directory":{"status":"linked","provider_type":"okta scim v2.0","synced_at":"2026-11-18T12:00:00Z","issue":"last_admin_kept","people":42,"syncing":true}}"#,
    );
    let _status = server
        .mock(
            "GET",
            format!("/v1/organizations/{TEST_ORG_ID}/sso").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(body)
        .create();

    floo()
        .args(["orgs", "sso", "status"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "okta scim v2.0 (linked), 42 people, synced 2026-11-18T12:00:00Z",
        ))
        .stderr(predicate::str::contains("make someone else an admin"));
}

#[test]
fn test_orgs_sso_enforce_json_returns_browser_handoff_without_opening() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = mock_org_me(&mut server);
    let _doctor = server
        .mock(
            "GET",
            format!("/v1/organizations/{TEST_ORG_ID}/sso/doctor").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"credential_status":"not_applicable","credential_reason":"SESSION_CREDENTIAL","enforcement_access":"not_required","provider_reachability":"reachable","next_action":null,"status":null}"#,
        )
        .create();

    floo()
        .args(["--json", "orgs", "sso", "enforce"])
        .env("HOME", home.path())
        .env("FLOO_APP_URL", "https://dashboard.example.test")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"enable""#))
        .stdout(predicate::str::contains(format!(
            "https://dashboard.example.test/sso/manage?org={TEST_ORG_ID}&action=enable"
        )));
}

#[test]
fn test_orgs_sso_disable_explicit_slug_resolves_and_targets_that_org() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _orgs = server
        .mock("GET", "/v1/orgs")
        .match_header("x-floo-org-id", Matcher::Missing)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"orgs":[{}],"total":1}}"#, org_json()))
        .create();
    let _org = server
        .mock("GET", "/v1/orgs/me")
        .match_header("x-floo-org-id", TEST_ORG_ID)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(org_json())
        .create();
    let _doctor = server
        .mock(
            "GET",
            format!("/v1/organizations/{TEST_ORG_ID}/sso/doctor").as_str(),
        )
        .match_header("x-floo-org-id", TEST_ORG_ID)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"credential_status":"not_exact_current_sso","credential_reason":"POLICY_ENFORCED_CREDENTIAL_INCOMPATIBLE","enforcement_access":"step_up_required","provider_reachability":"reachable","next_action":"CLI_REAUTHENTICATE_WITH_ORG_SSO","status":null}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "orgs",
            "sso",
            "enforcement",
            "disable",
            "--org",
            "test-org",
        ])
        .env("HOME", home.path())
        .env("FLOO_APP_URL", "https://dashboard.example.test")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""action":"disable""#))
        .stdout(predicate::str::contains(TEST_ORG_ID));
}

#[test]
fn test_orgs_sso_doctor_error_preserves_recovery_metadata() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = mock_org_me(&mut server);
    let _doctor = server
        .mock(
            "GET",
            format!("/v1/organizations/{TEST_ORG_ID}/sso/doctor").as_str(),
        )
        .with_status(503)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"detail":{{"code":"SSO_UNAVAILABLE","message":"SSO is unavailable.","next_action":"USE_ORGANIZATION_SSO_RECOVERY","organization_id":"{TEST_ORG_ID}"}}}}"#
        ))
        .create();

    floo()
        .args(["--json", "orgs", "sso", "doctor"])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            r#""next_action":"USE_ORGANIZATION_SSO_RECOVERY""#,
        ))
        .stdout(predicate::str::contains(format!(
            r#""organization_id":"{TEST_ORG_ID}""#
        )));
}

#[test]
fn test_orgs_sso_explicit_unknown_org_fails_before_sso_request() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _orgs = server
        .mock("GET", "/v1/orgs")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"orgs":[{}],"total":1}}"#, org_json()))
        .create();

    floo()
        .args(["--json", "orgs", "sso", "status", "--org", "another-org"])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"ORG_NOT_FOUND""#));
}

#[test]
fn test_orgs_sso_portal_non_enterprise_preserves_plan_code() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = mock_org_me(&mut server);
    let _portal = server
        .mock(
            "POST",
            format!("/v1/organizations/{TEST_ORG_ID}/sso/portal-session").as_str(),
        )
        .with_status(403)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"detail":{"code":"ENTERPRISE_SSO_REQUIRED","message":"Enterprise SSO requires an Enterprise organization plan."}}"#,
        )
        .create();

    floo()
        .args(["--json", "orgs", "sso", "portal"])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            r#""code":"ENTERPRISE_SSO_REQUIRED""#,
        ));
}

#[test]
fn test_orgs_sso_doctor_restricted_identity_preserves_authority_code() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = mock_org_me(&mut server);
    let _doctor = server
        .mock(
            "GET",
            format!("/v1/organizations/{TEST_ORG_ID}/sso/doctor").as_str(),
        )
        .with_status(403)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"detail":{"code":"CONTROL_PLANE_ACCESS_REQUIRED","message":"Control-plane access is required."}}"#,
        )
        .create();

    floo()
        .args(["--json", "orgs", "sso", "doctor"])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            r#""code":"CONTROL_PLANE_ACCESS_REQUIRED""#,
        ));
}

#[test]
fn test_orgs_sso_status_expired_auth_preserves_authentication_code() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _org = server
        .mock("GET", "/v1/orgs/me")
        .with_status(401)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"NOT_AUTHENTICATED","message":"Authentication expired."}}"#)
        .create();

    floo()
        .args(["--json", "orgs", "sso", "status"])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NOT_AUTHENTICATED""#));
}

#[test]
fn test_apps_list_human() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let _m = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "50".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"apps":[{app}]}}"#, app = app_json()))
        .create();

    let _m_org = mock_org_me(&mut server);

    floo()
        .args(["apps", "list"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains(TEST_APP_NAME))
        .stderr(predicate::str::contains("Name"))
        .stderr(predicate::str::contains("Status"))
        .stderr(predicate::str::contains("Org"));
}

#[test]
fn test_apps_invite_posts_role_and_redacts_one_time_url() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _invite = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/invites").as_str(),
        )
        .match_body(Matcher::PartialJson(serde_json::json!({
            "email": "app-user@example.com",
            "role": "admin",
        })))
        .with_status(201)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"invite-1","email":"app-user@example.com","role":"admin","status":"pending","invite_url":"https://app.getfloo.com/app-invite#token=secret-app-token"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "apps",
            "invite",
            "app-user@example.com",
            "--role",
            "admin",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""role":"admin""#))
        .stdout(predicate::str::contains("secret-app-token").not())
        .stdout(predicate::str::contains("contains_secrets"));
}

#[test]
fn test_apps_member_role_uses_canonical_membership_endpoint() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _role = server
        .mock(
            "PATCH",
            format!("/v1/apps/{TEST_APP_ID}/members/membership-1").as_str(),
        )
        .match_body(Matcher::PartialJson(serde_json::json!({"role": "member"})))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"membership-1","email":"app-user@example.com","role":"member","status":"active"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "apps",
            "member-role",
            "membership-1",
            "member",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""role":"member""#));
}

#[test]
fn test_apps_show_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let resolve = mock_resolve_app(&mut server);
    let envs = mock_list_envs(&mut server);

    floo()
        .args(["--json", "apps", "show", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(TEST_APP_ID));
    resolve[0].assert();
    envs.assert();
}

#[test]
fn test_apps_show_by_id_keeps_the_resolved_app() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let id = "00000000-0000-4000-8000-000000000055";
    let app = server
        .mock("GET", format!("/v1/apps/{id}").as_str())
        .with_header("content-type", "application/json")
        .with_body(app_json().replace(TEST_APP_ID, id))
        .create();
    // The same name may now belong to a different app.
    let list = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::Any)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"apps":[{}]}}"#, app_json()))
        .expect(0)
        .create();
    let envs = server
        .mock("GET", format!("/v1/apps/{id}/envs").as_str())
        .with_header("content-type", "application/json")
        .with_body(r#"{"envs":[],"total":0}"#)
        .create();

    floo()
        .args(["--json", "apps", "show", id])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(id));
    app.assert();
    list.assert();
    envs.assert();
}

#[test]
fn test_apps_show_with_app_flag() {
    // Parity with the rest of the CLI's flag-based API: `--app` is
    // accepted in addition to the legacy positional form. Closes
    // feedback 4419e7d3 (2026-05-01) for the `apps show` surface.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _envs = mock_list_envs(&mut server);

    floo()
        .args(["--json", "apps", "show", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(TEST_APP_ID));
}

#[test]
fn test_apps_show_json_reports_runtime_service_account_per_env() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _envs = mock_list_envs(&mut server);

    let out = floo()
        .args(["--json", "apps", "show", TEST_APP_NAME])
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert!(out.status.success());
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let envs = body["data"]["envs"].as_array().unwrap();
    assert_eq!(envs[0]["name"], "dev");
    assert_eq!(envs[0]["runtime_service_account"], TEST_NONPROD_SA);
    assert_eq!(envs[1]["name"], "prod");
    assert!(envs[1]["runtime_service_account"].is_null());
}

#[test]
fn test_apps_show_human_lists_identity_per_env() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _envs = mock_list_envs(&mut server);
    let _m_org = mock_org_me(&mut server);

    floo()
        .args(["apps", "show", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains(format!(
            "Identity: dev  {TEST_NONPROD_SA}"
        )))
        .stderr(predicate::str::contains(
            "prod  \u{2014} (no dedicated identity)",
        ));
}

#[test]
fn test_apps_show_fails_when_env_read_fails() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _envs = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/envs").as_str())
        .with_status(500)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"INTERNAL_ERROR","message":"boom"}}"#)
        .create();

    floo()
        .args(["--json", "apps", "show", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""success":false"#));
}

#[test]
fn test_apps_delete_requires_explicit_confirmation_in_json_mode() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    // No DELETE mock — the command must refuse before reaching that endpoint.
    floo()
        .args(["--json", "apps", "delete", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("CONFIRMATION_REQUIRED"))
        .stdout(predicate::str::contains("yes-i-know-this-destroys-data"));
}

#[test]
fn test_apps_delete_json_with_explicit_flag() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_delete = server
        .mock("DELETE", format!("/v1/apps/{TEST_APP_ID}").as_str())
        .with_status(204)
        .create();

    floo()
        .args([
            "--json",
            "apps",
            "delete",
            TEST_APP_NAME,
            "--yes-i-know-this-destroys-data",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(TEST_APP_ID))
        .stdout(predicate::str::contains(r#""destructive":true"#))
        .stdout(predicate::str::contains(r#""data_loss":true"#))
        .stdout(predicate::str::contains(r#""tier":3"#));
}

#[test]
fn test_apps_delete_force_alias_still_works() {
    // `--force` was the legacy flag. Keep as alias so existing scripts don't
    // break. New code should reach for --yes-i-know-this-destroys-data.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_delete = server
        .mock("DELETE", format!("/v1/apps/{TEST_APP_ID}").as_str())
        .with_status(204)
        .create();

    floo()
        .args(["--json", "apps", "delete", TEST_APP_NAME, "--force"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#));
}

#[test]
fn test_apps_list_api_error() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let _m = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "50".into()),
        ]))
        .with_status(500)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"INTERNAL_ERROR","message":"Server error"}}"#)
        .create();

    floo()
        .args(["--json", "apps", "list"])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""success":false"#))
        .stdout(predicate::str::contains("INTERNAL_ERROR"));
}

// ───────────────────────── Env ─────────────────────────

const TEST_SERVICE_ID: &str = "svc-uuid-1234";
const TEST_SERVICE_NAME: &str = "web";

fn mock_list_services_one(server: &mut Server) -> Mock {
    server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/services").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"services":[{{"id":"{TEST_SERVICE_ID}","name":"{TEST_SERVICE_NAME}"}}]}}"#
        ))
        .create()
}

fn mock_list_services_two(server: &mut Server) -> Mock {
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/services").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"services":[{{"id":"{TEST_SERVICE_ID}","name":"web"}},{{"id":"svc-uuid-5678","name":"api"}}]}}"#
        ))
        .create()
}

#[test]
fn test_env_set_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    // The CLI sends `POST /v1/apps/{id}/env?env=dev`. Mockito's default
    // when `.match_query` is omitted is to require an empty query string
    // (not "match any query"), so we must explicitly match the `env`
    // param or the mock silently fails to register and the server
    // returns its fallback 501 — which the CLI surfaces as API_ERROR
    // with empty message. That's how these four tests drifted into
    // green-by-orphan: nothing runs ci.yml on push so nobody noticed.
    let _m_set = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
                "id":"00000000-0000-0000-0000-000000000001",
                "app_id":"00000000-0000-0000-0000-0000000000aa",
                "env_id":"00000000-0000-0000-0000-0000000000ee",
                "service_id":null,
                "key":"MY_KEY",
                "masked_value":"my_v****",
                "created_at":"2026-04-24T00:00:00Z",
                "updated_at":"2026-04-24T00:00:00Z"
            }"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "env",
            "set",
            "my_key=my_value",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("MY_KEY"));
}

fn set_env_response_body() -> &'static str {
    r#"{
        "id":"00000000-0000-0000-0000-000000000001",
        "app_id":"00000000-0000-0000-0000-0000000000aa",
        "env_id":"00000000-0000-0000-0000-0000000000ee",
        "service_id":null,
        "key":"API_KEY",
        "masked_value":"********",
        "created_at":"2026-04-24T00:00:00Z",
        "updated_at":"2026-04-24T00:00:00Z"
    }"#
}

fn env_set_response(key: &str, service_id: Option<&str>, id: &str) -> String {
    let service_id = service_id
        .map(|value| format!(r#""{value}""#))
        .unwrap_or_else(|| "null".to_string());
    format!(
        r#"{{
            "id":"{id}",
            "app_id":"00000000-0000-0000-0000-0000000000aa",
            "env_id":"00000000-0000-0000-0000-0000000000ee",
            "service_id":{service_id},
            "key":"{key}",
            "masked_value":"value****",
            "created_at":"2026-04-24T00:00:00Z",
            "updated_at":"2026-04-24T00:00:00Z"
        }}"#
    )
}

fn mock_restart_preflight(server: &mut Server, status: usize, body: impl Into<String>) -> Mock {
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/restart/preflight").as_str(),
        )
        .with_status(status)
        .with_header("content-type", "application/json")
        .with_body(body.into())
        .create()
}

fn mock_empty_restart_preflight(server: &mut Server) -> Mock {
    mock_restart_preflight(server, 204, "")
}

fn mock_multi_service_restart_preflight(server: &mut Server) -> Mock {
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/restart/preflight").as_str(),
        )
        .match_query(Matcher::Exact("services=web&services=api".into()))
        .with_status(204)
        .create()
}

fn mock_env_set(
    server: &mut Server,
    service_id: &str,
    status: usize,
    body: impl Into<String>,
) -> Mock {
    mock_env_set_matching(
        server,
        Matcher::Regex(format!(r#""service_id":"{service_id}""#)),
        status,
        body,
    )
}

fn mock_env_set_matching(
    server: &mut Server,
    request: Matcher,
    status: usize,
    body: impl Into<String>,
) -> Mock {
    server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .match_body(request)
        .with_status(status)
        .with_header("content-type", "application/json")
        .with_body(body.into())
        .create()
}

#[test]
fn test_env_set_restart_preflight_blocks_before_write() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_restart_preflight(
        &mut server,
        409,
        r#"{"detail":{"code":"DEPLOY_IN_PROGRESS","message":"A deploy is already in progress."}}"#,
    );
    let _no_set = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .expect(0)
        .create();
    let _no_restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .expect(0)
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(
        output,
        serde_json::json!({
            "success": false,
            "error": {
                "code": "DEPLOY_IN_PROGRESS",
                "message": "Restart did not start because a deploy is already in progress. No env values were changed.",
                "suggestion": "Wait for the active deploy to finish, then retry."
            },
            "data": {
                "env_updated": false,
                "env_update_state": "not_started",
                "restart_started": false,
                "restart_state": "not_started",
                "results": [],
                "unattempted_targets": ["my-app/web"]
            }
        })
    );
}

#[test]
fn test_env_set_restart_refusal_reports_single_persisted_write() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_empty_restart_preflight(&mut server);
    let _set = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        200,
        env_set_response("MY_KEY", Some(TEST_SERVICE_ID), "env-web"),
    );
    let _restart = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/restart").as_str(),
        )
        .with_status(409)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"detail":{"code":"DEPLOY_IN_PROGRESS","message":"A deploy is already in progress."}}"#,
        )
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["success"], false);
    assert_eq!(output["error"]["code"], "DEPLOY_IN_PROGRESS");
    assert_eq!(output["data"]["env_updated"], true);
    assert_eq!(output["data"]["env_update_state"], "complete");
    assert_eq!(output["data"]["restart_started"], false);
    assert_eq!(output["data"]["restart_state"], "not_started");
    assert_eq!(output["data"]["results"].as_array().unwrap().len(), 1);
    assert_eq!(output["data"]["results"][0]["service_id"], TEST_SERVICE_ID);
}

#[test]
fn test_env_set_restart_refusal_reports_every_persisted_service_write() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_two(&mut server);
    let _preflight = mock_multi_service_restart_preflight(&mut server);
    let _set_web = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        200,
        env_set_response("MY_KEY", Some(TEST_SERVICE_ID), "env-web"),
    );
    let _set_api = mock_env_set(
        &mut server,
        "svc-uuid-5678",
        200,
        env_set_response("MY_KEY", Some("svc-uuid-5678"), "env-api"),
    );
    let _restart = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/restart").as_str(),
        )
        .with_status(409)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"detail":{"code":"DEPLOY_IN_PROGRESS","message":"A deploy is already in progress."}}"#,
        )
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--services",
            "web,api",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["error"]["code"], "DEPLOY_IN_PROGRESS");
    assert_eq!(output["data"]["env_updated"], true);
    assert_eq!(output["data"]["restart_started"], false);
    assert_eq!(output["data"]["results"].as_array().unwrap().len(), 2);
    assert_eq!(output["data"]["results"][0]["service_id"], TEST_SERVICE_ID);
    assert_eq!(output["data"]["results"][1]["service_id"], "svc-uuid-5678");
}

#[test]
fn test_env_set_restart_refusal_human_output_names_saved_state() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_empty_restart_preflight(&mut server);
    let _set = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        200,
        env_set_response("MY_KEY", Some(TEST_SERVICE_ID), "env-web"),
    );
    let _restart = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/restart").as_str(),
        )
        .with_status(409)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"detail":{"code":"DEPLOY_IN_PROGRESS","message":"A deploy is already in progress."}}"#,
        )
        .create();

    floo()
        .args([
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("Set MY_KEY on my-app/web."))
        .stderr(predicate::str::contains(
            "Saved MY_KEY on 1 target(s), but restart did not start",
        ));
}

#[test]
fn test_env_set_restart_rejects_prod_before_dry_run_or_io() {
    let server = Server::new();
    let home = setup_config(&server);

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY",
            "--stdin",
            "--env",
            "prod",
            "--restart",
            "--dry-run",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .write_stdin("must-not-be-consumed")
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["error"]["code"], "INVALID_ARGUMENTS");
    assert!(output["error"]["message"]
        .as_str()
        .unwrap()
        .contains("only targets dev"));
}

#[test]
fn test_env_set_restart_preflight_falls_back_only_when_route_is_missing() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_restart_preflight(&mut server, 404, r#"{"detail":"Not Found"}"#);
    let _set = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        200,
        env_set_response("MY_KEY", Some(TEST_SERVICE_ID), "env-web"),
    );
    let _restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .with_status(202)
        .with_header("content-type", "application/json")
        .with_body(r#"{"id":"restart-new","status":"pending","url":null}"#)
        .create();

    floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success();
}

#[test]
fn test_env_set_restart_preflight_keeps_structured_app_not_found_terminal() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_restart_preflight(
        &mut server,
        404,
        r#"{"detail":{"code":"APP_NOT_FOUND","message":"App not found."}}"#,
    );
    let _no_set = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .expect(0)
        .create();
    let _no_restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .expect(0)
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["error"]["code"], "APP_NOT_FOUND");
    assert_eq!(output["data"]["env_updated"], false);
    assert_eq!(output["data"]["restart_state"], "preflight_failed");
}

#[test]
fn test_env_set_restart_preflight_failure_mutates_nothing() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_restart_preflight(
        &mut server,
        503,
        r#"{"detail":{"code":"SERVICE_UNAVAILABLE","message":"Deploy state is unavailable."}}"#,
    );
    let _no_set = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .expect(0)
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY",
            "--stdin",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .write_stdin("must-not-be-used")
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["error"]["code"], "SERVICE_UNAVAILABLE");
    assert_eq!(output["data"]["env_updated"], false);
    assert_eq!(output["data"]["restart_started"], false);
    assert_eq!(output["data"]["restart_state"], "preflight_failed");
}

#[test]
fn test_env_set_reports_partial_multi_service_write_failure() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_two(&mut server);
    let _preflight = mock_multi_service_restart_preflight(&mut server);
    let _set_web = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        200,
        env_set_response("MY_KEY", Some(TEST_SERVICE_ID), "env-web"),
    );
    let _set_api = mock_env_set(
        &mut server,
        "svc-uuid-5678",
        422,
        r#"{"detail":{"code":"INVALID_ENV_VALUE","message":"Value rejected."}}"#,
    );
    let _no_restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .expect(0)
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--services",
            "web,api",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["error"]["code"], "INVALID_ENV_VALUE");
    assert_eq!(output["data"]["env_updated"], true);
    assert_eq!(output["data"]["env_update_state"], "partial");
    assert_eq!(output["data"]["restart_started"], false);
    assert_eq!(
        output["data"]["failed_target"],
        serde_json::json!({"target": "my-app/api", "outcome": "rejected"})
    );
    assert_eq!(output["data"]["results"].as_array().unwrap().len(), 1);
}

#[test]
fn test_env_set_reports_unknown_single_write_without_claiming_no_update() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_empty_restart_preflight(&mut server);
    let _set = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        503,
        r#"{"detail":{"code":"SERVICE_UNAVAILABLE","message":"Write response unavailable."}}"#,
    );
    let _no_restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .expect(0)
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["error"]["code"], "SERVICE_UNAVAILABLE");
    assert_eq!(output["data"]["env_updated"], serde_json::Value::Null);
    assert_eq!(output["data"]["env_update_state"], "unknown");
    assert_eq!(output["data"]["restart_started"], false);
    assert_eq!(
        output["data"]["failed_target"],
        serde_json::json!({"target": "my-app/web", "outcome": "unknown"})
    );
}

#[test]
fn test_env_set_restart_unknown_error_does_not_claim_rollback_or_refusal() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_empty_restart_preflight(&mut server);
    let _set = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        200,
        env_set_response("MY_KEY", Some(TEST_SERVICE_ID), "env-web"),
    );
    let _restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .with_status(500)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"detail":{"code":"RESTART_BACKEND_ERROR","message":"Restart response failed."}}"#,
        )
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["data"]["env_updated"], true);
    assert_eq!(output["data"]["restart_started"], serde_json::Value::Null);
    assert_eq!(output["data"]["restart_state"], "unknown");
    assert!(output["error"]["message"]
        .as_str()
        .unwrap()
        .contains("outcome is unknown"));
}

#[test]
fn test_env_set_restart_dispatch_failure_reports_created_attempt() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_empty_restart_preflight(&mut server);
    let _set = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        200,
        env_set_response("MY_KEY", Some(TEST_SERVICE_ID), "env-web"),
    );
    let _restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .with_status(503)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"RESTART_DISPATCH_FAILED","message":"Dispatch failed."}}"#)
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["error"]["code"], "RESTART_DISPATCH_FAILED");
    assert_eq!(output["data"]["env_updated"], true);
    assert_eq!(output["data"]["restart_started"], serde_json::Value::Null);
    assert_eq!(output["data"]["restart_state"], "attempt_created");
}

#[test]
fn test_env_set_restart_pipeline_failure_reports_started_and_failed() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_empty_restart_preflight(&mut server);
    let _set = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        200,
        env_set_response("MY_KEY", Some(TEST_SERVICE_ID), "env-web"),
    );
    let _restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .with_status(500)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"detail":{"code":"RESTART_PIPELINE_FAILED","message":"Restart pipeline failed unexpectedly."}}"#,
        )
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["error"]["code"], "RESTART_PIPELINE_FAILED");
    assert_eq!(output["data"]["env_updated"], true);
    assert_eq!(output["data"]["restart_started"], true);
    assert_eq!(output["data"]["restart_state"], "failed");
}

#[test]
fn test_env_set_restart_parse_error_reports_started() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_empty_restart_preflight(&mut server);
    let _set = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        200,
        env_set_response("MY_KEY", Some(TEST_SERVICE_ID), "env-web"),
    );
    let _restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .with_status(202)
        .with_header("content-type", "application/json")
        .with_body(r#"{"id":"restart-new","status":"pending""#)
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["error"]["code"], "PARSE_ERROR");
    assert_eq!(output["data"]["env_updated"], true);
    assert_eq!(output["data"]["restart_started"], true);
    assert_eq!(output["data"]["restart_state"], "started");
}

#[test]
fn test_env_set_parse_error_reports_committed_write_before_restart() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_empty_restart_preflight(&mut server);
    let _set = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        200,
        r#"{"id":"env-web","key":"MY_KEY""#,
    );
    let _no_restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .expect(0)
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(output["error"]["code"], "PARSE_ERROR");
    assert_eq!(output["data"]["env_updated"], true);
    assert_eq!(output["data"]["env_update_state"], "complete");
    assert_eq!(output["data"]["restart_started"], false);
    assert_eq!(
        output["data"]["failed_target"],
        serde_json::json!({
            "target": "my-app/web",
            "outcome": "committed_response_unreadable"
        })
    );
}

#[test]
fn test_env_set_pending_restart_reports_started_and_preserves_success_shape() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_empty_restart_preflight(&mut server);
    let env_result = env_set_response("MY_KEY", Some(TEST_SERVICE_ID), "env-web");
    let _set = mock_env_set(&mut server, TEST_SERVICE_ID, 200, env_result.clone());
    let deploy_result = serde_json::json!({"id": "restart-new", "status": "pending", "url": null});
    let _restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .with_status(202)
        .with_header("content-type", "application/json")
        .with_body(deploy_result.to_string())
        .create();

    let assert = floo()
        .args([
            "--json",
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success();

    let output: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    let mut expected_env: serde_json::Value = serde_json::from_str(&env_result).unwrap();
    expected_env["is_secret"] = serde_json::Value::Bool(false);
    assert_eq!(
        output,
        serde_json::json!({
            "success": true,
            "data": {
                "env": expected_env,
                "deploy": deploy_result
            }
        })
    );
}

#[test]
fn test_env_set_pending_restart_human_output_says_started_not_completed() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _preflight = mock_empty_restart_preflight(&mut server);
    let _set = mock_env_set(
        &mut server,
        TEST_SERVICE_ID,
        200,
        env_set_response("MY_KEY", Some(TEST_SERVICE_ID), "env-web"),
    );
    let _restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .with_status(202)
        .with_header("content-type", "application/json")
        .with_body(r#"{"id":"restart-new","status":"pending","url":null}"#)
        .create();

    floo()
        .args([
            "env",
            "set",
            "MY_KEY=my_value",
            "--restart",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("Restart started."))
        .stderr(predicate::str::contains("Restarted").not());
}

#[test]
fn test_env_set_stdin() {
    // #1152: a secret value piped on stdin keeps it out of argv / shell history.
    // The trailing newline from `echo` is stripped before it reaches the API.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    let _m_set = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .match_body(Matcher::Regex(r#""value":"supersecret""#.to_string()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(set_env_response_body())
        .create();

    floo()
        .args([
            "--json",
            "env",
            "set",
            "API_KEY",
            "--stdin",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .write_stdin("supersecret\n")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#));
}

#[test]
fn test_env_set_hint_names_how_each_environment_applies_values() {
    // `floo deploy --restart` only restarts dev; prod takes values on release.
    for (env, expected, absent) in [
        (
            "dev",
            "`floo deploy --restart` applies them",
            "floo promote",
        ),
        (
            "prod",
            "next prod release: run `floo promote`",
            "deploy --restart",
        ),
    ] {
        for stdin in [false, true] {
            let mut server = Server::new();
            let home = setup_config(&server);
            let _resolve = mock_resolve_app(&mut server);
            let _services = mock_list_services_one(&mut server);
            let _m_set = server
                .mock("POST", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
                .match_query(Matcher::UrlEncoded("env".into(), env.into()))
                .with_status(200)
                .with_header("content-type", "application/json")
                .with_body(set_env_response_body())
                .create();

            let key = if stdin { "API_KEY" } else { "API_KEY=v" };
            let mut args = vec!["env", "set", key, "--app", TEST_APP_NAME, "--env", env];
            if stdin {
                args.push("--stdin");
            }
            floo()
                .args(&args)
                .env("HOME", home.path())
                .write_stdin("v\n")
                .assert()
                .success()
                .stderr(predicate::str::contains(expected))
                .stderr(predicate::str::contains(absent).not());
        }
    }
}

#[test]
fn test_env_set_sends_requested_is_secret() {
    // No flag leaves is_secret out, so the API decides: a new key becomes a
    // secret unless it has a build-time prefix, and an existing key keeps its
    // type (getfloo/floo#3141).
    for (flag, is_secret) in [
        (None, None),
        (Some("--secret"), Some(true)),
        (Some("--config"), Some(false)),
    ] {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let _services = mock_list_services_one(&mut server);
        let mut request = serde_json::json!({
            "key": "API_KEY",
            "value": "v",
            "service_id": TEST_SERVICE_ID,
        });
        if let Some(is_secret) = is_secret {
            request["is_secret"] = serde_json::json!(is_secret);
        }
        let set = mock_env_set_matching(
            &mut server,
            Matcher::Json(request),
            200,
            set_env_response_body(),
        );

        let mut args = vec!["--json", "env", "set", "API_KEY=v", "--app", TEST_APP_NAME];
        args.extend(flag);
        floo()
            .args(&args)
            .env("HOME", home.path())
            .assert()
            .success();
        set.assert();
    }
}

#[test]
fn test_env_set_sends_allowed_hosts() {
    // A sandbox's `Secret.from_name` is refused a secret with no allowed hosts,
    // so the CLI must be able to set them: repeated or comma-separated.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let set = mock_env_set_matching(
        &mut server,
        Matcher::Json(serde_json::json!({
            "key": "API_KEY",
            "value": "v",
            "service_id": TEST_SERVICE_ID,
            "is_secret": true,
            "allowed_hosts": ["api.openai.com", "*.stripe.com", "example.com"],
        })),
        200,
        set_env_response_body(),
    );

    floo()
        .args([
            "--json",
            "env",
            "set",
            "API_KEY=v",
            "--app",
            TEST_APP_NAME,
            "--secret",
            "--allowed-host",
            "api.openai.com,*.stripe.com",
            "--allowed-host",
            "example.com",
        ])
        .env("HOME", home.path())
        .assert()
        .success();
    set.assert();
}

#[test]
fn test_env_get_secret_explains_it_cannot_be_read_back() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);
    let _m_get = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/env/STRIPE_KEY").as_str(),
        )
        .match_query(Matcher::Any)
        .with_status(403)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"detail":{"code":"ENV_VAR_WRITE_ONLY","message":"'STRIPE_KEY' is write-only."}}"#,
        )
        .create();

    floo()
        .args(["--json", "env", "get", "STRIPE_KEY", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            "STRIPE_KEY is a secret; secrets cannot be read back.",
        ));
}

#[test]
fn test_env_set_value_file() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    let dir = TempDir::new().unwrap();
    let secret_path = dir.path().join("secret.txt");
    std::fs::write(&secret_path, "filesecret\n").unwrap();

    let _m_set = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .match_body(Matcher::Regex(r#""value":"filesecret""#.to_string()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(set_env_response_body())
        .create();

    floo()
        .args([
            "--json",
            "env",
            "set",
            "API_KEY",
            "--value-file",
            secret_path.to_str().unwrap(),
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#));
}

#[test]
fn test_env_set_stdin_rejects_inline_value() {
    // KEY=VALUE alongside --stdin is ambiguous (value given two ways) — refuse.
    let server = Server::new();
    let home = setup_config(&server);

    floo()
        .args([
            "env",
            "set",
            "API_KEY=inline",
            "--stdin",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .write_stdin("piped")
        .assert()
        .failure()
        .stderr(predicate::str::contains("key only"));
}

#[test]
fn test_env_set_dry_run_stdin_does_not_read() {
    // Dry-run mutates nothing and must not consume stdin; it previews the key
    // and names the value source. No POST mock is registered, so a real call
    // would surface as an error — the test passing proves none was made.
    let server = Server::new();
    let home = setup_config(&server);

    floo()
        .args([
            "env",
            "set",
            "API_KEY",
            "--stdin",
            "--dry-run",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("value from stdin"));
}

#[test]
fn test_env_set_stdin_and_value_file_mutually_exclusive() {
    // The value must come from exactly one source. clap's reciprocal
    // conflicts_with rejects --stdin together with --value-file at parse time;
    // this pins that wiring against accidental removal.
    let server = Server::new();
    let home = setup_config(&server);

    floo()
        .args([
            "env",
            "set",
            "API_KEY",
            "--stdin",
            "--value-file",
            "/tmp/whatever",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .write_stdin("x")
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn test_env_list_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    // With no `--services`, `env list` reads all vars (service_id omitted).
    // For a single-service app the API returns that service's vars plus
    // app-level; the CLI keeps the plain Key/Value table (no Service column).
    let _m_list = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"env_vars":[{"key":"DATABASE_URL","masked_value":"********","service_id":null}]}"#,
        )
        .create();

    floo()
        .args(["--json", "env", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("env_vars"))
        .stdout(predicate::str::contains("DATABASE_URL"));
}

#[test]
fn test_env_unset_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    let _m_del = server
        .mock(
            "DELETE",
            format!("/v1/apps/{TEST_APP_ID}/env/MY_KEY").as_str(),
        )
        .match_query(Matcher::UrlEncoded(
            "service_id".into(),
            TEST_SERVICE_ID.into(),
        ))
        .with_status(204)
        .create();

    floo()
        .args(["--json", "env", "unset", "my_key", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("MY_KEY"));
}

#[test]
fn test_env_get_json() {
    // PR #138 made `--json` redact secret-shaped values by default and
    // stamp the payload with `contains_secrets: true`. `floo env get` is
    // the canonical secret-fetch surface, so the redacted shape is what
    // agents will see; revealing the plaintext now requires the explicit
    // global flag (covered by `test_env_get_json_reveal_secrets` below).
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    let _m_get = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/env/MY_KEY").as_str())
        .match_query(Matcher::UrlEncoded(
            "service_id".into(),
            TEST_SERVICE_ID.into(),
        ))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"key":"MY_KEY","value":"secret123"}"#)
        .create();

    floo()
        .args(["--json", "env", "get", "MY_KEY", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""contains_secrets":true"#))
        .stdout(predicate::str::contains(r#""value":"***REDACTED***""#))
        .stdout(predicate::str::contains("secret123").not());
}

#[test]
fn test_env_get_json_reveal_secrets() {
    // `--reveal-secrets` opts back in to plaintext for callers that
    // control where the JSON goes. The `contains_secrets` marker still
    // fires so harnesses can detect-and-refuse even under reveal.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    let _m_get = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/env/MY_KEY").as_str())
        .match_query(Matcher::UrlEncoded(
            "service_id".into(),
            TEST_SERVICE_ID.into(),
        ))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"key":"MY_KEY","value":"secret123"}"#)
        .create();

    floo()
        .args([
            "--json",
            "--reveal-secrets",
            "env",
            "get",
            "MY_KEY",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""contains_secrets":true"#))
        .stdout(predicate::str::contains("secret123"));
}

#[test]
fn test_env_get_human_nonsecret_raw_stdout() {
    // A non-secret key (LOG_LEVEL is on the redactor allowlist; "debug" is not
    // credential-shaped) prints its plaintext to stdout in human mode, with no
    // --reveal-secrets needed — `env get` stays convenient for plain config.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    let _m_get = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/env/LOG_LEVEL").as_str(),
        )
        .match_query(Matcher::UrlEncoded(
            "service_id".into(),
            TEST_SERVICE_ID.into(),
        ))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"key":"LOG_LEVEL","value":"debug"}"#)
        .create();

    floo()
        .args(["env", "get", "LOG_LEVEL", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("debug"));
}

#[test]
fn test_env_get_human_secret_refused_without_reveal() {
    // Regression for the #1152 inversion: human `env get` on a secret-shaped key
    // must NOT print plaintext. It refuses with SECRET_REVEAL_REQUIRED and emits
    // nothing usable on stdout — matching the --json path, which redacts.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    let _m_get = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/env/DATABASE_URL").as_str(),
        )
        .match_query(Matcher::UrlEncoded(
            "service_id".into(),
            TEST_SERVICE_ID.into(),
        ))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"key":"DATABASE_URL","value":"postgres://u:p@h/db"}"#)
        .create();

    floo()
        .args(["env", "get", "DATABASE_URL", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("postgres://u:p@h/db").not())
        .stderr(predicate::str::contains("reveal-secrets"));
}

#[test]
fn test_env_get_human_secret_printed_with_reveal() {
    // `--reveal-secrets` opts back in to plaintext on stdout for the same key.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    let _m_get = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/env/DATABASE_URL").as_str(),
        )
        .match_query(Matcher::UrlEncoded(
            "service_id".into(),
            TEST_SERVICE_ID.into(),
        ))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"key":"DATABASE_URL","value":"postgres://u:p@h/db"}"#)
        .create();

    floo()
        .args([
            "--reveal-secrets",
            "env",
            "get",
            "DATABASE_URL",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("postgres://u:p@h/db"));
}

fn inline_env_project() -> TempDir {
    let project = TempDir::new().unwrap();
    std::fs::write(project.path().join("floo.app.toml"), "[app]\nname = 'my-app'\n[services.web]\ntype = 'web'\npath = '.'\nport = 3000\nenv_file = '.custom.env'\n").unwrap();
    std::fs::write(project.path().join(".custom.env"), "COLOR=blue\n").unwrap();
    project
}

#[test]
fn test_env_import_all_preflight_makes_no_post() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let project = inline_env_project();
    let writes = server.mock("POST", Matcher::Any).expect(0).create();
    floo()
        .args(["--json", "env", "import", "--all", "--preflight"])
        .current_dir(project.path())
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("COLOR"))
        .stdout(predicate::str::contains("blue").not());
    writes.assert();
}

#[test]
fn test_env_import_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    // CLI sends `POST /v1/apps/{id}/env/import?env=dev` — must match
    // the env query param explicitly (see test_env_set_json comment).
    let _m_import = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/env/import").as_str(),
        )
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"imported":2}"#)
        .create();

    // Write a temp .env file
    let env_dir = TempDir::new().unwrap();
    let env_path = env_dir.path().join(".env");
    std::fs::write(&env_path, "KEY1=val1\nKEY2=val2\n").unwrap();

    floo()
        .args([
            "--json",
            "env",
            "import",
            env_path.to_str().unwrap(),
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("imported"));
}

#[test]
fn test_env_list_all_services_no_flag() {
    // #1152: `env list` with no --services on a multi-service app no longer
    // errors MULTIPLE_SERVICES. It reads every service's vars plus app-level in
    // one pass (service_id omitted => the API returns all).
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_two(&mut server);

    let _m_list = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"env_vars":[
                {"key":"DATABASE_URL","masked_value":"********","service_id":"svc-uuid-1234"},
                {"key":"API_TOKEN","masked_value":"********","service_id":"svc-uuid-5678"},
                {"key":"LOG_LEVEL","masked_value":"********","service_id":null}
            ]}"#,
        )
        .create();

    floo()
        .args(["--json", "env", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("DATABASE_URL"))
        .stdout(predicate::str::contains("API_TOKEN"))
        .stdout(predicate::str::contains("LOG_LEVEL"));
}

#[test]
fn test_env_list_human_shows_scope_when_mixed() {
    // codex #1152: even a single-service app can return app-level rows
    // alongside the service's. The human table must label the scope so the two
    // are distinguishable — the `Service` column appears whenever scopes differ.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_one(&mut server);

    let _m_list = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"env_vars":[
                {{"key":"APP_WIDE","masked_value":"********","service_id":null}},
                {{"key":"DB_URL","masked_value":"********","service_id":"{TEST_SERVICE_ID}"}}
            ]}}"#
        ))
        .create();

    // Human mode renders the table to stderr.
    floo()
        .args(["env", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("Service"))
        .stderr(predicate::str::contains("(app)"))
        .stderr(predicate::str::contains(TEST_SERVICE_NAME));
}

#[test]
fn test_env_list_human_shows_scope_when_multi_service_single_scope() {
    // codex #1152: a multi-service app whose vars currently all sit in one
    // service must still show the Service column — otherwise rows are
    // indistinguishable from app-level or another service's vars.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_list_services_two(&mut server);

    let _m_list = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"env_vars":[
                {{"key":"DB_URL","masked_value":"********","service_id":"{TEST_SERVICE_ID}"}},
                {{"key":"WORKERS","masked_value":"********","service_id":"{TEST_SERVICE_ID}"}}
            ]}}"#
        ))
        .create();

    floo()
        .args(["env", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("Service"))
        .stderr(predicate::str::contains(TEST_SERVICE_NAME));
}

#[test]
fn test_env_list_human_no_scope_column_when_serviceless() {
    // A service-less app has a single possible scope (app-level), so the plain
    // Key/Value table reads cleaner — no Service column.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _services = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/services").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"services":[]}"#)
        .create();

    let _m_list = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"env_vars":[{"key":"LOG_LEVEL","masked_value":"********","service_id":null}]}"#,
        )
        .create();

    floo()
        .args(["env", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("LOG_LEVEL"))
        .stderr(predicate::str::contains("Service").not());
}

// ───────────────────────── Domains ─────────────────────────

#[test]
fn test_domains_list_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_services_single(&mut server);

    let _m_list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/domains").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"domains":[{"hostname":"app.example.com","status":"PENDING","dns_records":[{"type":"CNAME","name":"app.example.com","value":"test.getfloo.com","purpose":"traffic"}],"blocker":"AWAITING_DNS","status_reason":"Publish the DNS record."}]}"#,
        )
        .create();

    floo()
        .args(["--json", "domains", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("domains"))
        .stdout(predicate::str::contains("app.example.com"))
        .stdout(predicate::str::contains(r#""dns_records":[{"#))
        .stdout(predicate::str::contains(r#""blocker":"AWAITING_DNS""#));
}

#[test]
fn test_domains_list_is_app_level_on_multi_service() {
    // #1161: custom domains are app/ingress-level, so `domains list` lists
    // every domain on the app and never demands a service target — even on a
    // multi-service app. It does not resolve services at all (no /services
    // call is mocked here, and the command must still succeed).
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/domains").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"domains":[{"hostname":"api.example.com","status":"ACTIVE","dns_records":[],"blocker":null,"status_reason":null}]}"#)
        .create();

    floo()
        .args(["--json", "domains", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("api.example.com"));
}

#[test]
fn test_domains_show_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/domains").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"domains":[{"hostname":"app.example.com","status":"pending","dns_records":[{"type":"CNAME","name":"app.example.com","value":"test.getfloo.com","purpose":"traffic"}],"blocker":"AWAITING_DNS","status_reason":"Publish the DNS record.","service_name":"web","ssl_status":"pending","verified":false,"created_at":"2024-01-01T00:00:00Z"}]}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "domains",
            "show",
            "app.example.com",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("app.example.com"))
        .stdout(predicate::str::contains(r#""dns_records":[{"#))
        .stdout(predicate::str::contains(r#""blocker":"AWAITING_DNS""#));
}

#[test]
fn test_domains_show_not_found() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/domains").as_str())
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"domains":[]}"#)
        .create();

    floo()
        .args([
            "--json",
            "domains",
            "show",
            "missing.example.com",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("DOMAIN_NOT_FOUND"));
}

#[test]
fn test_domains_watch_becomes_active() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/domains").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"domains":[{"hostname":"app.example.com","status":"active","dns_records":[{"type":"CNAME","name":"app.example.com","value":"test.getfloo.com","purpose":"traffic"}],"blocker":null,"status_reason":null}]}"#)
        .create();

    floo()
        .args([
            "--json",
            "domains",
            "watch",
            "app.example.com",
            "--app",
            TEST_APP_NAME,
            "--timeout",
            "60",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("active"))
        .stdout(predicate::str::contains(r#""dns_records":[{"#))
        .stdout(predicate::str::contains(r#""blocker":null"#));
}

#[test]
fn test_domains_watch_fails_on_failed_status() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/domains").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"domains":[{"hostname":"app.example.com","status":"failed","dns_records":[],"blocker":"CERT_FAILED","status_reason":"Certificate issuance failed."}]}"#)
        .create();

    floo()
        .args([
            "--json",
            "domains",
            "watch",
            "app.example.com",
            "--app",
            TEST_APP_NAME,
            "--timeout",
            "60",
        ])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("DOMAIN_VERIFICATION_FAILED"));
}

#[test]
fn test_domains_watch_timeout() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/domains").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"domains":[{"hostname":"app.example.com","status":"pending","dns_records":[{"type":"CNAME","name":"app.example.com","value":"test.getfloo.com","purpose":"traffic"}],"blocker":"AWAITING_DNS","status_reason":"Publish the DNS record."}]}"#)
        .create();

    floo()
        .args([
            "domains",
            "watch",
            "app.example.com",
            "--app",
            TEST_APP_NAME,
            "--timeout",
            "0",
        ])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("Publish the DNS record."))
        .stderr(predicate::str::contains("DOMAIN_WATCH_TIMEOUT"));
}

// ───────────────────────── Rollbacks ─────────────────────────

#[test]
fn test_deploy_list_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("include_build_logs".into(), "false".into()),
            Matcher::UrlEncoded("limit".into(), "20".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"deploys":[{"id":"deploy-123","status":"live","runtime":"nodejs","created_at":"2024-01-01T00:00:00Z","started_at":"2024-01-01T00:00:00Z","finished_at":"2024-01-01T00:02:00Z","duration_ms":120000,"failure_reason":null,"failing_stage":null,"build_logs":"massive-build-log"}],"total":1,"page":1,"per_page":20,"limit":20,"next_cursor":"cursor-next","has_more":true}"#,
        )
        .create();

    floo()
        .args(["--json", "deploys", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("deploys"))
        .stdout(predicate::str::contains("deploy-123"))
        .stdout(predicate::str::contains(r#""duration_ms":120000"#))
        .stdout(predicate::str::contains(r#""next_cursor":"cursor-next""#))
        .stdout(predicate::str::contains(r#""has_more":true"#))
        .stdout(predicate::str::contains("build_logs").not())
        .stdout(predicate::str::contains("massive-build-log").not());
}

#[test]
fn test_deploy_list_json_sends_cursor_and_limit() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("include_build_logs".into(), "false".into()),
            Matcher::UrlEncoded("limit".into(), "2".into()),
            Matcher::UrlEncoded("cursor".into(), "cursor-1".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"deploys":[],"total":5,"page":2,"per_page":2,"limit":2,"next_cursor":"cursor-2","has_more":true}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "deploys",
            "--app",
            TEST_APP_NAME,
            "--limit",
            "2",
            "--cursor",
            "cursor-1",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""limit":2"#))
        .stdout(predicate::str::contains(r#""next_cursor":"cursor-2""#));
}

#[test]
fn test_deploy_rollback_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_rollback = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/rollback").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"deploy-456","status":"live","runtime":"nodejs","created_at":"2024-01-02T00:00:00Z"}"#,
        )
        .create();

    floo()
        .args(["--json", "rollback", TEST_APP_NAME, "deploy-456", "--yes"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("deploy"))
        .stdout(predicate::str::contains(r#""destructive":true"#))
        .stdout(predicate::str::contains(r#""data_loss":false"#))
        .stdout(predicate::str::contains(r#""tier":2"#));
}

#[test]
fn test_rollback_says_the_database_was_not_rolled_back() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _m_rollback = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/rollback").as_str())
        .with_status(201)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"deploy-789","status":"live","created_at":"2024-01-02T00:00:00Z",
            "steps":[{"name":"migrate","status":"skipped","skip_reason":"migrations do not run. To put the database back as it was then, run `floo db restore --to 2026-12-07T18:30:05Z`"}]}"#,
        )
        .create();

    floo()
        .args(["rollback", TEST_APP_NAME, "deploy-456", "--yes"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Database not rolled back: migrations do not run. To put the database back",
        ))
        .stderr(predicate::str::contains("--to 2026-12-07T18:30:05Z"));
}

#[test]
fn test_deploy_rollback_refuses_without_yes_in_json_mode() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    // No rollback mock — the command must refuse before reaching that endpoint.

    floo()
        .args(["--json", "rollback", TEST_APP_NAME, "deploy-456"])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("CONFIRMATION_REQUIRED"));
}

// ───────────────────────── Logs ─────────────────────────

#[test]
fn test_logs_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_logs = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/logs").as_str(),
        )
        .match_query(Matcher::UrlEncoded("limit".into(), "100".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"logs":[{"timestamp":"2024-01-01T00:00:00Z","severity":"INFO","message":"Server started","service_name":"web"}],"app_name":"my-app"}"#,
        )
        .create();

    floo()
        .args(["--json", "logs", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("logs"))
        .stdout(predicate::str::contains("app_name"));
}

#[test]
fn test_logs_query_json_with_deployment_filter() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_logs = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/logs").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("limit".into(), "100".into()),
            Matcher::UrlEncoded("deployment".into(), "latest".into()),
            Matcher::UrlEncoded("env".into(), "prod".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"logs":[{"timestamp":"2024-01-01T00:00:00Z","severity":"INFO","message":"Prod deploy booted","deployment_id":"deploy-123","service_name":"web","deploy_context":{"deploy_id":"deploy-123"}}],"total":1,"app_name":"my-app","limit":100,"next_cursor":"cursor-next","has_more":true}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "logs",
            "query",
            "--app",
            TEST_APP_NAME,
            "--deployment",
            "latest",
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("Prod deploy booted"))
        .stdout(predicate::str::contains(r#""deployment_id":"deploy-123""#))
        .stdout(predicate::str::contains(r#""next_cursor":"cursor-next""#))
        .stdout(predicate::str::contains(r#""has_more":true"#));
}

#[test]
fn test_logs_query_json_sends_cursor_and_limit_alias() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_logs = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/logs").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("limit".into(), "25".into()),
            Matcher::UrlEncoded("cursor".into(), "cursor-123".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"logs":[{"timestamp":"2024-01-01T00:00:00Z","severity":"INFO","message":"Next page","service_name":"web"}],"total":1,"app_name":"my-app","limit":25,"next_cursor":null,"has_more":false}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "logs",
            "query",
            "--app",
            TEST_APP_NAME,
            "--limit",
            "25",
            "--cursor",
            "cursor-123",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Next page"))
        .stdout(predicate::str::contains(r#""limit":25"#))
        .stdout(predicate::str::contains(r#""has_more":false"#));
}

#[test]
fn test_logs_human() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_logs = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/logs").as_str(),
        )
        .match_query(Matcher::UrlEncoded("limit".into(), "100".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"logs":[{"timestamp":"2024-01-01T00:00:00Z","severity":"INFO","message":"Server started","service_name":"web"}],"app_name":"my-app"}"#,
        )
        .create();

    floo()
        .args(["logs", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("App:"))
        .stderr(predicate::str::contains(TEST_APP_NAME))
        .stderr(predicate::str::contains("Server started"));
}

#[test]
fn test_logs_human_cron_rows_show_cron_prefix_even_when_filtered() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_logs = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/logs").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("limit".into(), "100".into()),
            Matcher::UrlEncoded("cron".into(), "knowledge-sync".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"logs":[{"timestamp":"2024-01-01T00:00:00Z","severity":"DEFAULT","message":"sync complete","service_name":null,"cron_job_name":"knowledge-sync"}],"app_name":"my-app"}"#,
        )
        .create();

    floo()
        .args(["logs", "--app", TEST_APP_NAME, "--cron", "knowledge-sync"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("[cron:knowledge-sync]"))
        .stderr(predicate::str::contains("sync complete"));
}

#[test]
fn test_cron_commands_target_the_requested_env() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/cron").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "prod".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"cron_jobs":[]}"#)
        .create();
    let m_run = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/cron/nightly/run").as_str(),
        )
        .match_query(Matcher::UrlEncoded("env".into(), "prod".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"name":"nightly","triggered":true,"message":"Cron job triggered."}"#)
        .create();

    floo()
        .args(["cron", "list", "--app", TEST_APP_NAME, "--env", "prod"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("No cron jobs configured in prod."));
    floo()
        .args([
            "cron",
            "run",
            "nightly",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
            "--no-wait",
        ])
        .env("HOME", home.path())
        .assert()
        .success();
    m_run.assert();
}

/// `floo cron run` answers with the run's result: the job as GET returns it before
/// the trigger, then with a later `last_run_at` and the status given.
fn cron_run_with_result(status: &str) -> assert_cmd::assert::Assert {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let job = |last_run_at: &str, last_status: &str| {
        format!(
            r#"{{"id":"cj-1","name":"nightly","schedule":"0 9 * * *","command":"run","service_name":"web","timeout":60,"enabled":true,"last_run_at":{last_run_at},"last_status":{last_status}}}"#
        )
    };
    let before = job(r#""2026-12-06T09:00:00Z""#, r#""success""#);
    let running = job(r#""2026-12-07T09:00:00Z""#, "null");
    let done = job(r#""2026-12-07T09:00:00Z""#, &format!(r#""{status}""#));
    let reads = AtomicUsize::new(0);
    let _get = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/cron/nightly").as_str(),
        )
        .match_query(Matcher::Any)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body_from_request(move |_| {
            let body = match reads.fetch_add(1, Ordering::SeqCst) {
                0 => &before,
                1 => &running,
                _ => &done,
            };
            body.clone().into_bytes()
        })
        .create();
    let _run = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/cron/nightly/run").as_str(),
        )
        .match_query(Matcher::Any)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"name":"nightly","triggered":true,"message":"queued"}"#)
        .create();
    floo()
        .args(["cron", "run", "nightly", "--app", TEST_APP_NAME, "--json"])
        .env("HOME", home.path())
        .assert()
}

#[test]
fn test_cron_run_waits_for_the_run_and_reports_success() {
    let out = cron_run_with_result("success").success();
    let body: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(body["data"]["status"], "success");
    assert_eq!(body["data"]["last_run_at"], "2026-12-07T09:00:00Z");
}

#[test]
fn test_cron_run_that_fails_exits_1_and_points_at_its_logs() {
    let out = cron_run_with_result("failed").failure();
    let body: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(body["error"]["code"], "CRON_RUN_FAILED");
    assert_eq!(body["data"]["status"], "failed");
    let suggestion = body["error"]["suggestion"].as_str().unwrap();
    assert!(suggestion.contains("floo logs --cron nightly --env dev"));
}

#[test]
fn test_logs_from_config_file() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.service.toml"),
        format!(
            r#"[app]
name = "{TEST_APP_NAME}"

[service]
name = "web"
type = "web"
port = 3000
ingress = "public"
"#
        ),
    )
    .unwrap();

    let _m_logs = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/logs").as_str(),
        )
        .match_query(Matcher::UrlEncoded("limit".into(), "100".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"logs":[{"timestamp":"2024-01-01T00:00:00Z","severity":"INFO","message":"Config resolved","service_name":"web"}],"app_name":"my-app"}"#,
        )
        .create();

    floo()
        .args(["--json", "logs"])
        .env("HOME", home.path())
        .current_dir(project.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("Config resolved"));
}

#[test]
fn test_logs_no_config_no_app_errors() {
    let server = Server::new();
    let home = setup_config(&server);

    let project = TempDir::new().unwrap();

    floo()
        .args(["--json", "logs"])
        .env("HOME", home.path())
        .current_dir(project.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"NO_CONFIG_FOUND"#));
}

#[test]
fn test_logs_multi_services() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_logs_api = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/logs").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("limit".into(), "100".into()),
            Matcher::UrlEncoded("service".into(), "api".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"logs":[{"timestamp":"2024-01-01T00:00:01Z","severity":"INFO","message":"API log","service_name":"api"}],"app_name":"my-app"}"#,
        )
        .create();

    let _m_logs_web = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/logs").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("limit".into(), "100".into()),
            Matcher::UrlEncoded("service".into(), "web".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"logs":[{"timestamp":"2024-01-01T00:00:00Z","severity":"INFO","message":"Web log","service_name":"web"}],"app_name":"my-app"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "logs",
            "--app",
            TEST_APP_NAME,
            "--services",
            "api",
            "--services",
            "web",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("API log"))
        .stdout(predicate::str::contains("Web log"));
}

#[test]
fn test_logs_search_filter() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_logs = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/logs").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("limit".into(), "100".into()),
            Matcher::UrlEncoded("search".into(), "error".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"logs":[{"timestamp":"2024-01-01T00:00:01Z","severity":"ERROR","message":"Connection error occurred","service_name":"web"}],"app_name":"my-app"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "logs",
            "--app",
            TEST_APP_NAME,
            "--search",
            "error",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("Connection error occurred"))
        .stdout(predicate::str::contains("Server started").not());
}

#[test]
fn test_logs_single_service_no_prefix() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_logs = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/logs").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("limit".into(), "100".into()),
            Matcher::UrlEncoded("service".into(), "api".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"logs":[{"timestamp":"2024-01-01T00:00:00Z","severity":"INFO","message":"Single service log","service_name":"api"}],"app_name":"my-app"}"#,
        )
        .create();

    floo()
        .args(["logs", "--app", TEST_APP_NAME, "--services", "api"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("Single service log"))
        .stderr(predicate::str::contains("[api]").not());
}

// ───────────────────────── Request logs ─────────────────────────

#[test]
fn test_logs_requests_json_default_tail() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_req = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/requests").as_str(),
        )
        .match_query(Matcher::UrlEncoded("limit".into(), "100".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"requests":[{"timestamp":"2026-04-30T15:42:21Z","method":"GET","path":"/","host":"my-app.on.getfloo.com","status_code":401,"latency_ms":12,"access_mode":"public","user_identity":null}],"total":1,"app_name":"my-app"}"#,
        )
        .create();

    let assert = floo()
        .args(["--json", "logs", "--requests", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success();

    let stdout = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
    let envelope: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout must be a single JSON envelope");
    assert_eq!(envelope["success"], serde_json::Value::Bool(true));
    let data = &envelope["data"];
    assert!(data.is_object(), "data must be the request-logs payload");
    assert_eq!(data["total"], serde_json::json!(1));
    assert_eq!(data["app_name"], serde_json::json!("my-app"));
    let requests = data["requests"].as_array().expect("requests array");
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["status_code"], serde_json::json!(401));
}

#[test]
fn test_logs_requests_passes_since_to_api() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    // The API mock only matches when the `since` query param is forwarded;
    // forgetting to thread it would 501 against this mock.
    let _m_req = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/requests").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("limit".into(), "100".into()),
            Matcher::UrlEncoded("since".into(), "5m".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"requests":[],"total":0,"app_name":"my-app"}"#)
        .create();

    floo()
        .args([
            "--json",
            "logs",
            "--requests",
            "--app",
            TEST_APP_NAME,
            "--since",
            "5m",
        ])
        .env("HOME", home.path())
        .assert()
        .success();
}

#[test]
fn test_logs_requests_pages_a_time_range_by_cursor() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_req = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/requests").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("since".into(), "2026-12-09T15:00:00Z".into()),
            Matcher::UrlEncoded("until".into(), "2026-12-09T20:00:00Z".into()),
            Matcher::UrlEncoded("cursor".into(), "page-1".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"requests":[],"total":0,"app_name":"my-app","next_cursor":"page-2"}"#)
        .create();

    let assert = floo()
        .args([
            "--json",
            "logs",
            "--requests",
            "--app",
            TEST_APP_NAME,
            "--since",
            "2026-12-09T15:00:00Z",
            "--until",
            "2026-12-09T20:00:00Z",
            "--cursor",
            "page-1",
        ])
        .env("HOME", home.path())
        .assert()
        .success();

    let stdout = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
    let envelope: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(envelope["data"]["next_cursor"], serde_json::json!("page-2"));
}

#[test]
fn test_logs_requests_refuses_flags_it_cannot_apply() {
    let home = TempDir::new().unwrap();
    for extra in [
        vec!["--search", "revision"],
        vec!["--severity", "ERROR"],
        vec!["--live", "--cursor", "page-1"],
    ] {
        let mut argv = vec!["--json", "logs", "--requests", "--app", TEST_APP_NAME];
        argv.extend(extra.iter());
        floo()
            .args(&argv)
            .env("HOME", home.path())
            .assert()
            .code(2)
            .stdout(predicate::str::contains("INVALID_ARGUMENTS"));
    }
}

#[test]
fn test_logs_until_requires_requests() {
    let home = TempDir::new().unwrap();
    floo()
        .args([
            "--json",
            "logs",
            "--app",
            TEST_APP_NAME,
            "--until",
            "2026-12-09T20:00:00Z",
        ])
        .env("HOME", home.path())
        .assert()
        .code(2)
        .stdout(predicate::str::contains(
            "--until applies only to --requests",
        ));
}

// ───────────────────────── Services ─────────────────────────

#[test]
fn test_services_list_json_returns_both_app_and_managed_services() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_services_single_env(&mut server, "dev");

    let _m_managed = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"managed_services":[{"id":"ms-1","app_id":"app-uuid-1234","type":"postgres","name":"default","status":"ready","env_var_keys":["DATABASE_URL"],"created_at":null,"updated_at":null}],"total":1}"#,
        )
        .create();

    let output = floo()
        .args(["--json", "services", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let json = parse_single_json_object(&output.stdout);
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["managed_services"][0]["type"], "postgres");
    let service = &json["data"]["app_services"][0];
    assert_eq!(service["name"], "web");
    assert_eq!(service["cpu"], "2");
    assert_eq!(service["memory"], "1Gi");
    assert_eq!(service["max_instances"], 10);
    assert_eq!(service["min_instances"], 1);
    assert_eq!(service["max_request_body_mb"], 32);
    assert_eq!(service["request_timeout_seconds"], 3600);
    assert_eq!(service["runtime_plan"]["env"], "dev");
    assert_eq!(service["runtime_plan"]["availability"], "warm");
    assert_eq!(service["runtime_plan"]["cpu_allocation"], "request_based");
}

#[test]
fn test_status_preview_json_returns_all_managed_resource_branches() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let postgres = preview_branch_json("default", "ready", true);
    let redis = preview_redis_branch_json("cache", "ready", false);
    let _preview = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/previews/feat-db-abcde").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(preview_detail_json(&format!("{postgres},{redis}")))
        .create();
    let _resources = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/previews/feat-db-abcde/resources").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"resources":[{postgres},{redis}],"total":2}}"#))
        .create();

    floo()
        .args([
            "--json",
            "status",
            "--preview",
            "feat-db-abcde",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("managed_resource_branches"))
        .stdout(predicate::str::contains(
            r#""resource_key":"postgres:default""#,
        ))
        .stdout(predicate::str::contains(r#""resource_key":"redis:cache""#))
        .stdout(predicate::str::contains(
            r#""database_id":"preview-redis-cache""#,
        ))
        .stdout(predicate::str::contains("postgresql://").not())
        .stdout(predicate::str::contains("password").not());
}

#[test]
fn test_previews_reset_dry_run_and_yes_use_generic_endpoint() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    floo()
        .args([
            "--json",
            "--dry-run",
            "previews",
            "reset",
            "feat-db-abcde",
            "--app",
            TEST_APP_NAME,
            "--resource",
            "redis:cache",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "preview_managed_resource_branch_reset",
        ))
        .stdout(predicate::str::contains(r#""resource_key":"redis:cache""#))
        .stdout(predicate::str::contains(r#""dev_prod_untouched":true"#));

    let _reset = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/previews/feat-db-abcde/resources/redis%3Acache/reset")
                .as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(preview_redis_branch_json("cache", "ready", true))
        .create();
    let _preview = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/previews/feat-db-abcde").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(preview_detail_json(&preview_redis_branch_json(
            "cache", "ready", true,
        )))
        .create();

    floo()
        .args([
            "--json",
            "previews",
            "reset",
            "feat-db-abcde",
            "--app",
            TEST_APP_NAME,
            "--resource",
            "redis:cache",
            "--yes",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""resource_key":"redis:cache""#))
        .stdout(predicate::str::contains(r#""scope":"preview""#))
        .stdout(predicate::str::contains(r#""dev_prod_untouched":true"#));
}

#[test]
fn test_status_preview_resolves_preview_url_identifier() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _preview = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/previews/feat-db-abcde").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(preview_detail_json(""))
        .create();

    floo()
        .args([
            "--json",
            "status",
            "--preview",
            "https://my-app-preview-feat-db-abcde.on.getfloo.com",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""env":"preview""#))
        .stdout(predicate::str::contains(
            r#""deploy_id":"deploy-preview-1""#,
        ))
        .stdout(predicate::str::contains(
            r#""url":"https://my-app-preview-feat-db-abcde.on.getfloo.com""#,
        ));
}

#[test]
fn test_previews_delete_uses_preview_teardown_endpoint() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _preview = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/previews/feat-db-abcde").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(preview_detail_json(""))
        .create();
    let _delete = server
        .mock(
            "DELETE",
            format!("/v1/apps/{TEST_APP_ID}/previews/feat-db-abcde").as_str(),
        )
        .with_status(204)
        .create();

    floo()
        .args([
            "--json",
            "previews",
            "delete",
            "feat-db-abcde",
            "--app",
            TEST_APP_NAME,
            "--yes",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""deleted":true"#))
        .stdout(predicate::str::contains(r#""scope":"preview""#))
        .stdout(predicate::str::contains(r#""dev_prod_untouched":true"#));
}

fn mock_preview_detail(server: &mut Server) -> Mock {
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/previews/feat-db-abcde").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(preview_detail_json(""))
        .create()
}

#[test]
fn test_logs_preview_reads_the_preview_deploy_runtime_logs() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _preview = mock_preview_detail(&mut server);
    let logs = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/logs").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("deployment".into(), "deploy-preview-1".into()),
            Matcher::UrlEncoded("env".into(), "preview".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"logs":[{"timestamp":"2026-06-24T10:02:00Z","severity":"INFO","message":"Preview booted","deployment_id":"deploy-preview-1","service_name":"web"}],"total":1,"app_name":"my-app"}"#,
        )
        .expect(2)
        .create();

    floo()
        .args([
            "--json",
            "logs",
            "--preview",
            "feat-db-abcde",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Preview booted"));

    // Named before `query`, the preview still selects its deploy.
    floo()
        .args([
            "--json",
            "logs",
            "--preview",
            "feat-db-abcde",
            "query",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Preview booted"));
    logs.assert();
}

#[test]
fn test_logs_build_preview_shows_the_preview_deploy_build_logs() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _preview = mock_preview_detail(&mut server);
    let deploy = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys/deploy-preview-1").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"deploy-preview-1","status":"live","build_logs":"Step 1/2: install\nStep 2/2: build","created_at":"2026-06-24T10:00:00Z"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "logs",
            "build",
            "--preview",
            "feat-db-abcde",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""deploy_id":"deploy-preview-1""#,
        ))
        .stdout(predicate::str::contains("Step 2/2: build"));
    deploy.assert();
}

#[test]
fn test_logs_build_keeps_a_preview_named_before_build() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _preview = mock_preview_detail(&mut server);
    let deploy = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys/deploy-preview-1").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"deploy-preview-1","status":"live","build_logs":"preview build","created_at":"2026-06-24T10:00:00Z"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "logs",
            "--preview",
            "feat-db-abcde",
            "build",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("preview build"));
    deploy.assert();

    floo()
        .args([
            "--json",
            "logs",
            "--preview",
            "feat-db-abcde",
            "build",
            "deploy-123",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .code(2)
        .stdout(predicate::str::contains("INVALID_ARGUMENTS"));
}

#[test]
fn test_logs_build_reads_the_named_deploy() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let deploy = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys/0b8d4a8e-1f7c-4c2e-9d55-3f0f6f1a2b3c").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"0b8d4a8e-1f7c-4c2e-9d55-3f0f6f1a2b3c","status":"failed","build_logs":"npm ERR! missing script: build","created_at":"2026-06-24T10:00:00Z"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "logs",
            "build",
            "0b8d4a8e-1f7c-4c2e-9d55-3f0f6f1a2b3c",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("missing script: build"));
    deploy.assert();
}

#[test]
fn test_services_list_partial_view_when_managed_services_fetch_fails() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_services_single_env(&mut server, "dev");

    // Managed services endpoint is broken. `list` must degrade gracefully:
    // app services render, managed_services is empty, a warning fires.
    let _m_managed = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(500)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"INTERNAL_ERROR","message":"boom"}}"#)
        .create();

    floo()
        .args(["--json", "services", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("web"))
        .stdout(predicate::str::contains(r#""managed_services":[]"#));
}

#[test]
fn test_services_list_human_shows_edge_host_not_cloud_run_origin() {
    // Regression: the URL column used to render `cloud_run_url`, telling users
    // to hit the Cloud Run origin directly and bypass the gateway. The column
    // is the edge hostname the server resolved; the origin is not in the table.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_services_single_env(&mut server, "dev");
    let _managed = mock_managed_services_empty(&mut server);

    floo()
        .args(["services", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("my-app-dev-web.on.getfloo.com"))
        .stderr(predicate::str::contains(".run.app").not());
}

#[test]
fn test_services_list_human_renders_em_dash_when_service_has_no_public_url() {
    // A worker has no public surface, so the server sends `url: null` while
    // still reporting the internal Cloud Run origin. The table must show an
    // em dash rather than falling back to the origin.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/services").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
            Matcher::UrlEncoded("env".into(), "dev".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"services":[{"id":"svc-worker-1","name":"worker","type":"worker","status":"live","ingress":"internal","url":null,"cloud_run_url":"https://floo-my-app-dev-worker-l3txcgkazq-uc.a.run.app","port":null}]}"#,
        )
        .create();
    let _managed = mock_managed_services_empty(&mut server);

    floo()
        .args(["services", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("worker"))
        .stderr(predicate::str::contains("\u{2014}"))
        .stderr(predicate::str::contains(".run.app").not());
}

#[test]
fn test_services_show_human_never_prints_a_cloud_run_origin() {
    // The API no longer sends one; an old response that still does stays hidden.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_services_single_env(&mut server, "dev");

    floo()
        .args(["services", "show", "web", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "URL:     https://my-app-dev-web.on.getfloo.com",
        ))
        .stderr(predicate::str::contains("run.app").not());
}

#[test]
fn test_services_list_empty_when_no_services_of_either_kind() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_app = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/services").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
            Matcher::UrlEncoded("env".into(), "dev".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"services":[]}"#)
        .create();

    let _m_managed = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"managed_services":[],"total":0}"#)
        .create();

    floo()
        .args(["--json", "services", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""app_services":[]"#))
        .stdout(predicate::str::contains(r#""managed_services":[]"#));
}

#[test]
fn test_edge_cache_lists_each_environment_rule() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _cache = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/edge/cache").as_str())
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"envs":[{"env":"dev","env_slug":"dev","rules":[{"path":"/papers/*","ttl":300,"stale_while_revalidate":3600}]},{"env":"prod","env_slug":"prod","rules":[]}]}"#,
        )
        .create();

    floo()
        .args(["edge", "cache", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("/papers/*"))
        .stderr(predicate::str::contains("3600"));
}

#[test]
fn test_edge_routes_list_json_uses_customer_safe_endpoint() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _routes = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/edge/routes").as_str(),
        )
        .match_query(Matcher::UrlEncoded("env".into(), "prod".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(edge_routes_json())
        .create();

    floo()
        .args([
            "--json",
            "edge",
            "routes",
            "list",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(
            r#""host":"my-app.on.getfloo.com""#,
        ))
        .stdout(predicate::str::contains(
            r#""source_of_truth":"gateway_routes""#,
        ))
        .stdout(predicate::str::contains(r#""required_scope":"app:read""#))
        .stdout(predicate::str::contains("raw-backend").not());
}

#[test]
fn test_edge_routes_list_human_renders_route_table() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _routes = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/edge/routes").as_str(),
        )
        .match_query(Matcher::Missing)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(edge_routes_json())
        .create();

    floo()
        .args(["edge", "routes", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("my-app.on.getfloo.com"))
        .stderr(predicate::str::contains("accounts + key:app:read"))
        .stderr(predicate::str::contains("web (web)"));
}

#[test]
fn test_services_show_user_managed() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_services_single_env(&mut server, "dev");

    let output = floo()
        .args(["--json", "services", "show", "web", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let json = parse_single_json_object(&output.stdout);
    assert_eq!(json["success"], true);
    let service = &json["data"];
    assert_eq!(service["name"], "web");
    assert_eq!(service["url"], "https://my-app-dev-web.on.getfloo.com");
    assert!(service.get("cloud_run_url").is_none());
    assert_eq!(service["cpu"], "2");
    assert_eq!(service["memory"], "1Gi");
    assert_eq!(service["max_instances"], 10);
    assert_eq!(service["min_instances"], 1);
    assert_eq!(service["max_request_body_mb"], 32);
    assert_eq!(service["request_timeout_seconds"], 3600);
}

#[test]
fn test_services_show_json_preserves_null_resource_fields() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/services").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
            Matcher::UrlEncoded("env".into(), "dev".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"services":[{"id":"svc-web-1","name":"web","type":"web","status":"live","ingress":"public","cloud_run_url":"https://web.floo.app","port":3000,"cpu":null,"memory":null,"max_instances":null,"min_instances":null,"max_request_body_mb":null}]}"#,
        )
        .create();

    let output = floo()
        .args(["--json", "services", "show", "web", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let json = parse_single_json_object(&output.stdout);
    let service = &json["data"];
    let fields = service.as_object().expect("service object");
    assert!(fields.contains_key("cpu"));
    assert!(fields.contains_key("memory"));
    assert!(fields.contains_key("max_instances"));
    assert!(fields.contains_key("min_instances"));
    assert!(fields.contains_key("max_request_body_mb"));
    assert!(service["cpu"].is_null());
    assert!(service["memory"].is_null());
    assert!(service["max_instances"].is_null());
    assert!(service["min_instances"].is_null());
    assert!(service["max_request_body_mb"].is_null());
}

#[test]
fn test_services_show_human_renders_configured_resources() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_services_single_env(&mut server, "dev");

    floo()
        .args(["services", "show", "web", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("Configured resources:"))
        .stderr(predicate::str::contains("CPU:              2"))
        .stderr(predicate::str::contains("Memory:           1Gi"))
        .stderr(predicate::str::contains("Min instances:    1"))
        .stderr(predicate::str::contains("Max instances:    10"))
        .stderr(predicate::str::contains("Max request body: 32 MiB"))
        .stderr(predicate::str::contains("Request timeout:  3600 s"))
        .stderr(predicate::str::contains("Effective runtime (dev):"))
        .stderr(predicate::str::contains(
            "Availability: warm (1–10 instances)",
        ))
        .stderr(predicate::str::contains(
            "CPU allocation: request based (http request scoped)",
        ));
}

// Each invocation starts a fresh CLI process: JSON_MODE and DRY_RUN both
// initialize to false, so these integration tests cannot leak output modes.
fn service_runtime_fixture() -> serde_json::Value {
    serde_json::json!({
        "id": "svc-web-1", "name": "web", "type": "web",
        "status": "live", "ingress": "public", "port": 3000,
        "runtime_plan": {
            "env": "dev", "service_type": "web", "availability": "on_demand",
            "declared": {
                "cpu": null, "memory": null, "min_instances": null,
                "max_instances": null, "instances": null
            },
            "effective": {
                "cpu": "1", "memory": "512Mi", "min_instances": 0,
                "max_instances": 3, "instances": null
            },
            "sources": {
                "cpu": "platform_default", "memory": "platform_default",
                "min_instances": "platform_default", "max_instances": "platform_default",
                "instances": null
            },
            "cpu_allocation": "request_based",
            "cpu_allocation_reason": "http_request_scoped", "warnings": []
        }
    })
}

fn mock_service_runtime(server: &mut Server, service: &serde_json::Value) -> Mock {
    server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/services").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
            Matcher::UrlEncoded("env".into(), "dev".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(serde_json::json!({"services": [service]}).to_string())
        .expect_at_least(1)
        .create()
}

fn run_services_runtime(home: &TempDir, command: &str, json: bool) -> std::process::Output {
    let mut cli = floo();
    cli.args(["services", command]);
    if command == "show" {
        cli.arg("web");
    }
    if json {
        cli.arg("--json");
    }
    let output = cli
        .args(["--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    output
}

#[test]
fn test_services_runtime_proxy_breakdown_and_json_passthrough() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _managed = mock_managed_services_empty(&mut server);
    let mut service = service_runtime_fixture();
    service["runtime_plan"]["instance_total"] =
        serde_json::json!({"cpu": "1.5", "memory": "768Mi"});
    service["runtime_plan"]["components"] = serde_json::json!([
        {"name": "app", "cpu": "1", "memory": "512Mi", "source": "platform_default"},
        {"name": "cloud-sql-proxy", "cpu": "0.5", "memory": "256Mi", "source": "managed_postgres"}
    ]);
    let services = mock_service_runtime(&mut server, &service);

    for command in ["list", "show"] {
        let human = run_services_runtime(&home, command, false);
        assert!(human.stdout.is_empty());
        let stderr = String::from_utf8(human.stderr).unwrap();
        assert!(
            stderr.contains(concat!(
                "    Instance total:   1.5 vCPU / 768Mi\n",
                "      + cloud-sql-proxy: 0.5 vCPU / 256Mi (managed postgres)\n"
            )),
            "{stderr}"
        );
        assert!(!stderr.contains("+ app:"), "{stderr}");
        if command == "show" {
            assert!(stderr.contains("CPU / memory: 1 / 512Mi\n    Instance total:"));
        } else {
            assert!(stderr.contains("Service web:\n    Instance total:"));
        }

        let output = run_services_runtime(&home, command, true);
        assert!(output.stderr.is_empty());
        let json = parse_single_json_object(&output.stdout);
        assert_eq!(json["success"], true);
        let returned = if command == "list" {
            &json["data"]["app_services"][0]
        } else {
            &json["data"]
        };
        assert_eq!(returned["runtime_plan"], service["runtime_plan"]);
    }
    services.assert();
}

#[test]
fn test_services_runtime_without_new_fields_preserves_human_output() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _managed = mock_managed_services_empty(&mut server);
    let mut service = service_runtime_fixture();
    let services = mock_service_runtime(&mut server, &service);

    let show = run_services_runtime(&home, "show", false);
    assert!(show.stdout.is_empty());
    assert_eq!(
        String::from_utf8(show.stderr).unwrap(),
        concat!(
            "Service web (my-app):\n",
            "  Type:    web\n  Status:  live\n  Ingress: public\n  URL:     —\n",
            "  Port:    3000\n  Configured resources:\n",
            "    CPU:              -\n    Memory:           -\n",
            "    Min instances:    -\n    Max instances:    -\n",
            "    Worker instances: -\n    Max request body: -\n    Request timeout:  -\n",
            "  Effective runtime (dev):\n",
            "    Availability: on demand (0–3 instances)\n",
            "    CPU / memory: 1 / 512Mi\n",
            "    CPU allocation: request based (http request scoped)\n"
        )
    );
    let list = run_services_runtime(&home, "list", false);
    assert!(list.stdout.is_empty());
    services.assert();
    services.remove();

    // A legacy runtime plan adds nothing to the existing list table.
    service.as_object_mut().unwrap().remove("runtime_plan");
    let services = mock_service_runtime(&mut server, &service);
    let baseline = run_services_runtime(&home, "list", false);
    assert_eq!(list.stderr, baseline.stderr);
    services.assert();
}

#[test]
fn test_services_runtime_equal_instance_total_preserves_human_output() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _managed = mock_managed_services_empty(&mut server);
    let mut service = service_runtime_fixture();
    let services = mock_service_runtime(&mut server, &service);
    let show = run_services_runtime(&home, "show", false);
    let list = run_services_runtime(&home, "list", false);
    services.assert();
    services.remove();

    service["runtime_plan"]["instance_total"] = serde_json::json!({"cpu": "1", "memory": "512Mi"});
    service["runtime_plan"]["components"] = serde_json::json!([
        {"name": "app", "cpu": "1", "memory": "512Mi", "source": "platform_default"}
    ]);
    let services = mock_service_runtime(&mut server, &service);
    for (command, baseline) in [("show", show), ("list", list)] {
        let output = run_services_runtime(&home, command, false);
        assert!(output.stdout.is_empty());
        assert_eq!(output.stderr, baseline.stderr);
    }
    services.assert();
}

#[test]
fn test_services_show_selects_prod_runtime_plan() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/services").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
            Matcher::UrlEncoded("env".into(), "prod".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"services":[{"id":"svc-web-1","name":"web","type":"web","status":"live","cloud_run_url":"https://web.floo.app","port":3000,"runtime_plan":{"env":"prod","service_type":"web","availability":"on_demand","declared":{"cpu":null,"memory":null,"min_instances":null,"max_instances":null,"instances":null},"effective":{"cpu":"1","memory":"512Mi","min_instances":0,"max_instances":3,"instances":null},"sources":{"cpu":"platform_default","memory":"platform_default","min_instances":"platform_default","max_instances":"platform_default","instances":null},"cpu_allocation":"request_based","cpu_allocation_reason":"http_request_scoped","warnings":[]}}]}"#)
        .create();

    let output = floo()
        .args([
            "--json",
            "services",
            "show",
            "web",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .output()
        .unwrap();

    assert!(output.status.success(), "{output:?}");
    let json = parse_single_json_object(&output.stdout);
    assert_eq!(json["data"]["runtime_plan"]["env"], "prod");
}

#[test]
fn test_services_show_routes_to_managed_service_by_type() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_app_services = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/services").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
            Matcher::UrlEncoded("env".into(), "dev".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"services":[]}"#)
        .create();

    let _m_list_managed = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"managed_services":[{"id":"ms-1","app_id":"1","type":"postgres","name":"default","status":"ready","env_var_keys":["DATABASE_URL"],"created_at":"2026-04-24T00:00:00Z","updated_at":"2026-04-24T00:00:00Z"}],"total":1}"#,
        )
        .create();

    let _m_get_managed = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-1").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"ms-1","app_id":"1","type":"postgres","name":"default","status":"ready","env_var_keys":["DATABASE_URL"],"credentials":{"DATABASE_URL":"postgresql://redacted"},"created_at":"2026-04-24T00:00:00Z","updated_at":"2026-04-24T00:00:00Z"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "services",
            "show",
            "postgres",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""type":"postgres""#))
        // Credentials must NEVER appear in CLI output — the CLI struct deliberately
        // skips the credentials field so plaintext secrets can't leak into logs.
        .stdout(predicate::str::contains("redacted").not());
}

#[test]
fn test_services_show_nothing_matches_lists_available() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_app_services = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/services").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
            Matcher::UrlEncoded("env".into(), "dev".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"services":[{"id":"svc-1","name":"web","type":"web","status":"ready","ingress":"public","cloud_run_url":"https://web.example","port":8080}]}"#)
        .create();

    let _m_list_managed = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"managed_services":[{"id":"ms-1","app_id":"1","type":"redis","name":"default","status":"ready","env_var_keys":["REDIS_URL"],"created_at":null,"updated_at":null}],"total":1}"#)
        .create();

    floo()
        .args(["--json", "services", "show", "nope", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("SERVICE_NOT_FOUND"))
        .stdout(predicate::str::contains("web"))
        .stdout(predicate::str::contains("redis"));
}

#[test]
fn test_services_show_app_not_found() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let _m_list = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"apps":[]}"#)
        .create();

    floo()
        .args(["--json", "services", "show", "db", "--app", "missing-app"])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("APP_NOT_FOUND"));
}

#[test]
fn test_storage_versions_json_lists_object_generations() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list_managed = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"managed_services":[{"id":"ms-storage-1","app_id":"app-uuid-1234","type":"storage","name":"default","status":"ready","env_var_keys":["STORAGE_BUCKET","STORAGE_URL"],"created_at":null,"updated_at":null}],"total":1}"#,
        )
        .create();

    let _m_versions = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-storage-1/storage/versions")
                .as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("object_path".into(), "uploads/report.json".into()),
            Matcher::UrlEncoded("env".into(), "dev".into()),
            Matcher::UrlEncoded("limit".into(), "75".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"bucket_name":"floo-app-bucket","object_path":"uploads/report.json","versions":[{"object_path":"uploads/report.json","generation":"1700000000000001","is_live":true,"size_bytes":256,"size_human":"256 B","updated_at":null,"created_at":null,"content_type":"application/json","etag":"abc"},{"object_path":"uploads/report.json","generation":"1700000000000000","is_live":false,"size_bytes":128,"size_human":"128 B","updated_at":null,"created_at":null,"content_type":"application/json","etag":"def"}],"total_returned":2,"truncated":false}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "storage",
            "versions",
            "uploads/report.json",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(
            r#""generation":"1700000000000001""#,
        ))
        .stdout(predicate::str::contains(r#""is_live":false"#));
}

#[test]
fn test_storage_restore_json_restores_generation() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list_managed = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"managed_services":[{"id":"ms-storage-1","app_id":"app-uuid-1234","type":"storage","name":"default","status":"ready","env_var_keys":["STORAGE_BUCKET","STORAGE_URL"],"created_at":null,"updated_at":null}],"total":1}"#,
        )
        .create();

    let _m_restore = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-storage-1/storage/restore")
                .as_str(),
        )
        .match_query(Matcher::UrlEncoded("env".into(), "prod".into()))
        .match_body(Matcher::JsonString(
            r#"{"object_path":"uploads/report.json","generation":"1700000000000000"}"#.into(),
        ))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"bucket_name":"floo-app-bucket-prod","object_path":"uploads/report.json","restored_generation":"1700000000000000","live_generation":"1700000000000002","size_bytes":128,"size_human":"128 B","content_type":"application/json"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "storage",
            "restore",
            "uploads/report.json",
            "--generation",
            "1700000000000000",
            "--env",
            "prod",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(
            r#""restored_generation":"1700000000000000""#,
        ))
        .stdout(predicate::str::contains(
            r#""live_generation":"1700000000000002""#,
        ));
}

fn mock_storage_service(server: &mut Server) -> Mock {
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"managed_services":[{"id":"ms-storage-1","app_id":"app-uuid-1234","type":"storage","name":"default","status":"ready","env_var_keys":[],"created_at":null,"updated_at":null}],"total":1}"#)
        .create()
}

#[test]
fn storage_ls_sends_env_prefix_and_limit_and_returns_objects_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _storage = mock_storage_service(&mut server);
    let objects = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-storage-1/objects").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("env".into(), "prod".into()),
            Matcher::UrlEncoded("prefix".into(), "assets/".into()),
            Matcher::UrlEncoded("limit".into(), "12".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"env":"prod","bucket_name":"bucket","prefix":"assets/","objects":[{"name":"assets/logo.png","size_bytes":123,"size_human":"123 B","updated_at":"2026-09-25T00:00:00Z","content_type":"image/png"}],"total_returned":1,"truncated":false}"#)
        .create();

    let result = floo()
        .args([
            "--json",
            "storage",
            "ls",
            "assets/",
            "--env",
            "prod",
            "--limit",
            "12",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(json["data"]["objects"][0]["name"], "assets/logo.png");
    assert_eq!(json["data"]["objects"][0]["size_bytes"], 123);
    assert_eq!(json["data"]["objects"][0]["size_human"], "123 B");
    assert_eq!(
        json["data"]["objects"][0]["updated_at"],
        "2026-09-25T00:00:00Z"
    );
    objects.assert();
}

#[test]
fn storage_usage_sends_env_and_returns_totals_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _storage = mock_storage_service(&mut server);
    let usage = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-storage-1/usage").as_str(),
        )
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"env":"dev","bucket_name":"bucket","object_count":2,"total_size_bytes":1234}"#,
        )
        .create();

    let result = floo()
        .args(["--json", "storage", "usage", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(json["data"]["total_size_bytes"], 1234);
    usage.assert();
}

#[test]
fn storage_rm_requires_confirmation_before_delete() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _storage = mock_storage_service(&mut server);
    let deletion = server
        .mock(
            "DELETE",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-storage-1/objects").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("env".into(), "prod".into()),
            Matcher::UrlEncoded("path".into(), "assets/my logo.png".into()),
        ]))
        .expect(1)
        .with_status(204)
        .create();

    floo()
        .args([
            "--json",
            "storage",
            "rm",
            "assets/my logo.png",
            "--env",
            "prod",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("CONFIRMATION_REQUIRED"));
    let result = floo()
        .args([
            "--json",
            "storage",
            "rm",
            "assets/my logo.png",
            "--env",
            "prod",
            "--app",
            TEST_APP_NAME,
            "--yes",
        ])
        .env("HOME", home.path())
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(json["data"]["path"], "assets/my logo.png");
    assert_eq!(json["data"]["restorable_days"], 30);
    deletion.assert();
}

#[test]
fn test_services_show_surfaces_api_errors() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_services = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/services").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
            Matcher::UrlEncoded("env".into(), "dev".into()),
        ]))
        .with_status(500)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"INTERNAL_ERROR","message":"Server error"}}"#)
        .create();

    floo()
        .args([
            "--json",
            "services",
            "show",
            "postgres",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("INTERNAL_ERROR"))
        .stdout(predicate::str::contains("APP_NOT_FOUND").not());
}

#[test]
fn test_deploys_prod_shows_the_release_each_deploy_shipped() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let deploys = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("include_build_logs".into(), "false".into()),
            Matcher::UrlEncoded("env".into(), "prod".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"deploys":[{"id":"deploy-prod-2","status":"live","env":"prod","created_at":"2024-01-02T00:00:00Z"},{"id":"deploy-prod-1","status":"superseded","env":"prod","created_at":"2024-01-01T00:00:00Z"}]}"#)
        .create();
    let releases = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/releases").as_str(),
        )
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"releases":[{"release_number":1,"tag":"v0.1.0","commit_sha":"abc1234","promoted_by":"user@example.com","created_at":"2024-01-01T00:00:00Z","deploy_id":"deploy-prod-1"}]}"#)
        .create();

    floo()
        .args(["--json", "deploys", "--env", "prod", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""tag":"v0.1.0""#))
        .stdout(predicate::str::contains(
            r#""promoted_by":"user@example.com""#,
        ));
    deploys.assert();
    releases.assert();
}

#[test]
fn test_deploys_reads_release_pages_until_an_older_prod_deploy_matches() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _deploys = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_query(Matcher::UrlEncoded(
            "include_build_logs".into(),
            "false".into(),
        ))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"deploys":[{"id":"deploy-prod-old","status":"superseded","env":"prod","created_at":"2024-01-01T00:00:00Z"}]}"#)
        .create();
    let newer: Vec<serde_json::Value> = (0..100)
        .map(|n| {
            serde_json::json!({
                "release_number": 200 - n,
                "tag": format!("v2.{n}.0"),
                "deploy_id": format!("deploy-prod-new-{n}"),
            })
        })
        .collect();
    let first = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/releases").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(serde_json::json!({ "releases": newer, "total": 101 }).to_string())
        .create();
    let second = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/releases").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "2".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"releases":[{"release_number":1,"tag":"v0.1.0","deploy_id":"deploy-prod-old"}],"total":101}"#)
        .create();

    floo()
        .args(["--json", "deploys", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""tag":"v0.1.0""#));
    first.assert();
    second.assert();
}

#[test]
fn test_deploys_without_a_prod_deploy_skips_releases() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _deploys = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_query(Matcher::UrlEncoded(
            "include_build_logs".into(),
            "false".into(),
        ))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"deploys":[{"id":"deploy-dev-1","status":"live","env":"dev","created_at":"2024-01-01T00:00:00Z"}]}"#)
        .create();
    let releases = server
        .mock(
            "GET",
            Matcher::Regex(format!("^/v1/apps/{TEST_APP_ID}/releases")),
        )
        .expect(0)
        .create();

    floo()
        .args(["--json", "deploys", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("deploy-dev-1"))
        .stdout(predicate::str::contains("release").not());
    releases.assert();
}

#[test]
fn test_deploy_list_from_config() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let project = TempDir::new().unwrap();
    write_service_config(&project, TEST_APP_NAME);

    let _m_deploys = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys").as_str(),
        )
        .match_query(Matcher::UrlEncoded(
            "include_build_logs".into(),
            "false".into(),
        ))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"deploys":[{"id":"deploy-123","status":"live","runtime":"nodejs","created_at":"2024-01-01T00:00:00Z"}]}"#)
        .create();

    floo()
        .args(["--json", "deploys"])
        .current_dir(project.path())
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("deploy-123"));
}

#[test]
fn test_status_wait_follows_coalesced_descendant_and_emits_structured_lineage() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _status = mock_status_after_wait(&mut server);
    let requested = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let effective = "cccccccccccccccccccccccccccccccccccccccc";
    let _deploys = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("include_build_logs".into(), "false".into()),
            Matcher::UrlEncoded("limit".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{
                "deploys":[{{
                    "id":"deploy-effective",
                    "status":"live",
                    "commit_sha":"{effective}",
                    "coalesced_commits":[{{
                        "requested_commit_sha":"{requested}",
                        "source_repo_full_name":"myorg/myrepo",
                        "github_ref":"refs/heads/main",
                        "created_at":"2026-07-30T12:00:00Z",
                        "resolved_at":"2026-07-30T12:01:00Z"
                    }}]
                }}],
                "has_more":false
            }}"#
        ))
        .create();

    floo()
        .args([
            "--json",
            "status",
            "--wait",
            "--app",
            TEST_APP_NAME,
            "--commit",
            "bbbbbbbb",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""commit_coalesced":{"#))
        .stdout(predicate::str::contains(r#""lineage_status":"superseded""#))
        .stdout(predicate::str::contains(format!(
            r#""requested_commit":"{requested}""#
        )))
        .stdout(predicate::str::contains(format!(
            r#""effective_commit":"{effective}""#
        )))
        .stdout(predicate::str::contains(
            r#""effective_deploy_id":"deploy-effective""#,
        ))
        .stdout(predicate::str::contains(r#""status":"live""#));
}

#[test]
fn test_status_wait_follows_the_dev_deploy_not_prod_or_a_preview() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _status = mock_status_after_wait(&mut server);
    let sha = "dddddddddddddddddddddddddddddddddddddddd";
    let deploys = format!(
        r#"{{
            "deploys":[
                {{"id":"deploy-prod","status":"failed","env":"prod","commit_sha":"{sha}"}},
                {{"id":"deploy-preview","status":"failed","env":"dev","preview_slug":"feat-x","commit_sha":"{sha}"}},
                {{"id":"deploy-dev","status":"live","env":"dev","commit_sha":"{sha}"}}
            ],
            "has_more":false
        }}"#
    );
    let _deploys = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_query(Matcher::Any)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(deploys)
        .create();

    for args in [
        vec![
            "--json",
            "status",
            "--wait",
            "--app",
            TEST_APP_NAME,
            "--commit",
            "dddddddd",
        ],
        vec!["--json", "status", "--wait", "--app", TEST_APP_NAME],
    ] {
        floo()
            .args(&args)
            .env("HOME", home.path())
            .assert()
            .success()
            .stdout(predicate::str::contains("deploy-dev"))
            .stdout(predicate::str::contains("deploy-prod").not())
            .stdout(predicate::str::contains("deploy-preview").not());
    }
}

#[test]
fn test_status_wait_pages_past_prod_deploys_to_the_newest_dev_deploy() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _status = mock_status_after_wait(&mut server);
    let deploys_path = format!("/v1/apps/{TEST_APP_ID}/deploys");
    let _second_page = server
        .mock("GET", deploys_path.as_str())
        .match_query(Matcher::UrlEncoded("cursor".into(), "page-2".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"deploys":[{"id":"deploy-dev","status":"live","env":"dev"}],"has_more":false}"#,
        )
        .create();
    let _first_page = server
        .mock("GET", deploys_path.as_str())
        .match_query(Matcher::Regex("^include_build_logs=false&limit=100$".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"deploys":[{"id":"deploy-prod","status":"failed","env":"prod"}],"has_more":true,"next_cursor":"page-2"}"#)
        .create();

    floo()
        .args(["--json", "status", "--wait", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("deploy-dev"))
        .stdout(predicate::str::contains("deploy-prod").not());
}

#[test]
fn test_status_wait_prefers_exact_commit_on_later_page_over_coalesced_match() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _status = mock_status_after_wait(&mut server);
    let requested = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let _first_page = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("include_build_logs".into(), "false".into()),
            Matcher::UrlEncoded("limit".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{
                "deploys":[{{
                    "id":"deploy-coalesced",
                    "status":"live",
                    "commit_sha":"cccccccccccccccccccccccccccccccccccccccc",
                    "coalesced_commits":[{{
                        "requested_commit_sha":"{requested}",
                        "source_repo_full_name":"myorg/myrepo",
                        "github_ref":"refs/heads/main",
                        "created_at":"2026-07-30T12:00:00Z"
                    }}]
                }}],
                "has_more":true,
                "next_cursor":"cursor-2"
            }}"#
        ))
        .create();
    let _second_page = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("include_build_logs".into(), "false".into()),
            Matcher::UrlEncoded("limit".into(), "100".into()),
            Matcher::UrlEncoded("cursor".into(), "cursor-2".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{
                "deploys":[{{
                    "id":"deploy-exact",
                    "status":"live",
                    "commit_sha":"{requested}"
                }}],
                "has_more":false
            }}"#
        ))
        .create();

    floo()
        .args([
            "--json",
            "status",
            "--wait",
            "--app",
            TEST_APP_NAME,
            "--commit",
            "bbbbbbbb",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""id":"deploy-exact""#))
        .stdout(predicate::str::contains("commit_coalesced").not());
}

#[test]
fn test_status_wait_coalesced_failed_descendant_keeps_failure_exit() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _status = mock_status_after_wait(&mut server);
    let _deploys = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("include_build_logs".into(), "false".into()),
            Matcher::UrlEncoded("limit".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
                "deploys":[{
                    "id":"deploy-failed",
                    "status":"failed",
                    "commit_sha":"cccccccccccccccccccccccccccccccccccccccc",
                    "coalesced_commits":[{
                        "requested_commit_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                        "source_repo_full_name":"myorg/myrepo",
                        "github_ref":"refs/heads/main",
                        "created_at":"2026-07-30T12:00:00Z"
                    }]
                }],
                "has_more":false
            }"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "status",
            "--wait",
            "--app",
            TEST_APP_NAME,
            "--commit",
            "bbbbbbbb",
        ])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""commit_coalesced":{"#))
        .stdout(predicate::str::contains(r#""status":"failed""#));
}

#[test]
fn test_status_wait_coalesced_superseded_descendant_is_non_failure_terminal() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _status = mock_status_after_wait(&mut server);
    let _deploys = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("include_build_logs".into(), "false".into()),
            Matcher::UrlEncoded("limit".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
                "deploys":[{
                    "id":"deploy-superseded",
                    "status":"superseded",
                    "commit_sha":"cccccccccccccccccccccccccccccccccccccccc",
                    "coalesced_commits":[{
                        "requested_commit_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                        "source_repo_full_name":"myorg/myrepo",
                        "github_ref":"refs/heads/main",
                        "created_at":"2026-07-30T12:00:00Z"
                    }]
                }],
                "has_more":false
            }"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "status",
            "--wait",
            "--app",
            TEST_APP_NAME,
            "--commit",
            "bbbbbbbb",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""commit_coalesced":{"#))
        .stdout(predicate::str::contains(r#""status":"superseded""#));
}

// ───────────────────────── Deploy ─────────────────────────

#[test]
fn test_deploy_existing_app_by_name_json() {
    let mut server = Server::new();
    let home = setup_config(&server);

    // Create a temp project with package.json for detection + service config
    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("package.json"),
        r#"{"name":"test-project","version":"1.0.0"}"#,
    )
    .unwrap();
    write_service_config(&project, TEST_APP_NAME);

    let _m_list = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"apps":[{app}]}}"#, app = app_json()))
        .create();

    // `floo redeploy --app X` (without --rebuild) goes through
    // deploy_restart → POST /v1/apps/{id}/restart, NOT the old /deploys
    // endpoint. The rebuild path (--rebuild flag) is what POSTs to
    // /deploys via create_deploy.
    let _m_restart = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/restart").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"id":"deploy-001","status":"live","url":"https://{TEST_APP_NAME}.floo.app","build_logs":""}}"#
        ))
        .create();

    floo()
        .args([
            "--json",
            "deploy",
            "--restart",
            project.path().to_str().unwrap(),
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""id":"app-uuid-1234""#))
        .stdout(predicate::str::contains(r#""deploy""#));
}

#[test]
fn test_redeploy_rebuild_requests_server_resolved_github_head() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let rebuild = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_body(Matcher::Json(serde_json::json!({"env": "dev", "rebuild": true})))
        .with_status(201)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"deploy-rebuilt","status":"live","commit_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","url":"https://my-app.floo.app"}"#,
        )
        .create();

    floo()
        .args(["--json", "deploy", "--rebuild", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""id":"deploy-rebuilt""#))
        .stdout(predicate::str::contains(
            r#""commit_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb""#,
        ));

    rebuild.assert();
}

#[test]
fn test_redeploy_rebuild_requires_runtime_with_service_selectors() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let rebuild = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_body(Matcher::Json(serde_json::json!({"env": "dev", "services": ["web"], "skip_migrations": true, "rebuild": true})))
        .with_body(r#"{"id":"deploy-rebuilt","status":"live"}"#)
        .create();
    floo()
        .args(["--json", "deploy", "--rebuild", "--app", TEST_APP_NAME])
        .args(["--service", "web", "--skip-migrations"])
        .env("HOME", home.path())
        .assert()
        .success();
    rebuild.assert();
}

#[test]
fn test_redeploy_restart_json_preserves_typed_contract_recovery() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let command = format!("floo redeploy --app {TEST_APP_NAME} --rebuild");
    let _restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .with_status(400)
        .with_header("content-type", "application/json")
        .with_body(
            serde_json::json!({
                "detail": {
                    "code": "DEPLOY_CRON_CONTRACT_UNAVAILABLE",
                    "message": format!(
                        "Source deploy predates immutable cron snapshots. Run `{command}`."
                    ),
                    "recovery_action": "rebuild_current_github_head",
                    "recovery_command": command,
                    "recovery_app_id": TEST_APP_ID,
                    "recovery_source": "github_default_branch_head",
                    "blocked_source_deploy_id": "deploy-legacy",
                    "blocked_source_commit_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                }
            })
            .to_string(),
        )
        .create();

    floo()
        .args(["--json", "deploy", "--restart", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            r#""code":"DEPLOY_CRON_CONTRACT_UNAVAILABLE""#,
        ))
        .stdout(predicate::str::contains(
            r#""recovery_action":"rebuild_current_github_head""#,
        ))
        .stdout(predicate::str::contains(format!(
            r#""recovery_command":"{command}""#
        )))
        .stdout(predicate::str::contains(format!(
            r#""suggestion":"{command}""#
        )))
        .stdout(predicate::str::contains(
            r#""recovery_source":"github_default_branch_head""#,
        ));
}

#[test]
fn test_redeploy_restart_human_prints_invalid_contract_rebuild_command() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let command = format!("floo redeploy --app {TEST_APP_NAME} --rebuild");
    let _restart = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/restart").as_str())
        .with_status(400)
        .with_header("content-type", "application/json")
        .with_body(
            serde_json::json!({
                "detail": {
                    "code": "DEPLOY_CRON_CONTRACT_INVALID",
                    "message": "The source deploy has an invalid immutable cron snapshot.",
                    "recovery_action": "rebuild_current_github_head",
                    "recovery_command": command,
                    "recovery_app_id": TEST_APP_ID,
                    "recovery_source": "github_default_branch_head"
                }
            })
            .to_string(),
        )
        .create();

    floo()
        .args(["deploy", "--restart", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "The source deploy has an invalid immutable cron snapshot.",
        ))
        .stderr(predicate::str::contains(command));
}

// ───────── Deploy not-found keyed on HTTP 404 status (#152 follow-up) ─────────
//
// #157 hardened resolve_app_or_exit / logs / releases / github / the deploy()
// --app restart path onto FlooApiError::is_not_found(), but the config-resolved
// create path (deploy.rs ~544) still read the drift-prone `code ==
// "APP_NOT_FOUND"` string. These tests pin not-found detection to the 404
// status: when resolve_app hits GET /v1/apps/{id} (UUID identifiers) the
// server's own 404 + code flow through unchanged, so a code-string gate misses
// a 404 carrying any other code. Keyed on status, the path fires regardless.

// Guards the live `--app` resolution path (deploy.rs ~300, migrated by #157):
// `floo redeploy --app <missing>` must surface the friendly app-not-found error +
// suggestion even when the server's 404 carries a non-APP_NOT_FOUND code. The
// `--app` early-return block handles every Some(app) case, so this is the only
// reachable `--app` not-found path (the unreachable AppSource::Flag branch in
// Path 3 was removed in this change).
#[test]
fn test_deploy_app_flag_not_found_keyed_on_status() {
    let mut server = Server::new();
    let home = setup_config(&server);
    // A UUID --app routes resolve_app to GET /v1/apps/{id}, so the server code
    // (here NOT_FOUND, not APP_NOT_FOUND) reaches the gate verbatim.
    let missing = "11111111-1111-1111-1111-111111111111";

    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("package.json"),
        r#"{"name":"test-project","version":"1.0.0"}"#,
    )
    .unwrap();
    write_service_config(&project, TEST_APP_NAME);

    let _m_get = server
        .mock("GET", format!("/v1/apps/{missing}").as_str())
        .with_status(404)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"NOT_FOUND","message":"Not found"}}"#)
        .create();

    floo()
        .args([
            "--json",
            "deploy",
            "--restart",
            project.path().to_str().unwrap(),
            "--app",
            missing,
        ])
        .env("HOME", home.path())
        .assert()
        .failure()
        // The friendly app-not-found error + suggestion only fire on the
        // is_not_found() branch; the old string gate fell through to the raw
        // NOT_FOUND error with no suggestion.
        .stdout(predicate::str::contains("APP_NOT_FOUND"))
        .stdout(predicate::str::contains(
            "Check the app name, or run floo deploy first",
        ));
}

#[test]
fn test_deploy_failed_json_includes_logs_and_suggestion() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("package.json"),
        r#"{"name":"test-project","version":"1.0.0"}"#,
    )
    .unwrap();
    write_service_config(&project, TEST_APP_NAME);

    let _m_list = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"apps":[{app}]}}"#, app = app_json()))
        .create();

    // Same /restart routing as test_deploy_existing_app_by_name_json —
    // `floo redeploy --app X` (without --rebuild) calls deploy_restart,
    // which on status=="failed" emits RESTART_FAILED (not DEPLOY_FAILED)
    // via output::error_with_data. The data payload contains
    // {app, deploy}, and deploy carries through the build_logs field
    // from the API response — so the existing build_logs assertion
    // still works because the whole deploy object gets serialized.
    let _m_restart = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/restart").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"deploy-001","status":"failed","url":"https://my-app.floo.app","build_logs":"build failed: npm ci exited 1"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "deploy",
            "--restart",
            project.path().to_str().unwrap(),
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""code":"RESTART_FAILED""#))
        .stdout(predicate::str::contains(
            r#""suggestion":"Run `floo logs` for details.""#,
        ))
        .stdout(predicate::str::contains(
            r#""build_logs":"build failed: npm ci exited 1""#,
        ));
}

// ───────────────────────── App Not Found ─────────────────────────

#[test]
fn test_apps_show_uuid_preserves_owning_org_hint() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let app_id = "11111111-1111-1111-1111-111111111111";
    let message = "This app is in your other organization 'Other Org'. Switch in the dashboard, or run `floo orgs switch other-org`.";
    let owning_org = serde_json::json!({
        "id": "other-org-id",
        "slug": "other-org",
        "name": "Other Org",
    });
    let lookup = server
        .mock("GET", format!("/v1/apps/{app_id}").as_str())
        .with_status(404)
        .with_header("content-type", "application/json")
        .with_body(
            serde_json::json!({
                "detail": {
                    "code": "APP_NOT_FOUND",
                    "message": message,
                    "owning_org": owning_org,
                }
            })
            .to_string(),
        )
        .expect(2)
        .create();
    let list = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::Any)
        .expect(0)
        .create();
    let org = server.mock("GET", "/v1/orgs/me").expect(0).create();

    for json_mode in [false, true] {
        let mut command = floo();
        if json_mode {
            command.arg("--json");
        }
        let result = command
            .args(["apps", "show", app_id])
            .env("HOME", home.path())
            .env("NO_COLOR", "1")
            .env_remove("FORCE_COLOR")
            .assert()
            .failure();
        if json_mode {
            let output: serde_json::Value =
                serde_json::from_slice(&result.get_output().stdout).unwrap();
            assert_eq!(output["success"], false);
            assert_eq!(output["error"]["code"], "APP_NOT_FOUND");
            assert_eq!(output["error"]["message"], message);
            assert_eq!(output["error"]["owning_org"], owning_org);
        } else {
            result
                .stdout(predicate::str::is_empty())
                .stderr(predicate::str::contains(format!("Error: {message}\n")));
        }
    }
    lookup.assert();
    list.assert();
    org.assert();
}

#[test]
fn test_apps_show_server_not_found_errors_skip_org_enrichment() {
    for (identifier, path, message) in [
        (
            "11111111-1111-1111-1111-111111111111",
            "/v1/apps/11111111-1111-1111-1111-111111111111",
            "App not found.",
        ),
        (
            TEST_APP_NAME,
            "/v1/apps",
            "App list unavailable in this organization; contact your administrator.",
        ),
    ] {
        let mut server = Server::new();
        let home = setup_config(&server);
        let lookup = server
            .mock("GET", path)
            .match_query(Matcher::Any)
            .with_status(404)
            .with_header("content-type", "application/json")
            .with_body(
                serde_json::json!({
                    "detail": {"code": "APP_NOT_FOUND", "message": message}
                })
                .to_string(),
            )
            .create();
        let org = server.mock("GET", "/v1/orgs/me").expect(0).create();

        let result = floo()
            .args(["--json", "apps", "show", identifier])
            .env("HOME", home.path())
            .assert()
            .failure();
        let output: serde_json::Value =
            serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(output["error"]["code"], "APP_NOT_FOUND");
        assert_eq!(output["error"]["message"], message);
        lookup.assert();
        org.assert();
    }
}

#[test]
fn test_apps_show_name_miss_names_searched_org() {
    let mut server = Server::new();
    let home = setup_config(&server);
    // Pin both requests to the selected org, which may differ from the user's
    // default org. A miss must describe the same scope as the app list.
    std::fs::write(
        home.path().join(".floo-local/config.json"),
        serde_json::json!({
            "api_key": "floo_test123",
            "api_url": server.url(),
            "default_org": TEST_ORG_ID,
        })
        .to_string(),
    )
    .unwrap();
    let org = server
        .mock("GET", "/v1/orgs/me")
        .match_header("X-Floo-Org-Id", TEST_ORG_ID)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(org_json())
        .expect(4)
        .create();
    let message = "App 'nonexistent' not found in org 'test-org'. Run 'floo orgs list' to see your organizations, or 'floo orgs switch <slug>' to search another org.";

    for apps in [
        r#"{"apps":[]}"#.to_string(),
        format!(r#"{{"apps":[{}]}}"#, app_json()),
    ] {
        let list = server
            .mock("GET", "/v1/apps")
            .match_query(Matcher::AllOf(vec![
                Matcher::UrlEncoded("page".into(), "1".into()),
                Matcher::UrlEncoded("per_page".into(), "100".into()),
            ]))
            .match_header("X-Floo-Org-Id", TEST_ORG_ID)
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(apps)
            .expect(2)
            .create();
        for json_mode in [false, true] {
            let mut command = floo();
            if json_mode {
                command.arg("--json");
            }
            let result = command
                .args(["apps", "show", "nonexistent"])
                .env("HOME", home.path())
                .env("NO_COLOR", "1")
                .env_remove("FORCE_COLOR")
                .assert()
                .failure();
            if json_mode {
                let output: serde_json::Value =
                    serde_json::from_slice(&result.get_output().stdout).unwrap();
                assert_eq!(output["error"]["code"], "APP_NOT_FOUND");
                assert_eq!(output["error"]["message"], message);
            } else {
                result
                    .stdout(predicate::str::is_empty())
                    .stderr(predicate::str::contains(format!("Error: {message}\n")));
            }
        }
        list.assert();
    }
    org.assert();
}

#[test]
fn test_app_not_found_json() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let org = server
        .mock("GET", "/v1/orgs/me")
        .with_status(503)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"API_ERROR","message":"Org lookup unavailable"}}"#)
        .create();

    let _m_list = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"apps":[]}"#)
        .create();

    floo()
        .args(["--json", "apps", "show", "nonexistent"])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("APP_NOT_FOUND"))
        .stdout(predicate::str::contains(
            "App 'nonexistent' not found in the current org.",
        ))
        .stdout(predicate::str::contains("floo orgs list"))
        .stdout(predicate::str::contains("floo orgs switch"));
    org.assert();
}

#[test]
fn test_apps_show_uuid_surfaces_get_app_api_error() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let app_id = "11111111-1111-1111-1111-111111111111";

    let _m_get = server
        .mock("GET", format!("/v1/apps/{app_id}").as_str())
        .with_status(500)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"INTERNAL_ERROR","message":"Server error"}}"#)
        .create();

    floo()
        .args(["--json", "apps", "show", app_id])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("INTERNAL_ERROR"))
        .stdout(predicate::str::contains("APP_NOT_FOUND").not());
}

#[test]
fn test_apps_show_name_surfaces_list_apps_api_error() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let _m_list = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(500)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"INTERNAL_ERROR","message":"Server error"}}"#)
        .create();

    floo()
        .args(["--json", "apps", "show", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("INTERNAL_ERROR"))
        .stdout(predicate::str::contains("APP_NOT_FOUND").not());
}

// ───────────────────────── Deploy SSE streaming ─────────────────────────

#[test]
fn test_deploy_with_sse_streaming() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("package.json"),
        r#"{"name":"test-project","version":"1.0.0"}"#,
    )
    .unwrap();
    write_app_and_service_config(&project, TEST_APP_NAME);

    // resolve_app: name lookup returns empty, so app gets created
    let _m_list = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"apps":[{app}]}}"#, app = app_json()))
        .create();

    // Deploy returns pending (Phase 2 — not terminal)
    let _m_deploy = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"id":"deploy-001","status":"pending","url":null,"build_logs":""}"#)
        .create();

    // SSE stream endpoint
    let sse_body = concat!(
        "event: status\ndata: {\"status\": \"building\"}\n\n",
        "event: log\ndata: {\"text\": \"Building image...\\nPushing to registry...\"}\n\n",
        "event: status\ndata: {\"status\": \"deploying\"}\n\n",
        "event: done\ndata: {\"status\": \"live\", \"url\": \"https://test-stream.floo.app\"}\n\n",
    );

    let _m_stream = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys/deploy-001/logs/stream").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "text/event-stream")
        .with_body(sse_body)
        .create();

    // Final deploy state fetched after stream ends
    let _m_get_deploy = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys/deploy-001").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body({
            let mut deploy: serde_json::Value = serde_json::from_str(r#"{"id":"deploy-001","status":"live","url":"https://test-stream.floo.app","build_logs":"Building image...\nPushing to registry..."}"#).unwrap();
            deploy["diagnostics"] = diagnostic_fixture();
            deploy.to_string()
        })
        .create();

    floo()
        .args(["deploy", "--rebuild", project.path().to_str().unwrap()])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("Building"))
        .stderr(predicate::str::contains(RENDERED_DIAGNOSTICS))
        .stderr(predicate::str::contains("https://test-stream.floo.app"));
}

#[test]
fn test_deploy_sse_fallback_to_polling() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("package.json"),
        r#"{"name":"test-project","version":"1.0.0"}"#,
    )
    .unwrap();
    write_app_and_service_config(&project, TEST_APP_NAME);

    // resolve_app: name lookup returns empty, so app gets created
    let _m_list = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"apps":[{app}]}}"#, app = app_json()))
        .create();

    // Deploy returns pending (Phase 2)
    let _m_deploy = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"id":"deploy-002","status":"pending","url":null,"build_logs":""}"#)
        .create();

    // SSE endpoint returns 404 — forces fallback to polling
    let _m_stream = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys/deploy-002/logs/stream").as_str(),
        )
        .with_status(404)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"NOT_FOUND","message":"Not found"}}"#)
        .create();

    // Polling endpoint returns live immediately
    let _m_get_deploy = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys/deploy-002").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body({
            let mut deploy: serde_json::Value = serde_json::from_str(r#"{"id":"deploy-002","status":"live","url":"https://test-fallback.floo.app","build_logs":"done"}"#).unwrap();
            deploy["diagnostics"] = diagnostic_fixture();
            deploy.to_string()
        })
        .create();

    floo()
        .args(["deploy", "--rebuild", project.path().to_str().unwrap()])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains(RENDERED_DIAGNOSTICS))
        .stderr(predicate::str::contains("https://test-fallback.floo.app"));
}

#[test]
fn test_deploy_json_mode_uses_polling() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("package.json"),
        r#"{"name":"test-project","version":"1.0.0"}"#,
    )
    .unwrap();
    write_app_and_service_config(&project, TEST_APP_NAME);

    // resolve_app returns 404, then creates app
    let _m_list = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(r#"{{"apps":[{app}]}}"#, app = app_json()))
        .create();

    // Deploy returns pending
    let _m_deploy = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"id":"deploy-003","status":"pending","url":null,"build_logs":""}"#)
        .create();

    // SSE stream endpoint for JSON mode
    let sse_body = concat!(
        "event: status\ndata: {\"status\": \"building\"}\n\n",
        "event: done\ndata: {\"status\": \"live\", \"url\": \"https://test-poll.floo.app\"}\n\n",
    );

    let _m_stream = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys/deploy-003/logs/stream").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "text/event-stream")
        .with_body(sse_body)
        .create();

    // Final deploy state fetched after stream ends
    let _m_get_deploy = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/deploys/deploy-003").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"deploy-003","status":"live","url":"https://test-poll.floo.app","build_logs":"done"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "deploy",
            "--rebuild",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("https://test-poll.floo.app"));
}

// ───────────────────────── Update ─────────────────────────

#[test]
#[cfg(unix)]
#[allow(deprecated)]
fn test_version_human_reports_up_to_date_after_successful_check() {
    if update_asset_name().is_none() {
        return;
    }

    let mut server = Server::new();
    let [release_mock, _tag_page] =
        support::mock_latest_release(&mut server, "/releases", "v0.0.0-dev", 1);

    let home = TempDir::new().unwrap();
    let install_dir = TempDir::new().unwrap();
    let install_path = install_dir.path().join("floo");
    let skill_dir = home.path().join("skills").join("floo");
    std::fs::create_dir_all(&skill_dir).unwrap();
    let skill_path = skill_dir.join("SKILL.md");
    std::fs::write(&skill_path, include_str!("../plugin/skills/floo/SKILL.md")).unwrap();
    let config_dir = home.path().join(".floo");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        serde_json::json!({"skill_paths": [skill_path]}).to_string(),
    )
    .unwrap();

    let (_master, slave) = support::stdout_terminal();
    let mut command = std::process::Command::new(assert_cmd::cargo::cargo_bin("floo"));
    command
        .arg("version")
        .env("HOME", home.path())
        .env_remove("FLOO_CONFIG_DIR")
        .env_remove("FLOO_NO_UPDATE_CHECK")
        .env(
            "FLOO_UPDATE_RELEASES_BASE",
            format!("{}/releases", server.url()),
        )
        .env("FLOO_UPDATE_TARGET_PATH", install_path.as_os_str())
        .stdout(std::process::Stdio::from(slave));
    let result = command.output().unwrap();
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(result.status.success(), "{stderr}");
    assert!(stderr.contains("Checking for floo updates..."), "{stderr}");
    assert!(stderr.contains("floo 0.0.0-dev is up to date."), "{stderr}");
    assert!(!stderr.contains("Refreshed agent skill"), "{stderr}");
    assert!(!stderr.contains("Updated floo from"), "{stderr}");

    release_mock.assert();
}

#[test]
fn test_update_json_release_lookup_failure() {
    let mut server = Server::new();
    let _m_release = server
        .mock("HEAD", "/releases/latest")
        .with_status(404)
        .create();

    let install_dir = TempDir::new().unwrap();
    let install_path = install_dir.path().join("floo");

    floo()
        .args(["--json", "update"])
        .env(
            "FLOO_UPDATE_RELEASES_BASE",
            format!("{}/releases", server.url()),
        )
        .env("FLOO_UPDATE_TARGET_PATH", install_path.as_os_str())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            r#""code":"RELEASE_LOOKUP_FAILED""#,
        ));
}

#[test]
fn test_update_human_and_json_success() {
    let Some(asset_name) = update_asset_name() else {
        return;
    };

    let binary_bytes = b"#!/usr/bin/env bash\necho floo v0.2.0\n";
    let checksum = sha256_hex(binary_bytes);

    let mut server = Server::new();
    let _m_release = support::mock_latest_release(&mut server, "/releases", "v0.2.0", 2);

    let _m_binary = server
        .mock(
            "GET",
            format!("/releases/download/v0.2.0/{asset_name}").as_str(),
        )
        .with_status(200)
        .with_body(binary_bytes.as_slice())
        .create();

    let _m_checksum = server
        .mock(
            "GET",
            format!("/releases/download/v0.2.0/{asset_name}.sha256").as_str(),
        )
        .with_status(200)
        .with_body(format!("{checksum}  {asset_name}"))
        .create();

    let signature = update_success_signature();
    let _m_signature = server
        .mock(
            "GET",
            format!("/releases/download/v0.2.0/{asset_name}.sig").as_str(),
        )
        .with_status(200)
        .with_body(signature.as_slice())
        .create();

    let install_dir = TempDir::new().unwrap();
    let install_path = install_dir.path().join("floo");

    floo()
        .args(["--json", "update"])
        .env(
            "FLOO_UPDATE_RELEASES_BASE",
            format!("{}/releases", server.url()),
        )
        .env("FLOO_UPDATE_TARGET_PATH", install_path.as_os_str())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""version":"v0.2.0""#));

    floo()
        .args(["update"])
        .env(
            "FLOO_UPDATE_RELEASES_BASE",
            format!("{}/releases", server.url()),
        )
        .env("FLOO_UPDATE_TARGET_PATH", install_path.as_os_str())
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Checking for floo updates (latest)...",
        ))
        .stderr(predicate::str::contains("Updated floo to v0.2.0."))
        .stderr(predicate::str::contains(concat!("Fl", "oo")).not());

    assert_eq!(
        std::fs::read(install_path).unwrap(),
        binary_bytes.as_slice()
    );
}

#[test]
fn test_preflight_declares_enabled_modern_and_legacy_services_without_lock() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let planner = server.mock("POST", format!("/v1/apps/{TEST_APP_ID}/preflight").as_str())
        .match_body(Matcher::PartialJson(serde_json::json!({
            "managed_services": [
                {"type": "postgres", "name": "db", "engine": "hybrid"},
                {"type": "postgres", "name": "default", "tier": "basic"},
                {"type": "redis", "name": "cache", "tier": "basic"},
                {"type": "redis", "name": "queue"}
            ],
            "services": [
                {"name": "web", "env_managed": ["redis:cache", "redis:queue"]}
            ]
        })))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"managed_services":{"to_provision":[{"type":"redis","name":"cache","tier":"basic","risk":{"tier":1,"destructive":false,"data_loss":false}}],"to_retry":[],"to_deprovision":[],"to_retain":[],"to_orphan":[],"in_flight_deprovisioning":[]},"summary":{"action_count":1,"destructive_count":0},"destructive":false,"data_loss":false}"#)
        .create();
    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        format!(
            r#"[app]
name = "{TEST_APP_NAME}"
[postgres]
tier = "basic"
[managed.db]
type = "postgres"
engine = "hybrid"
[managed.cache]
type = "redis"
tier = "basic"
[managed.queue]
type = "redis"
enabled = true
[managed.unused]
type = "storage"
enabled = false
[services.web]
path = "."
type = "web"
port = 3000
ingress = "public"
[services.web.env]
managed = ["redis:cache", "redis:queue"]
"#
        ),
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""handle":"redis:cache""#))
        .stdout(predicate::str::contains(r#""handle":"redis:queue""#))
        .stdout(predicate::str::contains(r#""mode":"explicit""#))
        .stdout(predicate::str::contains("unused").not());
    planner.assert();
}

fn preflight_with_plan(plan: &serde_json::Value, flags: &[&str]) -> std::process::Output {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_preflight = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/preflight").as_str())
        .match_body(Matcher::PartialJson(serde_json::json!({
            "env": "prod",
            "managed_services": [],
            "services": [{
                "name": "web",
                "type": "web",
                "env_managed": [],
                "min_instances": null
            }]
        })))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(plan.to_string())
        .create();

    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        format!("[app]\nname = \"{TEST_APP_NAME}\"\n"),
    )
    .unwrap();
    std::fs::write(
        project.path().join("floo.service.toml"),
        format!(
            r#"[app]
name = "{TEST_APP_NAME}"

[service]
name = "web"
type = "web"
port = 3000
ingress = "public"
[env]
managed = []
"#
        ),
    )
    .unwrap();

    let output = floo()
        .args(flags)
        .args([
            "deploy",
            "--preflight",
            project.path().to_str().unwrap(),
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .output()
        .unwrap();
    _m_preflight.assert();
    output
}

#[test]
fn test_preflight_json_preserves_complete_server_plan() {
    let plan: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/preflight_plan.json")).unwrap();
    let output = preflight_with_plan(&plan, &["--json"]);
    assert!(output.status.success(), "{:?}", output);
    let payload: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(payload["data"]["valid"], true);
    assert_eq!(payload["data"]["plan"], plan);
}

#[test]
fn test_preflight_human_renders_every_bin_deadline_and_exact_removal_command() {
    let plan = serde_json::from_str(include_str!("fixtures/preflight_plan.json")).unwrap();
    let output = preflight_with_plan(&plan, &[]);
    assert!(output.status.success(), "{:?}", output);
    assert!(output.stdout.is_empty());
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(text.contains("Will provision on next deploy:\n    storage/assets"));
    assert!(text.contains("Will retry on next deploy:\n    redis/cache"));
    assert!(text.contains("Will retain:\n    postgres/primary"));
    assert!(text.contains("Orphaned (deploy will NOT remove):\n    postgres/default"));
    assert!(text.contains("Proposed deprovisions:\n    redis/retired_cache"));
    assert!(text.contains("Deprovisioning in flight:\n    storage/old_assets"));
    assert!(text.contains("risk: tier 3, destructive=true, data_loss=true"));
    assert!(text.contains("data impact: Postgres schema app_xyz and role floo_app_xyz"));
    assert!(text.contains("floo services remove postgres --app my-app --name default"));
    assert!(text.contains("floo services remove redis --app my-app --name retired_cache"));
    assert!(text.contains("Scheduled deprovisions (pending teardown deadlines):\n    redis/retired_cache\n      dev: 2026-09-14T12:34:56.123456Z\n      prod: 2026-09-20T08:00:00+00:00\n    postgres/dev_only\n      dev: 2026-09-15T01:00:00Z\n    storage/prod_only\n      prod: 2026-09-21T02:00:00Z"));
    assert!(text.contains("Server-resolved runtime plan:"));
    assert!(text.contains("web (prod): warm, 1-3 instances [platform default]"));
}

#[test]
fn test_preflight_omitted_bins_do_not_invent_actions_or_deadlines() {
    let output = preflight_with_plan(&serde_json::json!({}), &[]);
    assert!(output.status.success(), "{:?}", output);
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(!text.contains("Will provision"));
    assert!(!text.contains("Will retry"));
    assert!(!text.contains("Will retain"));
    assert!(!text.contains("Orphaned ("));
    assert!(!text.contains("Proposed deprovisions"));
    assert!(!text.contains("Deprovisioning in flight"));
    assert!(!text.contains("Scheduled deprovisions"));
}

#[test]
fn test_preflight_missing_risk_rejects_incomplete_server_plan() {
    let output = preflight_with_plan(
        &serde_json::json!({
            "managed_services": {"to_deprovision": [{"type": "redis", "name": "cache"}]}
        }),
        &["--json"],
    );
    assert!(!output.status.success());
    let payload: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(payload["success"], false);
    assert!(payload["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Failed to parse response"));
}

#[test]
fn test_preflight_without_credentials_validates_locally() {
    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"some-app\"\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join("floo.service.toml"),
        r#"[app]
name = "some-app"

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
        .env("HOME", "/tmp/floo-test-nonexistent-preflight")
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""valid":true"#))
        .stdout(predicate::str::contains(r#""plan":null"#));
}

#[test]
fn test_services_add_to_another_app_writes_nothing_local() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_create = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(201)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
                "id":"ms-new",
                "app_id":"app-uuid-1234",
                "type":"postgres",
                "name":"default",
                "status":"ready",
                "env_var_keys":["DATABASE_URL"],
                "credentials":{"DATABASE_URL":"postgresql://redacted"},
                "created_at":"2026-04-24T00:00:00Z",
                "updated_at":"2026-04-24T00:00:00Z"
            }"#,
        )
        .create();

    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = \"another-app\"\n",
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "services",
            "add",
            "postgres",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .current_dir(project.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""type":"postgres""#))
        // Credentials must never leak into stdout even though the API returned them.
        .stdout(predicate::str::contains("redacted").not());

    assert_eq!(std::fs::read_dir(project.path()).unwrap().count(), 1);
    assert_eq!(
        std::fs::read_to_string(project.path().join("floo.app.toml")).unwrap(),
        "[app]\nname = \"another-app\"\n"
    );
    _m_create.assert();
}

#[test]
fn test_services_remove_refuses_without_confirmation_flag_in_json_mode() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"managed_services":[{"id":"ms-1","app_id":"app-uuid-1234","type":"postgres","name":"default","status":"ready","env_var_keys":["DATABASE_URL"],"created_at":null,"updated_at":null}],"total":1}"#,
        )
        .create();

    // No mock for DELETE — the command must refuse before reaching that endpoint.
    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        format!("[app]\nname = \"{TEST_APP_NAME}\"\n"),
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "services",
            "remove",
            "postgres",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .current_dir(project.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("CONFIRMATION_REQUIRED"))
        .stdout(predicate::str::contains("yes-i-know-this-destroys-data"));
}

#[test]
fn test_services_remove_with_explicit_flag_destroys_without_local_writes() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"managed_services":[{"id":"ms-1","app_id":"app-uuid-1234","type":"postgres","name":"default","status":"ready","env_var_keys":["DATABASE_URL"],"created_at":null,"updated_at":null}],"total":1}"#,
        )
        .create();

    let _m_delete = server
        .mock(
            "DELETE",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-1").as_str(),
        )
        .with_status(204)
        .create();

    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        format!("[app]\nname = \"{TEST_APP_NAME}\"\n"),
    )
    .unwrap();
    floo()
        .args([
            "--json",
            "services",
            "remove",
            "postgres",
            "--app",
            TEST_APP_NAME,
            "--yes-i-know-this-destroys-data",
        ])
        .env("HOME", home.path())
        .current_dir(project.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""destructive":true"#))
        .stdout(predicate::str::contains(r#""data_loss":true"#))
        .stdout(predicate::str::contains(r#""tier":3"#));

    assert_eq!(std::fs::read_dir(project.path()).unwrap().count(), 1);
    _m_delete.assert();
}

#[test]
fn test_services_remove_not_found_surfaces_clear_error() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);

    let _m_list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"managed_services":[],"total":0}"#)
        .create();

    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        format!("[app]\nname = \"{TEST_APP_NAME}\"\n"),
    )
    .unwrap();

    floo()
        .args([
            "--json",
            "services",
            "remove",
            "postgres",
            "--app",
            TEST_APP_NAME,
            "--yes-i-know-this-destroys-data",
        ])
        .env("HOME", home.path())
        .current_dir(project.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("MANAGED_SERVICE_NOT_FOUND"));
}

fn services_remove_command(home: &TempDir, project: &TempDir) -> Command {
    let mut command = floo();
    command
        .args([
            "services",
            "remove",
            "postgres",
            "--name",
            "primary",
            "--app",
            TEST_APP_NAME,
            "--yes-i-know-this-destroys-data",
        ])
        .env("HOME", home.path())
        .current_dir(project.path());
    command
}

fn mock_remove_primary(server: &mut Server, status: usize, body: &str) -> (Mock, Mock) {
    let list = mock_managed_lookup(
        server,
        200,
        r#"{"managed_services":[{"id":"ms-primary","app_id":"app-uuid-1234","type":"postgres","name":"primary","status":"ready"}],"total":1}"#,
    );
    let delete = server
        .mock(
            "DELETE",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-primary").as_str(),
        )
        .with_status(status)
        .with_header("content-type", "application/json")
        .with_body(body)
        .create();
    (list, delete)
}

#[test]
fn test_services_remove_still_declared_preserves_server_refusal_in_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let message = "Remove [managed.primary] from floo.app.toml and deploy. LIVE deploys in dev, prod still declare it.";
    let (list, delete) = mock_remove_primary(
        &mut server,
        409,
        &serde_json::json!({
            "detail": {"code": "MANAGED_SERVICE_STILL_DECLARED", "message": message}
        })
        .to_string(),
    );
    let project = TempDir::new().unwrap();
    let manifest = project.path().join("floo.app.toml");
    let content = "[app]\nname = 'my-app'\n\n[managed.primary]\ntype = 'postgres'\n";
    std::fs::write(&manifest, content).unwrap();

    let result = services_remove_command(&home, &project)
        .arg("--json")
        .assert()
        .failure();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(json["error"]["code"], "MANAGED_SERVICE_STILL_DECLARED");
    assert_eq!(json["error"]["message"], message);
    assert_eq!(
        json["error"]["suggestion"],
        format!(
            "Remove [managed.primary] at {}:4, then deploy without the block.",
            manifest.canonicalize().unwrap().display()
        )
    );
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), content);
    list.assert();
    delete.assert();
}

#[test]
fn test_services_remove_still_declared_preserves_server_refusal_without_manifest() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let message = "Remove [managed.primary] from floo.app.toml and deploy. LIVE deploys in prod still declare it.";
    let (list, delete) = mock_remove_primary(
        &mut server,
        409,
        &serde_json::json!({
            "detail": {"code": "MANAGED_SERVICE_STILL_DECLARED", "message": message}
        })
        .to_string(),
    );
    let project = TempDir::new().unwrap();
    std::fs::create_dir(project.path().join(".git")).unwrap();

    services_remove_command(&home, &project)
        .assert()
        .failure()
        .stderr(predicate::str::contains(format!("Error: {message}")))
        .stderr(predicate::str::contains("Destroyed managed").not());
    list.assert();
    delete.assert();
}

#[test]
fn test_services_remove_success_warns_at_quoted_block_line_in_json_without_editing() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let (list, delete) = mock_remove_primary(&mut server, 204, "");
    let project = TempDir::new().unwrap();
    let manifest = project.path().join("floo.app.toml");
    let content = "# [managed.primary] is a comment\n[app]\nname = 'my-app'\n\n[ managed . 'primary' ]\ntype = 'postgres'\n";
    std::fs::write(&manifest, content).unwrap();
    let nested = project.path().join("nested");
    std::fs::create_dir(&nested).unwrap();

    let result = services_remove_command(&home, &project)
        .arg("--json")
        .current_dir(nested)
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["warning"], format!(
        "[managed.primary] at {}:5 is still declared. The next push will re-provision it unless the block is removed.", manifest.canonicalize().unwrap().display()
    ));
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), content);
    list.assert();
    delete.assert();
}

#[test]
fn test_services_remove_success_warns_on_stderr_with_manifest_block() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let (list, delete) = mock_remove_primary(&mut server, 204, "");
    let project = TempDir::new().unwrap();
    let manifest = project.path().join("floo.app.toml");
    std::fs::write(
        &manifest,
        "[app]\nname = 'my-app'\n[managed.primary]\ntype = 'postgres'\n",
    )
    .unwrap();

    services_remove_command(&home, &project)
        .assert()
        .success()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains(format!(
            "[managed.primary] at {}:3",
            manifest.canonicalize().unwrap().display()
        )))
        .stderr(predicate::str::contains(
            "The next push will re-provision it unless the block is removed.",
        ));
    list.assert();
    delete.assert();
}

#[test]
fn test_services_remove_success_warns_at_legacy_redis_header() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let list = mock_managed_lookup(
        &mut server,
        200,
        r#"{"managed_services":[{"id":"ms-redis","app_id":"app-uuid-1234","type":"redis","name":"default","status":"ready"}],"total":1}"#,
    );
    let delete = server
        .mock(
            "DELETE",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-redis").as_str(),
        )
        .with_status(204)
        .create();
    let project = TempDir::new().unwrap();
    let manifest = project.path().join("floo.app.toml");
    let content = "# [redis] is a comment\n[app]\nname = 'my-app'\n\n[ 'redis' ]\n[managed.default]\ntype = 'postgres'\n";
    std::fs::write(&manifest, content).unwrap();

    let result = floo()
        .args([
            "services",
            "remove",
            "redis",
            "--app",
            TEST_APP_NAME,
            "--yes-i-know-this-destroys-data",
            "--json",
        ])
        .env("HOME", home.path())
        .current_dir(project.path())
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(json["data"]["warning"], format!(
        "[redis] at {}:5 is still declared. The next push will re-provision it unless the block is removed.",
        manifest.canonicalize().unwrap().display()
    ));
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), content);
    list.assert();
    delete.assert();
}

#[test]
fn test_services_remove_success_warns_from_delegated_service_directory() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let (list, delete) = mock_remove_primary(&mut server, 204, "");
    let project = TempDir::new().unwrap();
    std::fs::create_dir(project.path().join(".git")).unwrap();
    let manifest = project.path().join("floo.app.toml");
    let content = "[app]\nname = 'my-app'\n[managed.primary]\ntype = 'postgres'\n[services.web]\ntype = 'web'\npath = 'web'\n";
    std::fs::write(&manifest, content).unwrap();
    let service = project.path().join("web");
    std::fs::create_dir(&service).unwrap();
    std::fs::write(service.join("floo.service.toml"),
        "[app]\nname = 'my-app'\n[service]\nname = 'web'\ntype = 'web'\nport = 3000\ningress = 'public'\n").unwrap();

    let result = services_remove_command(&home, &project)
        .current_dir(service)
        .arg("--json")
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(json["data"]["warning"], format!(
        "[managed.primary] at {}:3 is still declared. The next push will re-provision it unless the block is removed.",
        manifest.canonicalize().unwrap().display()
    ));
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), content);
    list.assert();
    delete.assert();
}

#[test]
fn test_services_remove_refusal_suggests_root_block_from_delegated_service_directory() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let message = "LIVE deploy still declares [managed.primary].";
    let (list, delete) = mock_remove_primary(
        &mut server,
        409,
        &serde_json::json!({"detail": {
            "code": "MANAGED_SERVICE_STILL_DECLARED", "message": message
        }})
        .to_string(),
    );
    let project = TempDir::new().unwrap();
    std::fs::create_dir(project.path().join(".git")).unwrap();
    let manifest = project.path().join("floo.app.toml");
    std::fs::write(&manifest,
        "[app]\nname = 'my-app'\n[managed.primary]\ntype = 'postgres'\n[services.web]\ntype = 'web'\npath = 'web'\n").unwrap();
    let service = project.path().join("web");
    std::fs::create_dir(&service).unwrap();
    std::fs::write(service.join("floo.service.toml"),
        "[app]\nname = 'my-app'\n[service]\nname = 'web'\ntype = 'web'\nport = 3000\ningress = 'public'\n").unwrap();

    let result = services_remove_command(&home, &project)
        .current_dir(service)
        .arg("--json")
        .assert()
        .failure();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(json["error"]["code"], "MANAGED_SERVICE_STILL_DECLARED");
    assert_eq!(json["error"]["message"], message);
    assert_eq!(
        json["error"]["suggestion"],
        format!(
            "Remove [managed.primary] at {}:3, then deploy without the block.",
            manifest.canonicalize().unwrap().display()
        )
    );
    list.assert();
    delete.assert();
}

#[test]
fn test_services_remove_does_not_find_app_manifest_beyond_service_git_boundary() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let (list, delete) = mock_remove_primary(&mut server, 204, "");
    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = 'my-app'\n[managed.primary]\ntype = 'postgres'\n",
    )
    .unwrap();
    let service = project.path().join("web");
    std::fs::create_dir(&service).unwrap();
    std::fs::write(service.join(".git"), "gitdir: ../.git/modules/web\n").unwrap();
    std::fs::write(service.join("floo.service.toml"),
        "[app]\nname = 'my-app'\n[service]\nname = 'web'\ntype = 'web'\nport = 3000\ningress = 'public'\n").unwrap();

    let result = services_remove_command(&home, &project)
        .current_dir(service)
        .arg("--json")
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert!(json["data"].get("warning").is_none());
    list.assert();
    delete.assert();
}

#[test]
fn test_services_remove_success_does_not_warn_for_disabled_declaration() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let (list, delete) = mock_remove_primary(&mut server, 204, "");
    let project = TempDir::new().unwrap();
    let manifest = project.path().join("floo.app.toml");
    let content = "[app]\nname = 'my-app'\n[managed.primary]\ntype = 'postgres'\nenabled = false\n";
    std::fs::write(&manifest, content).unwrap();

    let result = services_remove_command(&home, &project)
        .arg("--json")
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert!(json["data"].get("warning").is_none());
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), content);
    list.assert();
    delete.assert();
}

#[test]
fn test_services_remove_success_does_not_point_at_another_apps_manifest() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let (list, delete) = mock_remove_primary(&mut server, 204, "");
    let project = TempDir::new().unwrap();
    std::fs::write(
        project.path().join("floo.app.toml"),
        "[app]\nname = 'another-app'\n[managed.primary]\ntype = 'postgres'\n",
    )
    .unwrap();

    let result = services_remove_command(&home, &project)
        .arg("--json")
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert!(json["data"].get("warning").is_none());
    list.assert();
    delete.assert();
}

#[test]
fn test_services_remove_success_reports_manifest_inspection_failure() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let (list, delete) = mock_remove_primary(&mut server, 204, "");
    let project = TempDir::new().unwrap();
    std::fs::write(project.path().join("floo.app.toml"), "[managed.primary").unwrap();

    let result = services_remove_command(&home, &project)
        .arg("--json")
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(json["success"], true);
    assert!(json["data"]["warning"].as_str().unwrap().starts_with(
        "Service destroyed, but could not inspect the local manifest: Invalid floo.app.toml:"
    ));
    list.assert();
    delete.assert();
}

#[cfg(unix)]
#[test]
fn test_services_remove_confirmation_explains_existing_containers_keep_env_values() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let list = mock_managed_lookup(
        &mut server,
        200,
        r#"{"managed_services":[{"id":"ms-primary","app_id":"app-uuid-1234","type":"postgres","name":"primary","status":"ready","env_var_keys":["DATABASE_URL"]}],"total":1}"#,
    );
    let project = TempDir::new().unwrap();
    let (mut master, slave) = support::stdout_terminal();
    std::io::Write::write_all(&mut master, b"cancel\n").unwrap();
    let result = std::process::Command::new(assert_cmd::cargo::cargo_bin!("floo-local"))
        .args([
            "services",
            "remove",
            "postgres",
            "--name",
            "primary",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .current_dir(project.path())
        .stdin(slave)
        .output()
        .unwrap();

    assert!(!result.status.success());
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(stderr.contains("env vars removed from stored configuration: DATABASE_URL."));
    assert!(stderr.contains("Already-deployed containers keep their values until redeployed."));
    assert!(stderr.contains("nothing was destroyed."));
    list.assert();
}

fn services_add_command(home: &TempDir) -> Command {
    let mut command = floo();
    command
        .args(["services", "add", "postgres", "--app", TEST_APP_NAME])
        .env("HOME", home.path());
    command
}

fn mock_services_add_conflict(server: &mut Server, code: &str) -> Mock {
    server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(409)
        .with_header("content-type", "application/json")
        .with_body(
            serde_json::json!({"detail":{"code":code,"message":"Service conflict"}}).to_string(),
        )
        .create()
}

fn mock_managed_lookup(server: &mut Server, status: usize, body: &str) -> Mock {
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(status)
        .with_header("content-type", "application/json")
        .with_body(body)
        .create()
}

#[test]
fn test_services_add_conflict_reports_existing_identity_in_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let create = mock_services_add_conflict(&mut server, "MANAGED_SERVICE_ALREADY_EXISTS");
    let lookup = mock_managed_lookup(
        &mut server,
        200,
        r#"{"managed_services":[
        {"id":"wrong-type","app_id":"app-uuid-1234","type":"redis","name":"default","status":"ready"},
        {"id":"wrong-name","app_id":"app-uuid-1234","type":"postgres","name":"analytics","status":"ready"},
        {"id":"existing-pg","app_id":"app-uuid-1234","type":"postgres","name":"default","status":"ready","credentials":{"password":"must-not-leak"}}
    ],"total":3}"#,
    );
    let result = services_add_command(&home).arg("--json").assert().success();
    let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["already_provisioned"], true);
    assert_eq!(json["data"]["id"], "existing-pg");
    result.stdout(predicate::str::contains("must-not-leak").not());
    create.assert();
    lookup.assert();
}

#[test]
fn test_services_add_conflict_without_existing_row_fails() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let create = mock_services_add_conflict(&mut server, "MANAGED_SERVICE_ALREADY_EXISTS");
    let lookup = mock_managed_services_empty(&mut server);
    services_add_command(&home)
        .arg("--json")
        .assert()
        .failure()
        .stdout(predicate::str::contains("Service conflict"));
    create.assert();
    lookup.assert();
}

#[test]
fn test_services_add_conflict_lookup_failure_is_reported() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let create = mock_services_add_conflict(&mut server, "MANAGED_SERVICE_ALREADY_EXISTS");
    let lookup = mock_managed_lookup(
        &mut server,
        403,
        r#"{"detail":{"code":"FORBIDDEN","message":"Cannot read managed services"}}"#,
    );
    services_add_command(&home)
        .arg("--json")
        .assert()
        .failure()
        .stdout(predicate::str::contains("Cannot read managed services"));
    create.assert();
    lookup.assert();
}

#[test]
fn test_services_add_unrelated_conflict_still_fails() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let create = mock_services_add_conflict(&mut server, "OTHER_CONFLICT");
    services_add_command(&home)
        .arg("--json")
        .assert()
        .failure()
        .stdout(predicate::str::contains("Service conflict"));
    create.assert();
}

#[test]
fn test_services_migrate_is_rejected_by_clap() {
    floo()
        .args(["services", "migrate"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("unrecognized subcommand"));
}

// ───────────────────────── Database ─────────────────────────

/// Mock POST /v1/apps/{id}/db/query with a given response body.
fn mock_db_query(server: &mut Server, body: &str) -> Mock {
    server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/db/query").as_str())
        .match_body(Matcher::PartialJson(serde_json::json!({"env": "dev"})))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(body)
        .create()
}

#[test]
fn test_db_query_human_renders_array_rows() {
    // Regression guard for #153: the API returns rows as an array of arrays
    // with column names carried separately in `columns`. The human renderer
    // must align each row to `columns` and display the real rows — not print
    // "0 rows" for a non-empty result.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _query = mock_db_query(
        &mut server,
        r#"{"columns":["id","email"],"rows":[[1,"alice@example.com"],[2,"bob@example.com"]]}"#,
    );

    floo()
        .args([
            "db",
            "query",
            "SELECT id, email FROM users",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        // Header row aligned to `columns`.
        .stderr(predicate::str::contains("id"))
        .stderr(predicate::str::contains("email"))
        // Actual row values render.
        .stderr(predicate::str::contains("alice@example.com"))
        .stderr(predicate::str::contains("bob@example.com"))
        // Non-empty count — never the bogus "0 rows".
        .stderr(predicate::str::contains("2 rows"))
        .stderr(predicate::str::contains("0 rows").not());
}

#[test]
fn test_db_query_human_single_row_singular_count() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _query = mock_db_query(&mut server, r#"{"columns":["count"],"rows":[[42]]}"#);

    floo()
        .args([
            "db",
            "query",
            "SELECT COUNT(*) AS count FROM orders",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("count"))
        .stderr(predicate::str::contains("42"))
        .stderr(predicate::str::contains("1 row"))
        .stderr(predicate::str::contains("1 rows").not());
}

#[test]
fn test_db_query_human_genuine_zero_rows() {
    // A genuinely empty result set must still report "0 rows".
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _query = mock_db_query(&mut server, r#"{"columns":["id","email"],"rows":[]}"#);

    floo()
        .args([
            "db",
            "query",
            "SELECT id, email FROM users WHERE 1=0",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("0 rows"));
}

#[test]
fn test_db_query_json_passthrough_exposes_contract() {
    // The invariant: --json exposes exactly the API's {columns, rows} contract,
    // which the human renderer above consumes identically. Lock the shape so a
    // future renderer change can't silently diverge the two output modes.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _query = mock_db_query(
        &mut server,
        r#"{"columns":["id","email"],"rows":[[1,"alice@example.com"]]}"#,
    );

    floo()
        .args([
            "--json",
            "db",
            "query",
            "SELECT id, email FROM users",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""columns":["id","email"]"#))
        .stdout(predicate::str::contains("alice@example.com"));
}

const NOTIF_PREFS_DEFAULTS: &str = r#"{"preferences":[{"category":"deploy_success","label":"Deploy succeeded","description":"When a deploy finishes successfully.","enabled":false,"is_default":true},{"category":"billing","label":"Spend cap warnings","description":"When your org approaches its spend cap.","enabled":true,"is_default":true}]}"#;

#[test]
fn test_notifications_list_json() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let _m = server
        .mock("GET", "/v1/notification-preferences")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(NOTIF_PREFS_DEFAULTS)
        .create();

    floo()
        .args(["--json", "notifications", "list"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains("deploy_success"))
        .stdout(predicate::str::contains(r#""enabled":false"#));
}

#[test]
fn test_notifications_list_human_shows_category_and_label() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let _m = server
        .mock("GET", "/v1/notification-preferences")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(NOTIF_PREFS_DEFAULTS)
        .create();

    floo()
        .args(["notifications", "list"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("deploy_success"))
        .stderr(predicate::str::contains("Deploy succeeded"));
}

#[test]
fn test_notifications_set_json() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let _m = server
        .mock("PATCH", "/v1/notification-preferences")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"preferences":[{"category":"deploy_success","label":"Deploy succeeded","description":"d","enabled":true,"is_default":false}]}"#,
        )
        .create();

    floo()
        .args(["--json", "notifications", "set", "deploy_success", "on"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""enabled":true"#));
}

// ───────────────────────── Doctor (#1156) ─────────────────────────

/// Mock GET /v1/apps/{id}/doctor/accounts with a caller-supplied body so each
/// test controls the drift list and (optional) drift_detected field.
fn mock_doctor_accounts(server: &mut Server, body: &str) -> Mock {
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/doctor/accounts").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(body)
        .create()
}

fn doctor_body(drift_detected_field: &str, drift_items: &str) -> String {
    format!(
        r#"{{"app_id":"{TEST_APP_ID}","app_name":"{TEST_APP_NAME}","requested":{{"access_mode":"accounts","access_policy":"invite"}},"serving":[],"latest_deploy":null{drift_detected_field},"drift":[{drift_items}]}}"#
    )
}

const DRIFT_ITEM: &str =
    r#"{"kind":"access_mode_drift","summary":"gateway serves public","likely_fix":null}"#;

#[test]
fn test_doctor_accounts_json_no_drift_exits_zero() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _doctor = mock_doctor_accounts(&mut server, &doctor_body(r#","drift_detected":false"#, ""));

    floo()
        .args(["--json", "doctor", "accounts", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success() // exit 0 ⇔ drift_detected:false
        .stdout(predicate::str::contains(r#""drift_detected":false"#));
}

#[test]
fn test_doctor_accounts_json_drift_exits_one_and_body_agrees() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _doctor = mock_doctor_accounts(
        &mut server,
        &doctor_body(r#","drift_detected":true"#, DRIFT_ITEM),
    );

    // Exit code (1) and the body verdict (drift_detected:true) agree — the
    // core #1156 contract: an agent branching on either reaches the same answer.
    floo()
        .args(["--json", "doctor", "accounts", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .code(1)
        .stdout(predicate::str::contains(r#""drift_detected":true"#))
        .stdout(predicate::str::contains("access_mode_drift"));
}

#[test]
fn test_doctor_accounts_json_old_api_no_field_derives_from_drift_list() {
    // An API predating drift_detected omits the field; the CLI derives the
    // verdict from the drift list and still emits a definitive bool + exit 1.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _doctor = mock_doctor_accounts(&mut server, &doctor_body("", DRIFT_ITEM));

    floo()
        .args(["--json", "doctor", "accounts", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .code(1)
        .stdout(predicate::str::contains(r#""drift_detected":true"#));
}

fn mock_doctor_managed_services(server: &mut Server, body: &str) -> Mock {
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/doctor/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(body)
        .create()
}

#[test]
fn test_doctor_managed_services_json_healthy_exits_zero() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _doctor = mock_doctor_managed_services(
        &mut server,
        &format!(
            r#"{{"app_id":"{TEST_APP_ID}","app_name":"{TEST_APP_NAME}","checked_envs":2,"degraded_detected":false,"issues":[]}}"#
        ),
    );

    floo()
        .args([
            "--json",
            "doctor",
            "managed-services",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""degraded_detected":false"#));
}

#[test]
fn test_doctor_managed_services_json_issue_exits_one_and_redacts_credentials() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _doctor = mock_doctor_managed_services(
        &mut server,
        &format!(
            r#"{{"app_id":"{TEST_APP_ID}","app_name":"{TEST_APP_NAME}","checked_envs":2,"degraded_detected":false,"issues":[{{"resource_id":"redis-1","resource_kind":"managed_service","type":"redis","name":"default","env":"prod","status":"throttled","reason":"throttle_daily_limit","observed_at":"2026-07-24T17:00:00Z","remediation":"Contact floo support to raise managed capacity."}}]}}"#
        ),
    );

    floo()
        .args([
            "--json",
            "doctor",
            "managed-services",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .code(1)
        .stdout(predicate::str::contains(r#""degraded_detected":true"#))
        .stdout(predicate::str::contains("throttle_daily_limit"))
        .stdout(predicate::str::contains("redis://").not())
        .stdout(predicate::str::contains("password").not());
}

// --- env multi-target JSON contract (#203) ---
//
// One invocation emits exactly ONE JSON object on stdout. The per-service
// loops used to print one object per target, breaking `... --json | jq`.

/// Mock GET /v1/apps/{id}/services with two services (api, worker).
fn mock_services_two(server: &mut Server) -> Mock {
    server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/services").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("page".into(), "1".into()),
            Matcher::UrlEncoded("per_page".into(), "100".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"services":[
                {"id":"svc-api-1","name":"api","type":"api","status":"live"},
                {"id":"svc-worker-1","name":"worker","type":"worker","status":"live"}
            ]}"#,
        )
        .create()
}

/// Assert stdout is exactly one JSON object and return it parsed.
fn parse_single_json_object(stdout: &[u8]) -> serde_json::Value {
    let text = String::from_utf8_lossy(stdout);
    let trimmed = text.trim();
    serde_json::from_str::<serde_json::Value>(trimmed)
        .unwrap_or_else(|e| panic!("stdout is not exactly one JSON object ({e}):\n{trimmed}"))
}

#[test]
fn test_env_list_json_two_services_single_object_deduped() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_services_two(&mut server);

    // Each per-service read includes the app-level row; the merged payload
    // must contain it exactly once (dedupe by key + service_id).
    let _env_api = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("env".into(), "dev".into()),
            Matcher::UrlEncoded("service_id".into(), "svc-api-1".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"env_vars":[
                {"key":"SHARED","masked_value":"********","service_id":null,"is_secret":false},
                {"key":"API_ONLY","masked_value":"********","service_id":"svc-api-1","is_secret":false}
            ],"total":2}"#,
        )
        .create();
    let _env_worker = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("env".into(), "dev".into()),
            Matcher::UrlEncoded("service_id".into(), "svc-worker-1".into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"env_vars":[
                {"key":"SHARED","masked_value":"********","service_id":null,"is_secret":false},
                {"key":"WORKER_ONLY","masked_value":"********","service_id":"svc-worker-1","is_secret":true}
            ],"total":2}"#,
        )
        .create();

    let output = floo()
        .args([
            "--json",
            "env",
            "list",
            "--app",
            TEST_APP_NAME,
            "--service",
            "api",
            "--service",
            "worker",
        ])
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let json = parse_single_json_object(&output.stdout);
    assert_eq!(json["success"], true);
    let vars = json["data"]["env_vars"].as_array().expect("env_vars array");
    let keys: Vec<&str> = vars.iter().map(|v| v["key"].as_str().unwrap()).collect();
    assert_eq!(keys, vec!["SHARED", "API_ONLY", "WORKER_ONLY"]);
}

#[test]
fn test_env_set_json_two_services_single_object() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_services_two(&mut server);

    let set_body = |svc: &str| {
        format!(
            r#"{{"id":"ev-{svc}","app_id":"{TEST_APP_ID}","env_id":"env-1","service_id":"{svc}","key":"K","masked_value":"********","is_secret":false,"created_at":"2024-01-01T00:00:00Z","updated_at":"2024-01-01T00:00:00Z"}}"#
        )
    };
    let _set = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/env").as_str())
        .match_query(Matcher::UrlEncoded("env".into(), "dev".into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(set_body("svc"))
        .expect(2)
        .create();

    let output = floo()
        .args([
            "--json",
            "env",
            "set",
            "K=v",
            "--app",
            TEST_APP_NAME,
            "--service",
            "api,worker",
        ])
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let json = parse_single_json_object(&output.stdout);
    assert_eq!(json["success"], true);
    let results = json["data"]["results"].as_array().expect("results array");
    assert_eq!(results.len(), 2);
}

#[test]
fn test_env_unset_json_two_services_single_object() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _services = mock_services_two(&mut server);

    let _del = server
        .mock(
            "DELETE",
            Matcher::Regex(format!("^/v1/apps/{TEST_APP_ID}/env/K($|\\?)")),
        )
        .with_status(204)
        .expect(2)
        .create();

    let output = floo()
        .args([
            "--json",
            "env",
            "unset",
            "K",
            "--app",
            TEST_APP_NAME,
            "--service",
            "api,worker",
        ])
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let json = parse_single_json_object(&output.stdout);
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["key"], "K");
    assert_eq!(
        json["data"]["removed_from"].as_array().map(|a| a.len()),
        Some(2)
    );
}

// --- Edge policy (#1358) ---

fn edge_policy_json() -> &'static str {
    r#"{"id":"pol-1","app_id":"app-123","env":"prod","rules":[{"action":"allow","cidr":"203.0.113.0/24"},{"action":"deny","cidr":"198.51.100.0/24"}],"default_action":"deny","enabled":true,"created_at":"2026-07-05T10:00:00Z","updated_at":"2026-07-05T10:05:00Z"}"#
}

#[test]
fn test_edge_policy_get_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _m = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/envs/prod/edge-policy").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(edge_policy_json())
        .create();

    floo()
        .args([
            "--json",
            "edge",
            "policy",
            "get",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""cidr":"203.0.113.0/24""#))
        .stdout(predicate::str::contains(r#""default_action":"deny""#));
}

#[test]
fn test_edge_policy_get_human_renders_rule_table() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _m = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/envs/prod/edge-policy").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(edge_policy_json())
        .create();

    floo()
        .args([
            "edge",
            "policy",
            "get",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("enabled, default deny"))
        .stderr(predicate::str::contains("203.0.113.0/24"))
        .stderr(predicate::str::contains("198.51.100.0/24"));
}

#[test]
fn test_edge_policy_get_not_found_is_a_valid_state() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _m = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/envs/prod/edge-policy").as_str(),
        )
        .with_status(404)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"EDGE_POLICY_NOT_FOUND","message":"No edge policy for this environment."}}"#)
        .create();

    // Exit 0 with a parseable single JSON object: no policy is a state, not an error.
    floo()
        .args([
            "--json",
            "edge",
            "policy",
            "get",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""policy":null"#));
}

#[test]
fn test_edge_policy_check_admitted_by_rule() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _m = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/envs/prod/edge-policy").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(edge_policy_json())
        .create();

    // edge_policy_json: allow 203.0.113.0/24, deny 198.51.100.0/24, default deny.
    floo()
        .args([
            "--json",
            "edge",
            "policy",
            "check",
            "203.0.113.7",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""admitted":true"#))
        .stdout(predicate::str::contains(r#""reason":"rule_match""#))
        .stdout(predicate::str::contains(r#""cidr":"203.0.113.0/24""#));
}

#[test]
fn test_edge_policy_check_matches_bare_ip_rule() {
    // codex #1456: a bare-IP rule (gateway treats as /32) must match — check
    // must not disagree with the gateway on an un-normalized stored rule.
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _m = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/envs/prod/edge-policy").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"pol-8","app_id":"app-123","env":"prod","rules":[{"action":"allow","cidr":"203.0.113.7"}],"default_action":"deny","enabled":true,"created_at":"2026-07-05T10:00:00Z","updated_at":"2026-07-05T10:00:00Z"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "edge",
            "policy",
            "check",
            "203.0.113.7",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""admitted":true"#))
        .stdout(predicate::str::contains(r#""reason":"rule_match""#));
}

#[test]
fn test_edge_policy_check_denied_by_default() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _m = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/envs/prod/edge-policy").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(edge_policy_json())
        .create();

    // 10.0.0.1 matches no rule -> default deny.
    floo()
        .args([
            "edge",
            "policy",
            "check",
            "10.0.0.1",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("DENIED"))
        .stderr(predicate::str::contains("default deny"));
}

#[test]
fn test_edge_policy_check_ipv6_first_match() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _m = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/envs/prod/edge-policy").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"pol-6","app_id":"app-123","env":"prod","rules":[{"action":"allow","cidr":"2001:db8::/32"}],"default_action":"deny","enabled":true,"created_at":"2026-07-05T10:00:00Z","updated_at":"2026-07-05T10:00:00Z"}"#,
        )
        .create();

    floo()
        .args([
            "--json",
            "edge",
            "policy",
            "check",
            "2001:db8::1",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""admitted":true"#))
        .stdout(predicate::str::contains(r#""cidr":"2001:db8::/32""#));
}

#[test]
fn test_edge_policy_check_no_policy_admits_all() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _m = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/envs/prod/edge-policy").as_str(),
        )
        .with_status(404)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"EDGE_POLICY_NOT_FOUND","message":"No edge policy."}}"#)
        .create();

    floo()
        .args([
            "--json",
            "edge",
            "policy",
            "check",
            "1.2.3.4",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""admitted":true"#))
        .stdout(predicate::str::contains(r#""reason":"no_policy""#));
}

#[test]
fn test_edge_policy_check_disabled_admits_all() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _m = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/envs/prod/edge-policy").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"pol-7","app_id":"app-123","env":"prod","rules":[{"action":"deny","cidr":"0.0.0.0/0"}],"default_action":"deny","enabled":false,"created_at":"2026-07-05T10:00:00Z","updated_at":"2026-07-05T10:00:00Z"}"#,
        )
        .create();

    // Even a deny-all policy admits when disabled (not enforced).
    floo()
        .args([
            "--json",
            "edge",
            "policy",
            "check",
            "1.2.3.4",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""admitted":true"#))
        .stdout(predicate::str::contains(r#""reason":"policy_disabled""#));
}

#[test]
fn test_edge_policy_check_rejects_bad_ip_locally() {
    let server = Server::new();
    let home = setup_config(&server);

    // No API mocks — a malformed IP fails before any auth/HTTP.
    floo()
        .args([
            "--json",
            "edge",
            "policy",
            "check",
            "not-an-ip",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
        ])
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("INVALID_FORMAT"));
}

#[test]
fn test_analytics_renders_rejection_breakdown() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _m = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/analytics").as_str(),
        )
        .match_query(Matcher::Any)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"app_id":"app-123","period":"7d","summary":{"total_requests":100,"total_errors":42,"error_rate":0.42,"avg_latency_ms":10,"p95_latency_ms":20,"unique_users":3,"gateway_handled_requests":42,"status_code_breakdown":{"2xx":58,"4xx":42},"rejection_breakdown":{"edge_policy":42},"total_apps_with_traffic":null},"time_series":[],"top_users":[]}"#,
        )
        .create();

    // Human render surfaces the firewall's denial count.
    floo()
        .args(["analytics", "--app", TEST_APP_NAME, "--period", "7d"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("Gateway Rejections"))
        .stderr(predicate::str::contains("edge_policy"));

    // JSON passes the field through untouched for agents.
    floo()
        .args([
            "--json",
            "analytics",
            "--app",
            TEST_APP_NAME,
            "--period",
            "7d",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""rejection_breakdown":{"edge_policy":42}"#,
        ));
}

#[test]
fn test_org_analytics_renders_rejection_breakdown() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _m = server
        .mock("GET", "/v1/orgs/analytics")
        .match_query(Matcher::Any)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"app_id":null,"period":"7d","summary":{"total_requests":100,"total_errors":42,"error_rate":0.42,"avg_latency_ms":10,"p95_latency_ms":20,"unique_users":null,"gateway_handled_requests":42,"status_code_breakdown":{"2xx":58,"4xx":42},"rejection_breakdown":{"edge_policy":42},"total_apps_with_traffic":1},"time_series":[],"top_users":[]}"#,
        )
        .create();

    // The org render path shares the section — pin it independently.
    floo()
        .args(["analytics", "--period", "7d"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("Gateway Rejections"))
        .stderr(predicate::str::contains("edge_policy"));
}

// ─────────────── GitHub setup re-mint (getfloo/floo#2189) ───────────────
//
// `connect` mints a setup link only when the App is NOT installed. Once it IS
// installed but floo holds no binding for the org, every connect returned
// GITHUB_INSTALLATION_NOT_AUTHORIZED and no surface re-minted the handshake.
// The only exit anyone found was uninstalling the App from the GitHub org.

// --- #252: a failed connect must not strand the app it created ------------
//
// `apps github connect` creates the floo app and then links it, as two API
// calls. When the link leg failed the app survived, so the retry hit
// APP_NAME_TAKEN on creation and stopped: the operator had to delete the app
// by hand before every attempt. Reported against getfloo/floo#2232, where a
// clean install produced GITHUB_INSTALLATION_NOT_AUTHORIZED and left `athena`
// behind in status `created` with no services.

const DOMAIN_TRAFFIC_LINE: &str = "  CNAME  app.example.com -> edge.example.com  (traffic)";
const DOMAIN_APEX_NOTE: &str =
    "traffic_apex A records replace the traffic CNAME only at a zone apex.";

fn run_domain_read(args: &[&str], status: &str) -> std::process::Output {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let read = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/domains").as_str())
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            serde_json::json!({"domains": [{
                "hostname": "app.example.com", "status": status,
                "dns_records": [
                    {"type": "CNAME", "name": "app.example.com", "value": "edge.example.com", "purpose": "traffic"},
                    {"type": "A", "name": "@", "value": "192.0.2.1", "purpose": "traffic_apex"},
                    {"type": "CNAME", "name": "_acme.app.example.com", "value": "auth.example.net", "purpose": "certificate"}
                ],
                "blocker": "AWAITING_DNS", "status_reason": "Publish the DNS records."
            }]})
            .to_string(),
        )
        .expect(1)
        .create();
    let result = floo()
        .args(args)
        .args(["--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .output()
        .unwrap();
    read.assert();
    result
}

#[test]
fn domains_list_pending_prints_dns_records_beneath_status() {
    let result = run_domain_read(&["domains", "list"], "pending");
    assert!(result.status.success());
    assert!(result.stdout.is_empty());
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(stderr.contains(&format!(
        "app.example.com: waiting on DNS\n{DOMAIN_TRAFFIC_LINE}\n"
    )));
    assert!(stderr.contains(DOMAIN_APEX_NOTE));
}

#[test]
fn domains_show_pending_prints_dns_records_and_blocker() {
    let result = run_domain_read(&["domains", "show", "app.example.com"], "pending");
    assert!(result.status.success());
    assert!(result.stdout.is_empty());
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(stderr.contains("Status:   waiting on DNS"));
    assert!(stderr.contains(&format!("\n{DOMAIN_TRAFFIC_LINE}\n")));
    assert!(stderr.contains("  A  @ -> 192.0.2.1  (traffic_apex)"));
    assert!(stderr.contains("  CNAME  _acme.app.example.com -> auth.example.net  (certificate)"));
    assert!(stderr.contains(DOMAIN_APEX_NOTE));
    assert!(stderr.contains("Blocker:  AWAITING_DNS"));
    assert!(stderr.contains("Publish the DNS records."));
}

#[test]
fn domains_list_explains_retirement_and_restoration() {
    let result = run_domain_read(&["domains", "list"], "removed");
    assert!(result.status.success());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("retired (certificate kept 7 days; re-declare in floo.app.toml to restore)"));
}

#[test]
fn domains_show_explains_retirement_and_restoration() {
    let result = run_domain_read(&["domains", "show", "app.example.com"], "removed");
    assert!(result.status.success());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("retired (certificate kept 7 days; re-declare in floo.app.toml to restore)"));
}

#[test]
fn domains_watch_stops_on_retirement() {
    let result = run_domain_read(&["domains", "watch", "app.example.com"], "removed");
    assert!(!result.status.success());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("re-declare in floo.app.toml"));
}

#[test]
fn domains_json_keeps_api_status_dns_records_and_blocker() {
    let result = run_domain_read(&["--json", "domains", "show", "app.example.com"], "pending");
    assert!(result.status.success());
    let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(json["data"]["status"], "pending");
    assert_eq!(json["data"]["dns_records"][0]["purpose"], "traffic");
    assert_eq!(json["data"]["dns_records"][1]["purpose"], "traffic_apex");
    assert_eq!(json["data"]["blocker"], "AWAITING_DNS");
    assert_eq!(json["data"]["status_reason"], "Publish the DNS records.");
    assert!(result.stderr.is_empty());
}

fn diagnostic_fixture() -> serde_json::Value {
    serde_json::json!([
        {"id":"info-1","step_name":"domains","service_name":"web","code":"DNS_REQUIRED",
         "severity":"info","source":"platform","title":"Publish DNS","message":"Traffic record\nACME record",
         "fix":"Publish both CNAMEs","knowledge_ref":"domains"},
        {"id":"error-1","code":"DOMAIN_FAILED","severity":"error","source":"platform",
         "title":"Domain failed","message":"Certificate rejected","fix":"Check CAA"},
        {"id":"warning-1","code":"DOMAIN_PENDING","severity":"warning","source":"platform",
         "title":"Domain pending","message":"DNS is not ready","fix":"Wait for propagation"}
    ])
}

const RENDERED_DIAGNOSTICS: &str = "Domain failed\n  Certificate rejected\n  Check CAA\n\nDomain pending\n  DNS is not ready\n  Wait for propagation\n\nPublish DNS\n  Traffic record\n  ACME record\n  Publish both CNAMEs\n";

/// The status read `floo status --wait` makes once the deploy it follows finishes.
fn mock_status_after_wait(server: &mut Server) -> Mock {
    server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/status").as_str())
        .match_query(Matcher::Any)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"app":"{TEST_APP_NAME}","source":null,"commit":null,"live":true,"summary":"Live on dev.","next_step":null,"deploy":null,"serving":null,"last_push":null}}"#
        ))
        .create()
}

fn run_deploy_read(args: &[&str], deploy: serde_json::Value) -> std::process::Output {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _status = mock_status_after_wait(&mut server);
    let _app = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}").as_str())
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(app_json())
        .create();
    let _deploys = server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/deploys").as_str())
        .match_query(Matcher::Any)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(serde_json::json!({"deploys": [deploy]}).to_string())
        .create();
    floo()
        .args(args)
        .args(["--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .output()
        .unwrap()
}

#[test]
fn failed_status_wait_renders_diagnostics_before_exiting() {
    let result = run_deploy_read(
        &["status", "--wait"],
        serde_json::json!({
            "id":"deploy-1", "status":"failed", "diagnostics": diagnostic_fixture()
        }),
    );
    assert!(!result.status.success());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains(RENDERED_DIAGNOSTICS));
}

#[test]
fn status_wait_json_includes_diagnostics() {
    let result = run_deploy_read(
        &["--json", "status", "--wait"],
        serde_json::json!({
            "id":"deploy-1", "status":"live", "diagnostics": diagnostic_fixture()
        }),
    );
    assert!(result.status.success());
    // One document: the status read, with the followed deploy folded in.
    let doc: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(doc["data"]["summary"], "Live on dev.");
    assert_eq!(
        doc["data"]["deploy"]["diagnostics"][0],
        diagnostic_fixture()[0]
    );
}

fn assert_remote_preflight_failure(args: &[&str], status: usize) {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let planner = server.mock("POST", format!("/v1/apps/{TEST_APP_ID}/preflight").as_str())
        .with_status(status)
        .with_body(r#"{"detail":{"code":"REMOTE_FAILURE","message":"Remote preflight failed","findings":[{"code":"PLAN_LIMIT","message":"Too many instances"}]}}"#)
        .create();
    let project = TempDir::new().unwrap();
    write_app_and_service_config(&project, TEST_APP_NAME);
    let output = floo()
        .args(args)
        .arg(project.path())
        .env("HOME", home.path())
        .assert()
        .failure()
        .get_output()
        .stdout
        .clone();
    let payload: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(payload["success"], false);
    assert_eq!(payload["error"]["code"], "REMOTE_FAILURE");
    assert_eq!(payload["error"]["findings"][0]["code"], "PLAN_LIMIT");
    planner.assert();
}

#[test]
fn test_preflight_propagates_remote_validation_failure() {
    assert_remote_preflight_failure(&["--json", "deploy", "--preflight"], 422);
}

/// Before the first deploy the app doesn't exist, and the Quickstart says to run
/// preflight first: the local checks must still pass instead of APP_NOT_FOUND.
#[test]
fn test_preflight_before_first_deploy_runs_local_checks() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let lookup = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::Any)
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"apps":[]}"#)
        .create();
    let planner = server
        .mock("POST", Matcher::Regex(r"^/v1/apps/.*/preflight$".into()))
        .expect(0)
        .create();
    let project = TempDir::new().unwrap();
    write_app_and_service_config(&project, TEST_APP_NAME);

    let output = floo()
        .args(["--json", "deploy", "--preflight"])
        .arg(project.path())
        .env("HOME", home.path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let payload: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(payload["success"], true);
    assert_eq!(payload["data"]["valid"], true);
    assert!(payload["data"]["plan"].is_null());
    assert_eq!(payload["data"]["plan_skipped_reason"], "APP_NOT_CREATED");
    lookup.assert();
    planner.assert();

    floo()
        .args(["deploy", "--preflight"])
        .arg(project.path())
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "doesn't exist yet, so only the local checks ran",
        ));
}

#[test]
fn test_preflight_propagates_resolution_failure() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let lookup = server
        .mock("GET", "/v1/apps")
        .match_query(Matcher::Any)
        .with_status(401)
        .with_body(r#"{"detail":{"code":"NOT_AUTHENTICATED","message":"Expired credentials"}}"#)
        .create();
    let project = TempDir::new().unwrap();
    write_app_and_service_config(&project, TEST_APP_NAME);
    floo()
        .args(["--json", "deploy", "--preflight"])
        .arg(project.path())
        .env("HOME", home.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(r#""success":false"#))
        .stdout(predicate::str::contains("Expired credentials"));
    lookup.assert();
}

#[cfg(unix)]
mod local_env_contract {
    use super::*;

    fn project(env: &str) -> TempDir {
        let project = TempDir::new().unwrap();
        std::fs::create_dir(project.path().join("web")).unwrap();
        std::fs::write(
            project.path().join("floo.app.toml"),
            format!(
                "[app]\nname = 'my-app'\n[services.web]\ntype = 'web'\npath = 'web'\nport = 3000\n\
                 dev_command = 'touch spawned'\nmigrate_command = 'touch migrated'\n{env}"
            ),
        )
        .unwrap();
        project
    }

    fn session(
        server: &mut Server,
        request: serde_json::Value,
        env: serde_json::Value,
    ) -> (Mock, Mock) {
        let create = server
            .mock(
                "POST",
                format!("/v1/apps/{TEST_APP_ID}/dev-session").as_str(),
            )
            .match_body(Matcher::Json(request))
            .with_status(200)
            .with_body(
                serde_json::json!({
                    "session_id": "local-test", "postgres_authorized": false, "services": env
                })
                .to_string(),
            )
            .create();
        let delete = server
            .mock(
                "DELETE",
                format!("/v1/apps/{TEST_APP_ID}/dev-session/local-test").as_str(),
            )
            .with_status(204)
            .create();
        (create, delete)
    }

    fn command(server: &Server, home: &TempDir, project: &TempDir) -> Command {
        let mut cmd = floo();
        cmd.env("HOME", home.path())
            .env("FLOO_CONFIG_DIR", home.path().join(".floo-local"))
            .env("FLOO_API_URL", server.url())
            .env_remove("FLOO_TEST_MISSING")
            .current_dir(project.path());
        cmd
    }

    #[test]
    fn dev_refuses_a_port_another_process_already_serves() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let busy = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = busy.local_addr().unwrap().port();
        let project = project("");
        let manifest = project.path().join("floo.app.toml");
        let content = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(
            &manifest,
            content.replace("port = 3000", &format!("port = {port}")),
        )
        .unwrap();
        let create = server
            .mock(
                "POST",
                format!("/v1/apps/{TEST_APP_ID}/dev-session").as_str(),
            )
            .expect(0)
            .create();
        command(&server, &home, &project)
            .args(["dev", "--json"])
            .assert()
            .failure()
            .stdout(predicate::str::contains(r#""code":"PORT_IN_USE""#))
            .stdout(predicate::str::contains(format!("lsof -i :{port}")));
        assert!(!project.path().join("web/spawned").exists());
        create.assert();
    }

    #[test]
    fn dev_detaches_and_checks_all_services_before_any_spawn() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let project = project("[services.web.env]\nmanaged = []\nrequired = ['FLOO_TEST_MISSING', 'FLOO_TEST_EMPTY']\n");
        let manifest = project.path().join("floo.app.toml");
        let web = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let aa = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let web_port = web.local_addr().unwrap().port();
        let aa_port = aa.local_addr().unwrap().port();
        let mut content = std::fs::read_to_string(&manifest)
            .unwrap()
            .replace("port = 3000", &format!("port = {web_port}"));
        content.push_str(&format!("[services.aa]\ntype = 'web'\npath = 'web'\nport = {aa_port}\ndev_command = 'touch spawned'\nmigrate_command = 'touch migrated'\n[services.aa.env]\nrequired = ['PORT']\n"));
        std::fs::write(manifest, content).unwrap();
        let (create, delete) = session(
            &mut server,
            serde_json::json!({"services": [{"name": "aa", "port": aa_port}, {"name": "web", "port": web_port, "managed": []}]}),
            serde_json::json!({"aa": {}, "web": {"FLOO_TEST_EMPTY": ""}}),
        );
        drop((web, aa));
        command(&server, &home, &project)
            .env("FLOO_TEST_EMPTY", "shell-value")
            .args(["dev", "--json"])
            .assert()
            .failure()
            .stdout(predicate::str::contains(
                "FLOO_TEST_MISSING, FLOO_TEST_EMPTY",
            ));
        assert!(!project.path().join("web/spawned").exists());
        assert!(!project.path().join("web/migrated").exists());
        create.assert();
        delete.assert();
    }

    #[test]
    fn run_uses_delegated_empty_attachments_and_env_file_below_shell_and_session() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let project = project("");
        std::fs::write(project.path().join("web/floo.service.toml"),
            "[app]\nname = 'my-app'\n[service]\nname = 'web'\ntype = 'web'\nport = 3000\nenv_file = '.env.local'\n[env]\nmanaged = []\nrequired = ['FLOO_TEST_FILE', 'FLOO_TEST_SHELL', 'FLOO_TEST_SESSION']\noptional = ['FLOO_TEST_OPTIONAL']\n").unwrap();
        std::fs::write(
            project.path().join("web/.env.local"),
            "FLOO_TEST_FILE=file\nFLOO_TEST_SHELL=file\nFLOO_TEST_SESSION=file\n",
        )
        .unwrap();
        let (create, delete) = session(
            &mut server,
            serde_json::json!({"services": [{"name": "web", "managed": []}]}),
            serde_json::json!({"web": {"FLOO_TEST_SESSION": "session"}}),
        );
        command(&server, &home, &project)
            .env_remove("FLOO_TEST_FILE")
            .env_remove("FLOO_TEST_OPTIONAL")
            .env("FLOO_TEST_SHELL", "shell")
            .env("FLOO_TEST_SESSION", "shell")
            .args([
                "run",
                "--service",
                "web",
                "--",
                "sh",
                "-c",
                "printf '%s/%s/%s' \"$FLOO_TEST_FILE\" \"$FLOO_TEST_SHELL\" \"$FLOO_TEST_SESSION\"",
            ])
            .assert()
            .success()
            .stdout("file/shell/session");
        create.assert();
        delete.assert();
    }

    #[test]
    fn run_omits_undeclared_attachments_and_does_not_require_optional_keys() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let project = project("[services.web.env]\noptional = ['FLOO_TEST_MISSING']\n");
        let (create, delete) = session(
            &mut server,
            serde_json::json!({"services": [{"name": "web"}]}),
            serde_json::json!({"web": {}}),
        );
        command(&server, &home, &project)
            .args(["run", "--service", "web", "--", "true"])
            .assert()
            .success();
        create.assert();
        delete.assert();
    }

    #[test]
    fn run_sends_named_attachments_and_rejects_missing_required_before_spawn() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let project = project(
            "[services.web.env]\nmanaged = ['redis:cache']\nrequired = ['FLOO_TEST_MISSING']\n",
        );
        let (create, delete) = session(
            &mut server,
            serde_json::json!({"services": [{"name": "web", "managed": ["redis:cache"]}]}),
            serde_json::json!({"web": {}}),
        );
        command(&server, &home, &project)
            .args([
                "run",
                "--json",
                "--service",
                "web",
                "--",
                "touch",
                "spawned",
            ])
            .assert()
            .failure()
            .stdout(predicate::str::contains("FLOO_TEST_MISSING"));
        assert!(!project.path().join("web/spawned").exists());
        create.assert();
        delete.assert();
    }

    #[test]
    fn run_rejects_a_session_that_omits_the_requested_service() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let project = project("");
        let (create, delete) = session(
            &mut server,
            serde_json::json!({"services": [{"name": "web"}]}),
            serde_json::json!({}),
        );
        command(&server, &home, &project)
            .args(["run", "--json", "--service", "web", "--", "true"])
            .assert()
            .failure()
            .stdout(predicate::str::contains(
                "Dev session omitted service 'web'.",
            ));
        create.assert();
        delete.assert();
    }
}

mod app_api_keys {
    use super::*;
    use serde_json::json;

    const CONSUMER_ID: &str = "11111111-2222-3333-4444-555555555555";
    const RAW_KEY: &str = "floo_consumer.one-time-secret-token";

    fn mock_consumers(server: &mut Server) -> Mock {
        server
            .mock("GET", format!("/v1/apps/{TEST_APP_ID}/consumers").as_str())
            .match_body("")
            .with_status(200)
            .with_body(
                json!({"consumers": [{"id": CONSUMER_ID, "name": "Partner"}], "total": 1})
                    .to_string(),
            )
            .create()
    }

    fn mock_create_key(server: &mut Server, body: serde_json::Value) -> Mock {
        server
            .mock(
                "POST",
                format!("/v1/apps/{TEST_APP_ID}/consumers/{CONSUMER_ID}/keys").as_str(),
            )
            .match_body(Matcher::Json(body))
            .with_status(201)
            .with_body(
                json!({"id": "key-1", "app_id": TEST_APP_ID, "consumer_id": CONSUMER_ID,
                "name": "worker", "prefix": "floo_consumer.abcd", "scopes": ["read", "write"],
                "raw_key": RAW_KEY, "rate_limit_rpm": 600})
                .to_string(),
            )
            .create()
    }

    fn create_key_command(home: &TempDir) -> Command {
        let mut command = floo();
        command.env("HOME", home.path()).args([
            "apps",
            "keys",
            "create",
            "worker",
            "--consumer",
            "pArTnEr",
            "--app",
            TEST_APP_NAME,
        ]);
        command
    }

    #[test]
    fn consumers_list_resolves_app_name() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let resolve = mock_resolve_app(&mut server);
        let consumers = mock_consumers(&mut server);
        floo()
            .env("HOME", home.path())
            .args([
                "--json",
                "apps",
                "consumers",
                "list",
                "--app",
                TEST_APP_NAME,
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("Partner"));
        resolve[0].assert();
        consumers.assert();
    }

    #[test]
    fn consumers_create_posts_name_for_resolved_app() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let resolve = mock_resolve_app(&mut server);
        let create = server
            .mock("POST", format!("/v1/apps/{TEST_APP_ID}/consumers").as_str())
            .match_body(Matcher::Json(json!({"name": "Partner"})))
            .with_status(201)
            .with_body(json!({"id": CONSUMER_ID, "name": "Partner"}).to_string())
            .create();
        floo()
            .env("HOME", home.path())
            .args([
                "--json",
                "apps",
                "consumers",
                "create",
                "Partner",
                "--app",
                TEST_APP_NAME,
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains(CONSUMER_ID));
        resolve[0].assert();
        create.assert();
    }

    #[test]
    fn consumers_delete_resolves_names_and_reports_revoked_keys() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let resolve = mock_resolve_app(&mut server);
        let consumers = mock_consumers(&mut server);
        let delete = server
            .mock(
                "DELETE",
                format!("/v1/apps/{TEST_APP_ID}/consumers/{CONSUMER_ID}").as_str(),
            )
            .match_body("")
            .with_status(204)
            .create();
        floo()
            .env("HOME", home.path())
            .args([
                "apps",
                "consumers",
                "delete",
                "PARTNER",
                "--app",
                TEST_APP_NAME,
                "--yes-i-know-this-destroys-data",
            ])
            .assert()
            .success()
            .stderr(predicate::str::contains("keys were revoked"));
        resolve[0].assert();
        consumers.assert();
        delete.assert();
    }

    #[test]
    fn consumers_delete_requires_confirmation() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let _consumers = mock_consumers(&mut server);
        let delete = server
            .mock(
                "DELETE",
                format!("/v1/apps/{TEST_APP_ID}/consumers/{CONSUMER_ID}").as_str(),
            )
            .expect(0)
            .create();
        floo()
            .env("HOME", home.path())
            .args([
                "--json",
                "apps",
                "consumers",
                "delete",
                "Partner",
                "--app",
                TEST_APP_NAME,
            ])
            .assert()
            .failure()
            .stdout(predicate::str::contains("CONFIRMATION_REQUIRED"));
        delete.assert();
    }

    #[test]
    fn keys_list_resolves_consumer_by_uuid() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let resolve = mock_resolve_app(&mut server);
        let consumers = mock_consumers(&mut server);
        let keys = server
            .mock(
                "GET",
                format!("/v1/apps/{TEST_APP_ID}/consumers/{CONSUMER_ID}/keys").as_str(),
            )
            .match_body("")
            .with_status(200)
            .with_body(r#"{"keys":[{"id":"key-1","name":"worker"}],"total":1}"#)
            .create();
        floo()
            .env("HOME", home.path())
            .args([
                "--json",
                "apps",
                "keys",
                "list",
                "--consumer",
                CONSUMER_ID,
                "--app",
                TEST_APP_NAME,
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("key-1"));
        resolve[0].assert();
        consumers.assert();
        keys.assert();
    }

    #[test]
    fn keys_create_json_redacts_secret_and_passes_scopes_rate_and_prefix() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let resolve = mock_resolve_app(&mut server);
        let consumers = mock_consumers(&mut server);
        let create = mock_create_key(
            &mut server,
            json!({"name": "worker", "scopes": ["read", "write"], "rate_limit_rpm": 1200,
                "prefix": "perceptron"}),
        );
        let result = create_key_command(&home)
            .args([
                "--json",
                "--scope",
                "read",
                "--scope",
                "write",
                "--rate-limit-rpm",
                "1200",
                "--prefix",
                "perceptron",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains(RAW_KEY).not())
            .stderr(predicate::str::contains(RAW_KEY).not());
        let out: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(out["data"]["raw_key"], "***REDACTED***");
        assert_eq!(out["contains_secrets"], true);
        resolve[0].assert();
        consumers.assert();
        create.assert();
    }

    #[test]
    fn keys_create_human_stdout_is_only_raw_key() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let _consumers = mock_consumers(&mut server);
        let create = mock_create_key(&mut server, json!({"name": "worker", "scopes": ["*"]}));
        create_key_command(&home)
            .args(["--scope", "*"])
            .assert()
            .success()
            .stdout(format!("{RAW_KEY}\n"))
            .stderr(predicate::str::contains(RAW_KEY).not())
            .stderr(predicate::str::contains("shown once"))
            .stderr(predicate::str::contains("cannot be retrieved again"))
            .stderr(predicate::str::contains("key-1"))
            .stderr(predicate::str::contains("floo_consumer.abcd"))
            .stderr(predicate::str::contains("read"));
        create.assert();
    }

    #[test]
    fn keys_create_makes_the_missing_consumer_only_when_asked() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let _consumers = server
            .mock("GET", format!("/v1/apps/{TEST_APP_ID}/consumers").as_str())
            .with_status(200)
            .with_body(r#"{"consumers": [], "total": 0}"#)
            .create();
        let create_consumer = server
            .mock("POST", format!("/v1/apps/{TEST_APP_ID}/consumers").as_str())
            .match_body(Matcher::Json(json!({"name": "pArTnEr"})))
            .with_status(201)
            .with_body(json!({"id": CONSUMER_ID, "name": "pArTnEr"}).to_string())
            .create();
        let create_key = mock_create_key(&mut server, json!({"name": "worker", "scopes": ["*"]}));

        create_key_command(&home)
            .args(["--scope", "*"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("floo apps consumers create"))
            .stderr(predicate::str::contains("--create-consumer"));
        assert!(!create_consumer.matched());

        create_key_command(&home)
            .args(["--scope", "*", "--create-consumer"])
            .assert()
            .success()
            .stdout(format!("{RAW_KEY}\n"));
        create_consumer.assert();
        create_key.assert();
    }

    #[test]
    fn keys_create_with_create_consumer_reuses_an_existing_one() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let _consumers = mock_consumers(&mut server);
        let create_consumer = server
            .mock("POST", format!("/v1/apps/{TEST_APP_ID}/consumers").as_str())
            .expect(0)
            .create();
        let create_key = mock_create_key(&mut server, json!({"name": "worker", "scopes": ["*"]}));
        create_key_command(&home)
            .args(["--scope", "*", "--create-consumer"])
            .assert()
            .success();
        create_consumer.assert();
        create_key.assert();
    }

    #[test]
    fn keys_create_reveal_keeps_secret_marker() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let _consumers = mock_consumers(&mut server);
        let create = mock_create_key(&mut server, json!({"name": "worker", "scopes": ["*"]}));
        create_key_command(&home)
            .args(["--json", "--reveal-secrets", "--scope", "*"])
            .assert()
            .success()
            .stdout(predicate::str::contains(RAW_KEY))
            .stdout(predicate::str::contains(r#""contains_secrets":true"#))
            .stderr(predicate::str::contains(RAW_KEY).not());
        create.assert();
    }

    #[test]
    fn keys_revoke_uses_app_key_endpoint() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let resolve = mock_resolve_app(&mut server);
        let revoke = server
            .mock(
                "DELETE",
                format!("/v1/apps/{TEST_APP_ID}/api-keys/key-1").as_str(),
            )
            .match_body("")
            .with_status(204)
            .create();
        floo()
            .env("HOME", home.path())
            .args([
                "--json",
                "apps",
                "keys",
                "revoke",
                "key-1",
                "--app",
                TEST_APP_NAME,
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("key-1"));
        resolve[0].assert();
        revoke.assert();
    }

    #[test]
    fn consumers_create_preserves_api_error_code() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let create = server
            .mock("POST", format!("/v1/apps/{TEST_APP_ID}/consumers").as_str())
            .match_body(Matcher::Json(json!({"name": "Partner"})))
            .with_status(409)
            .with_body(r#"{"detail":{"code":"APP_CONSUMER_NAME_TAKEN","message":"Name taken."}}"#)
            .create();
        floo()
            .env("HOME", home.path())
            .args([
                "--json",
                "apps",
                "consumers",
                "create",
                "Partner",
                "--app",
                TEST_APP_NAME,
            ])
            .assert()
            .failure()
            .stdout(predicate::str::contains("APP_CONSUMER_NAME_TAKEN"));
        create.assert();
    }

    #[test]
    fn keys_create_requires_explicit_scope() {
        floo()
            .args(["apps", "keys", "create", "worker", "--consumer", "Partner"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("--scope"));
    }

    #[test]
    fn keys_list_missing_consumer_suggests_listing_consumers() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let consumers = mock_consumers(&mut server);
        floo()
            .env("HOME", home.path())
            .args([
                "--json",
                "apps",
                "keys",
                "list",
                "--consumer",
                "missing",
                "--app",
                TEST_APP_NAME,
            ])
            .assert()
            .failure()
            .stdout(predicate::str::contains("APP_CONSUMER_NOT_FOUND"))
            .stdout(predicate::str::contains("floo apps consumers list"));
        consumers.assert();
    }

    #[test]
    fn keys_create_passes_invalid_scope_to_api_and_preserves_error_code_and_message() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let _consumers = mock_consumers(&mut server);
        let message = "Scope labels must match ^[a-z0-9][a-z0-9._-]{0,63}$ or be '*'.";
        let create = server
            .mock(
                "POST",
                format!("/v1/apps/{TEST_APP_ID}/consumers/{CONSUMER_ID}/keys").as_str(),
            )
            .match_body(Matcher::Json(
                json!({"name": "worker", "scopes": ["INVALID SCOPE"]}),
            ))
            .with_status(400)
            .with_body(
                json!({"detail": {"code": "INVALID_SCOPE_LABEL", "message": message}}).to_string(),
            )
            .create();
        let result = create_key_command(&home)
            .args(["--json", "--scope", "INVALID SCOPE"])
            .assert()
            .failure();
        let out: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(out["error"]["code"], "INVALID_SCOPE_LABEL");
        assert_eq!(out["error"]["message"], message);
        create.assert();
    }

    #[test]
    fn keys_create_malformed_success_does_not_echo_secret() {
        let mut server = Server::new();
        let home = setup_config(&server);
        let _resolve = mock_resolve_app(&mut server);
        let _consumers = mock_consumers(&mut server);
        let create = server
            .mock(
                "POST",
                format!("/v1/apps/{TEST_APP_ID}/consumers/{CONSUMER_ID}/keys").as_str(),
            )
            .match_body(Matcher::Json(json!({"name": "worker", "scopes": ["read"]})))
            .with_status(201)
            .with_body(json!({"raw_key": RAW_KEY}).to_string())
            .create();
        create_key_command(&home)
            .args(["--scope", "read"])
            .assert()
            .failure()
            .stdout("")
            .stderr(predicate::str::contains(RAW_KEY).not());
        create.assert();
    }
}

const STATUS_SHA: &str = "cccccccccccccccccccccccccccccccccccccccc";

fn mock_app_status(server: &mut Server, live: bool) -> Mock {
    let (summary, next) = if live {
        (
            "The dev deploy of ccccccc is live at https://my-app.getfloo.app.",
            "null",
        )
    } else {
        (
            "The dev deploy of ccccccc failed: npm ci exited 1.",
            r#""Fix it, commit, and run `floo deploy` again.""#,
        )
    };
    server
        .mock("GET", format!("/v1/apps/{TEST_APP_ID}/status").as_str())
        .match_query(Matcher::UrlEncoded("commit".into(), STATUS_SHA.into()))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(format!(
            r#"{{"app":"{TEST_APP_NAME}","source":null,"commit":"{STATUS_SHA}","live":{live},"summary":"{summary}","next_step":{next},"deploy":null,"serving":{{"deploy_id":"d-1","commit_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","url":"https://my-app.getfloo.app"}},"last_push":null}}"#
        ))
        .create()
}

#[test]
fn status_says_whether_the_commit_is_live_and_what_to_do() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _apps = mock_resolve_app(&mut server);
    let _status = mock_app_status(&mut server, false);

    floo()
        .args(["status", "--app", TEST_APP_NAME, "--commit", STATUS_SHA])
        .current_dir(home.path())
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "The dev deploy of ccccccc failed: npm ci exited 1.",
        ))
        .stderr(predicate::str::contains(
            "Next: Fix it, commit, and run `floo deploy` again.",
        ))
        .stderr(predicate::str::contains("Dev serves bbbbbbb"));
}

#[test]
fn status_json_passes_the_api_answer_through() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _apps = mock_resolve_app(&mut server);
    let _status = mock_status_after_wait(&mut server);

    floo()
        .args([
            "--json",
            "status",
            "--app",
            TEST_APP_NAME,
            "--commit",
            STATUS_SHA,
        ])
        .current_dir(home.path())
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""live":true"#))
        .stdout(predicate::str::contains(r#""next_step":null"#));
}

// ───────────────────────── db dump ─────────────────────────

const DUMP_DATABASE_URL: &str =
    "postgresql://app:dump-pw-123@ep-test.us-east-2.aws.neon.tech:5432/app?sslmode=require";

/// A fake `pg_dump` on PATH. `--version` prints a version; a dump run logs
/// its arguments and PGPASSWORD next to itself, then writes `body` to the
/// `--file=` target and exits with `exit_code` (printing `stderr` first).
#[cfg(unix)]
fn fake_pg_dump(dir: &std::path::Path, body: &str, stderr: &str, exit_code: i32) {
    use std::os::unix::fs::PermissionsExt;
    let log = dir.join("pg_dump.log");
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "pg_dump (PostgreSQL) 17.2"; exit 0; fi
printf 'PGPASSWORD=%s\n' "$PGPASSWORD" > "{log}"
for a in "$@"; do
  printf 'ARG=%s\n' "$a" >> "{log}"
  case "$a" in --file=*) out="${{a#--file=}}" ;; esac
done
printf '%s' "{body}" > "$out"
printf '%s' "{stderr}" >&2
exit {exit_code}
"#,
        log = log.display(),
    );
    let path = dir.join("pg_dump");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A dump leaves no temp file behind next to its target, on success or failure.
fn assert_no_partial_files(dir: &std::path::Path) {
    let leftovers: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".partial"))
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
}

fn mock_dump_database_url(server: &mut Server, env: &str, status: usize, body: &str) -> Mock {
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/env/DATABASE_URL").as_str(),
        )
        .match_query(Matcher::UrlEncoded("env".into(), env.into()))
        .with_status(status)
        .with_header("content-type", "application/json")
        .with_body(body)
        .create()
}

#[cfg(unix)]
#[test]
fn test_db_dump_runs_pg_dump_with_password_in_env_only() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let get = mock_dump_database_url(
        &mut server,
        "prod",
        200,
        &format!(r#"{{"key":"DATABASE_URL","value":"{DUMP_DATABASE_URL}"}}"#),
    );
    let bin = TempDir::new().unwrap();
    fake_pg_dump(bin.path(), "-- dump body", "", 0);
    let out = home.path().join("my-app.sql");

    floo()
        .args([
            "--json",
            "db",
            "dump",
            "--app",
            TEST_APP_NAME,
            "--env",
            "prod",
            "-o",
        ])
        .arg(&out)
        .env("HOME", home.path())
        .env("PATH", bin.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""success":true"#))
        .stdout(predicate::str::contains(r#""env":"prod""#))
        .stdout(predicate::str::contains("dump-pw-123").not());
    get.assert();

    assert_eq!(std::fs::read_to_string(&out).unwrap(), "-- dump body");
    assert_no_partial_files(home.path());
    let log = std::fs::read_to_string(bin.path().join("pg_dump.log")).unwrap();
    assert!(log.contains("PGPASSWORD=dump-pw-123\n"), "{log}");
    let args: Vec<&str> = log.lines().filter(|l| l.starts_with("ARG=")).collect();
    assert!(args.iter().all(|a| !a.contains("dump-pw-123")), "{log}");
    assert!(args.contains(&"ARG=--format=p"), "{log}");
    assert!(args.contains(&"ARG=--no-owner"), "{log}");
}

#[cfg(unix)]
#[test]
fn test_db_dump_failure_keeps_earlier_file_and_reports_version_mismatch() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _get = mock_dump_database_url(
        &mut server,
        "dev",
        200,
        &format!(r#"{{"key":"DATABASE_URL","value":"{DUMP_DATABASE_URL}"}}"#),
    );
    let bin = TempDir::new().unwrap();
    fake_pg_dump(
        bin.path(),
        "partial",
        "pg_dump: error: aborting because of server version mismatch",
        1,
    );
    let out = home.path().join("my-app.sql");
    std::fs::write(&out, "earlier good dump").unwrap();

    floo()
        .args(["--json", "db", "dump", "--app", TEST_APP_NAME, "-o"])
        .arg(&out)
        .env("HOME", home.path())
        .env("PATH", bin.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("PG_DUMP_VERSION_MISMATCH"));

    assert_eq!(std::fs::read_to_string(&out).unwrap(), "earlier good dump");
    assert_no_partial_files(home.path());
}

#[test]
fn test_db_dump_without_pg_dump_fails_before_reading_credentials() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let get = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/env/DATABASE_URL").as_str(),
        )
        .match_query(Matcher::Any)
        .expect(0)
        .create();
    let empty = TempDir::new().unwrap();

    floo()
        .args([
            "--json",
            "db",
            "dump",
            "--app",
            TEST_APP_NAME,
            "-o",
            "x.sql",
        ])
        .env("HOME", home.path())
        .env("PATH", empty.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("PG_DUMP_NOT_FOUND"))
        .stdout(predicate::str::contains("postgresql"));
    get.assert();
}

#[cfg(unix)]
#[test]
fn test_db_dump_without_database_url_names_the_env() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _get = mock_dump_database_url(
        &mut server,
        "dev",
        404,
        r#"{"detail":{"code":"ENV_VAR_NOT_FOUND","message":"Environment variable 'DATABASE_URL' not found."}}"#,
    );
    let bin = TempDir::new().unwrap();
    fake_pg_dump(bin.path(), "", "", 0);

    floo()
        .args([
            "--json",
            "db",
            "dump",
            "--app",
            TEST_APP_NAME,
            "-o",
            "x.sql",
        ])
        .env("HOME", home.path())
        .env("PATH", bin.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("DATABASE_NOT_FOUND"))
        .stdout(predicate::str::contains("no DATABASE_URL in dev"));
    assert!(!bin.path().join("pg_dump.log").exists());
}

/// A fake `psql` on PATH. `--version` prints a version; a run logs its
/// arguments, PGPASSWORD and stdin next to itself, prints `stderr` and exits
/// with `exit_code`. Only shell builtins: PATH holds nothing else.
#[cfg(unix)]
fn fake_psql(dir: &std::path::Path, stderr: &str, exit_code: i32) {
    use std::os::unix::fs::PermissionsExt;
    let log = dir.join("psql.log");
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "psql (PostgreSQL) 17.2"; exit 0; fi
printf 'PGPASSWORD=%s\n' "$PGPASSWORD" > "{log}"
for a in "$@"; do printf 'ARG=%s\n' "$a" >> "{log}"; done
while IFS= read -r l; do printf '%s\n' "$l"; done > "{log}.stdin"
printf '%s' "{stderr}" >&2
exit {exit_code}
"#,
        log = log.display(),
    );
    let path = dir.join("psql");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn test_db_import_loads_one_transaction_with_password_in_env_only() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let get = mock_dump_database_url(
        &mut server,
        "prod",
        200,
        &format!(r#"{{"key":"DATABASE_URL","value":"{DUMP_DATABASE_URL}"}}"#),
    );
    let bin = TempDir::new().unwrap();
    fake_psql(
        bin.path(),
        "psql:<stdin>:9: NOTICE:  floo-sequence-set public.users_id_seq 42\n",
        0,
    );
    let dump = home.path().join("app.sql");
    std::fs::write(
        &dump,
        "CREATE TABLE users (id serial);\nALTER TABLE users OWNER TO postgres;\n",
    )
    .unwrap();

    floo()
        .args(["--json", "db", "import"])
        .arg(&dump)
        .args(["--app", TEST_APP_NAME, "--env", "prod", "--yes"])
        .env("HOME", home.path())
        .env("PATH", bin.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""skipped_owner_and_grant_statements":1"#,
        ))
        .stdout(predicate::str::contains(
            r#"{"sequence":"public.users_id_seq","value":"42"}"#,
        ))
        .stdout(predicate::str::contains("dump-pw-123").not());
    get.assert();

    let log = std::fs::read_to_string(bin.path().join("psql.log")).unwrap();
    assert!(log.contains("PGPASSWORD=dump-pw-123\n"), "{log}");
    let args: Vec<&str> = log.lines().filter(|l| l.starts_with("ARG=")).collect();
    assert!(args.iter().all(|a| !a.contains("dump-pw-123")), "{log}");
    assert!(args.contains(&"ARG=--single-transaction"), "{log}");
    assert!(args.contains(&"ARG=--set=ON_ERROR_STOP=1"), "{log}");
    let stdin = std::fs::read_to_string(bin.path().join("psql.log.stdin")).unwrap();
    assert!(
        stdin.starts_with("CREATE TABLE users (id serial);\n\n"),
        "{stdin}"
    );
    assert!(stdin.contains("setval(r.seq, top, true)"), "{stdin}");
}

#[cfg(unix)]
#[test]
fn test_db_import_failure_warns_about_sequences_and_names_the_line() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _get = mock_dump_database_url(
        &mut server,
        "dev",
        200,
        &format!(r#"{{"key":"DATABASE_URL","value":"{DUMP_DATABASE_URL}"}}"#),
    );
    let bin = TempDir::new().unwrap();
    fake_psql(
        bin.path(),
        "psql:<stdin>:12: ERROR:  relation \\\"users\\\" already exists\n",
        3,
    );
    let dump = home.path().join("app.sql");
    std::fs::write(&dump, "CREATE TABLE users (id serial);\n").unwrap();

    floo()
        .args(["--json", "db", "import"])
        .arg(&dump)
        .args(["--app", TEST_APP_NAME, "--yes"])
        .env("HOME", home.path())
        .env("PATH", bin.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("DB_IMPORT_FAILED"))
        .stdout(predicate::str::contains("Sequences that already existed"))
        .stdout(predicate::str::contains("app.sql:12"))
        .stdout(predicate::str::contains("--data-only"));
}

#[test]
fn test_db_import_without_psql_fails_before_reading_credentials() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let get = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/env/DATABASE_URL").as_str(),
        )
        .match_query(Matcher::Any)
        .expect(0)
        .create();
    let empty = TempDir::new().unwrap();
    let dump = home.path().join("app.sql");
    std::fs::write(&dump, "SELECT 1;\n").unwrap();

    floo()
        .args(["--json", "db", "import"])
        .arg(&dump)
        .args(["--app", TEST_APP_NAME, "--yes"])
        .env("HOME", home.path())
        .env("PATH", empty.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("PSQL_NOT_FOUND"));
    get.assert();
}

/// Config whose key came from `floo auth login` in the browser, or was pasted.
fn setup_signed_in_config(server: &Server, browser_login: bool) -> TempDir {
    let home = TempDir::new().unwrap();
    let config_dir = home.path().join(".floo-local");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        format!(
            r#"{{"api_key":"floo_abcd0123456789wxyz","api_url":"{}","browser_login":{browser_login}}}"#,
            server.url()
        ),
    )
    .unwrap();
    home
}

fn mock_own_keys(server: &mut Server) -> Mock {
    server
        .mock("GET", "/v1/auth/api-keys")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"api_keys":[
                {"id":"key-other","name":"CI","key_prefix":"floo_zzzz","key_suffix":"wxyz"},
                {"id":"key-this-machine","name":"CLI login","key_prefix":"floo_abcd","key_suffix":"wxyz"}
            ],"total":2}"#,
        )
        .create()
}

#[test]
fn logout_revokes_the_key_browser_sign_in_made() {
    let mut server = Server::new();
    let home = setup_signed_in_config(&server, true);
    let listed = mock_own_keys(&mut server);
    let revoked = server
        .mock("DELETE", "/v1/auth/api-keys/key-this-machine")
        .with_status(204)
        .create();

    floo()
        .args(["auth", "logout"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("Logged out."));

    listed.assert();
    revoked.assert();
    assert!(!home.path().join(".floo-local/config.json").exists());
}

#[test]
fn logout_leaves_a_pasted_key_working() {
    let mut server = Server::new();
    let home = setup_signed_in_config(&server, false);
    let revoked = server
        .mock("DELETE", Matcher::Regex("^/v1/auth/api-keys/".to_string()))
        .expect(0)
        .create();

    floo()
        .args(["auth", "logout"])
        .env("HOME", home.path())
        .assert()
        .success();

    revoked.assert();
    assert!(!home.path().join(".floo-local/config.json").exists());
}

#[test]
fn logout_signs_out_here_and_says_so_when_the_key_cannot_be_revoked() {
    let mut server = Server::new();
    let home = setup_signed_in_config(&server, true);
    server
        .mock("GET", "/v1/auth/api-keys")
        .with_status(500)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"INTERNAL_ERROR","message":"boom"}}"#)
        .create();

    floo()
        .args(["auth", "logout"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("still works"));

    assert!(!home.path().join(".floo-local/config.json").exists());
}

#[cfg(unix)]
#[test]
fn the_credentials_file_is_readable_by_its_owner_alone() {
    use std::os::unix::fs::PermissionsExt;

    let mut server = Server::new();
    // An older CLI, or a hand-made file, may have left it readable by everyone.
    let home = setup_config(&server);
    let config_file = home.path().join(".floo-local/config.json");
    std::fs::set_permissions(&config_file, std::fs::Permissions::from_mode(0o644)).unwrap();
    server
        .mock("GET", "/v1/auth/whoami")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"email":"ada@example.com","name":null}"#)
        .create();

    floo()
        .args(["auth", "login", "--api-key", "floo_pasted0123456789"])
        .env("HOME", home.path())
        .assert()
        .success();

    let mode = std::fs::metadata(&config_file)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(!std::fs::read_to_string(&config_file)
        .unwrap()
        .contains("browser_login"));
}

#[test]
fn logout_json_says_whether_the_key_was_revoked() {
    let mut server = Server::new();
    let home = setup_signed_in_config(&server, true);
    server
        .mock("GET", "/v1/auth/api-keys")
        .with_status(500)
        .with_header("content-type", "application/json")
        .with_body(r#"{"detail":{"code":"INTERNAL_ERROR","message":"boom"}}"#)
        .create();

    floo()
        .args(["--json", "auth", "logout"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""key_revoked":false"#))
        .stdout(predicate::str::contains("still works"));

    let home = setup_signed_in_config(&server, true);
    mock_own_keys(&mut server);
    server
        .mock("DELETE", "/v1/auth/api-keys/key-this-machine")
        .with_status(204)
        .create();

    floo()
        .args(["--json", "auth", "logout"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""key_revoked":true"#))
        .stdout(predicate::str::contains(r#""warning":null"#));
}

#[test]
fn api_calls_send_the_machines_time_zone() {
    // The child process reads the same zone as this one; a machine without one sends none.
    let Ok(zone) = iana_time_zone::get_timezone() else {
        return;
    };
    let mut server = Server::new();
    let home = setup_config(&server);
    let whoami = server
        .mock("GET", "/v1/auth/whoami")
        .match_header("x-floo-timezone", zone.as_str())
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"email":"ada@example.com","name":null}"#)
        .create();

    floo()
        .args(["auth", "login", "--api-key", "floo_pasted0123456789"])
        .env("HOME", home.path())
        .assert()
        .success();
    whoami.assert();
}

const EMAIL_DOMAIN_PENDING: &str = r#"{"name":"papers.example","status":"pending","records":[{"type":"TXT","name":"resend._domainkey","value":"p=MIGfMA0","priority":null,"status":"not_started"},{"type":"MX","name":"send","value":"feedback-smtp.us-east-1.amazonses.com","priority":10,"status":"not_started"}],"created_at":"2026-12-06T00:00:00Z","verified_at":null}"#;

#[test]
fn test_email_domains_add_prints_the_records_to_publish() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let _m = server
        .mock("POST", "/v1/orgs/email-domains")
        .match_body(Matcher::Json(serde_json::json!({"name": "papers.example"})))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(EMAIL_DOMAIN_PENDING)
        .create();

    floo()
        .args(["email-domains", "add", "papers.example"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("resend._domainkey.papers.example"))
        .stderr(predicate::str::contains("send.papers.example"))
        .stderr(predicate::str::contains(
            "floo email-domains verify papers.example",
        ));
}

#[test]
fn test_email_domains_remove_in_json_mode_needs_yes() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let removed = server
        .mock("DELETE", "/v1/orgs/email-domains/papers.example")
        .with_status(204)
        .expect(1)
        .create();

    floo()
        .args(["--json", "email-domains", "remove", "papers.example"])
        .env("HOME", home.path())
        .assert()
        .failure();

    floo()
        .args([
            "--json",
            "email-domains",
            "remove",
            "papers.example",
            "--yes",
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""removed":"papers.example""#));
    removed.assert();
}

fn mock_postgres_service(server: &mut Server) -> Mock {
    server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"managed_services":[{"id":"ms-pg-1","app_id":"app-uuid-1234","type":"postgres","name":"default","status":"ready","env_var_keys":["DATABASE_URL"],"created_at":null,"updated_at":null}],"total":1}"#)
        .create()
}

#[test]
fn db_restore_new_makes_a_copy_and_redacts_its_url_in_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _pg = mock_postgres_service(&mut server);
    let copy = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-pg-1/postgres/copies").as_str(),
        )
        .match_body(Matcher::JsonString(
            r#"{"env":"prod","to":"2026-12-07T08:00:00Z"}"#.into(),
        ))
        .with_status(201)
        .with_header("content-type", "application/json")
        .with_body(r#"{"id":"copy-1","env":"prod","restored_to":"2026-12-07T08:00:00Z","created_at":"2026-12-07T09:00:00Z","expires_at":"2026-12-14T09:00:00Z","database_url":"postgresql://app:hunter2@db.example/app"}"#)
        .create();

    floo()
        .args([
            "--json",
            "db",
            "restore",
            "--new",
            "--env",
            "prod",
            "--to",
            "2026-12-07T08:00:00Z",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""id":"copy-1""#))
        .stdout(predicate::str::contains("hunter2").not());
    copy.assert();
}

#[test]
fn db_branch_asks_for_a_copy_of_now_and_redacts_its_url_in_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _pg = mock_postgres_service(&mut server);
    let copy = server
        .mock(
            "POST",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-pg-1/postgres/copies").as_str(),
        )
        .match_body(Matcher::JsonString(r#"{"env":"dev"}"#.into()))
        .with_status(201)
        .with_header("content-type", "application/json")
        .with_body(r#"{"id":"copy-2","env":"dev","restored_to":"2026-12-10T17:00:00Z","created_at":"2026-12-10T17:00:00Z","expires_at":"2026-12-17T17:00:00Z","database_url":"postgresql://app:hunter2@db.example/app"}"#)
        .create();

    floo()
        .args(["--json", "db", "branch", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""id":"copy-2""#))
        .stdout(predicate::str::contains("hunter2").not());
    copy.assert();
}

#[test]
fn db_copies_list_returns_the_copies_json() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let _pg = mock_postgres_service(&mut server);
    let _list = server
        .mock(
            "GET",
            format!("/v1/apps/{TEST_APP_ID}/managed-services/ms-pg-1/postgres/copies").as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"copies":[{"id":"copy-1","env":"prod","restored_to":"2026-12-07T08:00:00Z","created_at":"2026-12-07T09:00:00Z","expires_at":"2026-12-14T09:00:00Z"}]}"#)
        .create();

    floo()
        .args(["--json", "db", "copies", "list", "--app", TEST_APP_NAME])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""id":"copy-1""#));
}

#[test]
fn db_query_copy_sends_the_copy_id() {
    let mut server = Server::new();
    let home = setup_config(&server);
    let _resolve = mock_resolve_app(&mut server);
    let query = server
        .mock("POST", format!("/v1/apps/{TEST_APP_ID}/db/query").as_str())
        .match_body(Matcher::PartialJson(serde_json::json!({
            "sql": "SELECT * FROM orders WHERE id = 3",
            "copy_id": "copy-1"
        })))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"columns":["id"],"rows":[[3]],"row_count":1}"#)
        .create();

    floo()
        .args([
            "--json",
            "db",
            "query",
            "SELECT * FROM orders WHERE id = 3",
            "--copy",
            "copy-1",
            "--app",
            TEST_APP_NAME,
        ])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""rows":[[3]]"#));
    query.assert();
}

#[test]
fn test_runners_connect_in_json_mode_prints_the_link_and_names_no_app() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let connect = server
        .mock("POST", "/v1/orgs/github-runners/connect")
        .match_body(Matcher::Json(serde_json::json!({})))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"url":"https://api.example/v1/github-runners/install?intent=abc"}"#)
        .expect(1)
        .create();

    floo()
        .args(["--json", "runners", "connect"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""url":"https://api.example/v1/github-runners/install?intent=abc""#,
        ));
    connect.assert();
}

#[test]
fn test_runners_list_shows_connected_accounts_and_labels() {
    let mut server = Server::new();
    let home = setup_config(&server);

    let _m = server
        .mock("GET", "/v1/orgs/github-runners")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"connections":[{"installation_id":1,"account_login":"acme","app":"github-runners","bound_at":"2026-12-08T10:00:00Z"}],"labels":["floo-2vcpu-ubuntu-2404","floo-4vcpu-ubuntu-2404"]}"#)
        .create();

    floo()
        .args(["runners", "list"])
        .env("HOME", home.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("acme"))
        .stderr(predicate::str::contains("floo-4vcpu-ubuntu-2404"));
}
