use super::{load_app_config, load_service_config, APP_CONFIG_FILE, SERVICE_CONFIG_FILE};
use crate::errors::ErrorCode;

#[test]
fn manifest_fixtures_enforce_parity_and_name_invalid_keys() {
    let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
    crate::output::set_json_mode(false);
    crate::output::set_dry_run_mode(false);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/manifests");
    let dir = tempfile::TempDir::new().unwrap();

    for category in ["valid", "invalid"] {
        let mut fixtures: Vec<_> = std::fs::read_dir(root.join(category))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        fixtures.sort();
        assert!(!fixtures.is_empty(), "No {category} manifest fixtures");

        for fixture in fixtures {
            let manifest = std::fs::read_to_string(&fixture).unwrap();
            std::fs::write(dir.path().join(APP_CONFIG_FILE), &manifest).unwrap();
            let result = load_app_config(dir.path());
            if category == "valid" {
                assert!(matches!(result, Ok(Some(_))), "{fixture:?}: {result:?}");
            } else {
                // Keep the expected path in a TOML comment so the server can reuse it.
                let key = manifest
                    .lines()
                    .find_map(|line| line.strip_prefix("# error-key: "))
                    .expect("Invalid fixtures must declare an error-key");
                assert!(!key.is_empty(), "{fixture:?}: empty error-key");
                let err = result.expect_err(&format!("{fixture:?} must be rejected"));
                assert_eq!(err.code, ErrorCode::InvalidProjectConfig, "{fixture:?}");
                let diagnostic = format!("{} {:?}", err.message, err.suggestion);
                assert!(
                    diagnostic.contains(&format!("`{key}`")),
                    "{fixture:?}: expected key path `{key}` in {diagnostic}"
                );
                assert!(
                    !diagnostic.contains("floo update"),
                    "{fixture:?}: {diagnostic}"
                );
            }
        }
    }
}

macro_rules! rejects_app_key {
    ($name:ident, $manifest:literal, $path:literal) => {
        #[test]
        fn $name() {
            let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
            crate::output::set_json_mode(false);
            crate::output::set_dry_run_mode(false);
            let dir = tempfile::TempDir::new().unwrap();
            std::fs::write(
                dir.path().join(APP_CONFIG_FILE),
                concat!($manifest, "\n[app]\nname = 'my-app'\n"),
            )
            .unwrap();

            let err = load_app_config(dir.path()).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
            let suggestion = err.suggestion.unwrap();
            assert!(
                suggestion.contains(concat!("`", $path, "`")),
                "{suggestion}"
            );
            assert!(!suggestion.contains("floo update"), "{suggestion}");
        }
    };
}

rejects_app_key!(
    rejects_domain_typo,
    "[domains.\"app.example.com\"]\nservce = 'web'",
    "domains.app.example.com.servce"
);
rejects_app_key!(
    rejects_removed_reparo,
    "[reparo]\nmode = 'webhook'",
    "reparo"
);
rejects_app_key!(
    rejects_github_typo,
    "[github]\npreview_ttl_hour = 2",
    "github.preview_ttl_hour"
);
rejects_app_key!(
    rejects_auth_typo,
    "[auth]\naccess_polciy = 'open'",
    "auth.access_polciy"
);
rejects_app_key!(
    rejects_branding_typo,
    "[auth.branding]\ndisplay_nam = 'Example'",
    "auth.branding.display_nam"
);
rejects_app_key!(
    rejects_postgres_typo,
    "[postgres]\ntire = 'small'",
    "postgres.tire"
);
rejects_app_key!(rejects_redis_typo, "[redis]\ntire = 'small'", "redis.tire");
rejects_app_key!(
    rejects_storage_typo,
    "[storage]\ntire = 'small'",
    "storage.tire"
);
rejects_app_key!(
    rejects_managed_typo,
    "[managed.db]\ntype = 'postgres'\ntire = 'small'",
    "managed.db.tire"
);
rejects_app_key!(
    rejects_environment_typo,
    "[environments.staging]\naccess_mod = 'public'",
    "environments.staging.access_mod"
);
rejects_app_key!(
    rejects_edge_typo,
    "[edge]\ndefault_acton = 'deny'",
    "edge.default_acton"
);
rejects_app_key!(
    rejects_edge_rule_typo,
    "[[edge.rules]]\naction = 'deny'\ncdir = '10.0.0.0/8'",
    "edge.rules.cdir"
);
rejects_app_key!(
    rejects_resource_typo,
    "[resources]\nmax_instance = 2",
    "resources.max_instance"
);
rejects_app_key!(
    rejects_service_typo,
    "[services.web]\ntype = 'web'\nprot = 3000",
    "services.web.prot"
);
rejects_app_key!(
    rejects_env_contract_typo,
    "[services.web]\ntype = 'web'\n[services.web.env]\nrequried = ['KEY']",
    "services.web.env.requried"
);
rejects_app_key!(
    rejects_dotted_key_typo,
    "services.web = { type = 'web', prot = 3000 }",
    "services.web.prot"
);
rejects_app_key!(
    rejects_removed_version,
    "[services.web]\ntype = 'web'\nversion = '1'",
    "services.web.version"
);
rejects_app_key!(
    rejects_removed_plan,
    "[services.web]\ntype = 'web'\nplan = 'small'",
    "services.web.plan"
);
rejects_app_key!(
    rejects_removed_allowed_domains,
    "[auth]\nallowed_domains = ['example.com']",
    "auth.allowed_domains"
);

#[test]
fn rejects_app_service_domain() {
    let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
    crate::output::set_json_mode(false);
    crate::output::set_dry_run_mode(false);
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join(APP_CONFIG_FILE),
        "[app]\nname = 'my-app'\n[services.web]\ntype = 'web'\nport = 3000\ndomain = 'app.example.com'",
    )
    .unwrap();

    let err = load_app_config(dir.path()).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
    assert!(err.message.contains("unknown field `domain`"));
    assert!(err.suggestion.unwrap().contains("`services.web.domain`"));
}

#[test]
fn rejects_removed_agent_mode() {
    let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
    crate::output::set_json_mode(false);
    crate::output::set_dry_run_mode(false);
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join(APP_CONFIG_FILE),
        "[app]\nname = 'my-app'\nagent_mode = true",
    )
    .unwrap();
    let err = load_app_config(dir.path()).unwrap_err();
    assert!(err.suggestion.unwrap().contains("`app.agent_mode`"));
}

#[test]
fn delegated_service_errors_name_the_key_path() {
    let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
    crate::output::set_json_mode(false);
    crate::output::set_dry_run_mode(false);
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join(SERVICE_CONFIG_FILE),
        "[app]\nname = 'my-app'\n[service]\nname = 'web'\ntype = 'web'\nport = 3000\n[env]\nrequried = ['KEY']",
    )
    .unwrap();
    let err = load_service_config(dir.path()).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
    let suggestion = err.suggestion.unwrap();
    assert!(suggestion.contains("`env.requried`"), "{suggestion}");
    assert!(!suggestion.contains("floo update"), "{suggestion}");
}

#[test]
fn accepts_supported_cron_fields() {
    let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
    crate::output::set_json_mode(false);
    crate::output::set_dry_run_mode(false);
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join(APP_CONFIG_FILE),
        "[app]\nname = 'my-app'\n[cron.backup]\nschedule = '* * * * *'\ntimezone = 'America/New_York'\ncommand = 'backup'\nservice = 'web'\ntimeout = 900\nretries = 3",
    )
    .unwrap();
    let config = load_app_config(dir.path()).unwrap().unwrap();
    assert_eq!(config.cron["backup"].timeout, Some(900));
    assert_eq!(config.cron["backup"].retries, Some(3));
    assert_eq!(
        config.cron["backup"].timezone.as_deref(),
        Some("America/New_York")
    );
}

#[test]
fn environment_cron_override_accepts_only_a_schedule() {
    let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
    crate::output::set_json_mode(false);
    crate::output::set_dry_run_mode(false);
    let base = "[app]\nname = 'my-app'\n[cron.sync]\nschedule = '*/5 * * * *'\ncommand = 'sync'\nservice = 'web'\n[environments.dev.cron.sync]\nschedule = '0 * * * *'\n";
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join(APP_CONFIG_FILE), base).unwrap();
    let config = load_app_config(dir.path()).unwrap().unwrap();
    assert_eq!(
        config.environments["dev"].cron["sync"].schedule,
        "0 * * * *"
    );

    std::fs::write(
        dir.path().join(APP_CONFIG_FILE),
        format!("{base}command = 'other'\n"),
    )
    .unwrap();
    assert!(load_app_config(dir.path()).is_err());
}

#[test]
fn server_supported_app_keys_survive_roundtrip() {
    let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
    crate::output::set_json_mode(false);
    crate::output::set_dry_run_mode(false);
    let manifest = include_str!("../../tests/fixtures/manifests/valid/server_supported_keys.toml");
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join(APP_CONFIG_FILE), manifest).unwrap();

    let config = load_app_config(dir.path()).unwrap().unwrap();
    assert_eq!(
        config.environments["preview"].access_mode,
        Some(super::AppAccessMode::Accounts)
    );
    let serialized = toml::to_string(&config).unwrap();
    assert_eq!(
        serialized.parse::<toml::Table>().unwrap(),
        manifest.parse::<toml::Table>().unwrap()
    );
}

#[test]
fn request_timeout_seconds_is_an_integer_from_1_to_3600() {
    for (table, service) in [
        ("resources", ""),
        ("services.api", "type = 'api'\npath = '.'\n"),
    ] {
        for (value, accepted) in [
            ("1", true),
            ("3600", true),
            ("0", false),
            ("3601", false),
            ("-1", false),
            ("1.5", false),
            ("true", false),
            ("'600'", false),
        ] {
            let manifest = format!(
                "[app]\nname = 'my-app'\n[{table}]\n{service}request_timeout_seconds = {value}\n"
            );
            let parsed = toml::from_str::<super::AppFileConfig>(&manifest);
            assert_eq!(parsed.is_ok(), accepted, "{table}, {value}");
            if let Err(error) = parsed {
                assert!(
                    error
                        .to_string()
                        .contains("request_timeout_seconds must be an integer between 1 and 3600"),
                    "{error}"
                );
            }
        }
    }
}

#[test]
fn route_and_preview_contents_remain_server_validated() {
    let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
    crate::output::set_json_mode(false);
    crate::output::set_dry_run_mode(false);
    let manifest = "[app]\nname = 'my-app'\n[[routes]]\nfuture_key = { nested = [1, 2] }\n[preview]\nfuture_key = false";
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join(APP_CONFIG_FILE), manifest).unwrap();

    let config = load_app_config(dir.path()).unwrap().unwrap();
    assert_eq!(
        config.routes[0]["future_key"]["nested"][1].as_integer(),
        Some(2)
    );
    assert_eq!(config.preview.unwrap()["future_key"].as_bool(), Some(false));
}

#[test]
fn routes_reject_non_table_entries() {
    let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
    crate::output::set_json_mode(false);
    crate::output::set_dry_run_mode(false);
    let err = super::parse_config::<super::AppFileConfig>(
        APP_CONFIG_FILE,
        "routes = [1]\n[app]\nname = 'my-app'",
    )
    .unwrap_err();
    assert!(err.message.contains("expected a map"), "{}", err.message);
}

#[test]
fn preview_rejects_non_table_values() {
    let _guard = crate::output::GLOBAL_MODE_LOCK.lock().unwrap();
    crate::output::set_json_mode(false);
    crate::output::set_dry_run_mode(false);
    let err = super::parse_config::<super::AppFileConfig>(
        APP_CONFIG_FILE,
        "preview = false\n[app]\nname = 'my-app'",
    )
    .unwrap_err();
    assert!(err.message.contains("expected a map"), "{}", err.message);
}
