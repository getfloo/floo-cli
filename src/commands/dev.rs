use std::collections::HashMap;
use std::io::BufRead;
use std::process::{self, Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use colored::Colorize;

use crate::config::load_config;
use crate::dev_proxy::{self, FixtureUser};
use crate::errors::ErrorCode;
use crate::output;
use crate::project_config;
use crate::project_config::AppAccessMode;

/// Color palette for service prefixes (cycles for >6 services).
const SERVICE_COLORS: &[&str] = &["blue", "green", "magenta", "cyan", "yellow", "red"];

fn color_service_prefix(prefix: &str, color_index: usize) -> String {
    let color = SERVICE_COLORS[color_index % SERVICE_COLORS.len()];
    match color {
        "blue" => prefix.blue().bold().to_string(),
        "green" => prefix.green().bold().to_string(),
        "magenta" => prefix.magenta().bold().to_string(),
        "cyan" => prefix.cyan().bold().to_string(),
        "yellow" => prefix.yellow().bold().to_string(),
        "red" => prefix.red().bold().to_string(),
        _ => prefix.bold().to_string(),
    }
}

/// Info collected from config for each service to run locally.
struct DevServiceInfo {
    name: String,
    port: u16,
    path: String,
    dev_command: String,
    migrate_command: Option<String>,
    local_env: super::env::LocalServiceEnv,
}

pub struct DevArgs {
    pub app: Option<String>,
    pub fixture_user: Option<String>,
    pub fixture_id: Option<String>,
    pub fixture_name: Option<String>,
    pub fixture_role: Option<String>,
}

/// Build a FixtureUser from CLI flags, filling sensible defaults.
fn build_fixture_user(args: &DevArgs) -> Option<FixtureUser> {
    let email = args.fixture_user.as_ref()?.clone();
    let local_part = email
        .split('@')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("user");
    Some(FixtureUser {
        id: args
            .fixture_id
            .clone()
            .unwrap_or_else(|| format!("dev-fixture-{local_part}")),
        name: args.fixture_name.clone().unwrap_or_else(|| email.clone()),
        role: args
            .fixture_role
            .clone()
            .unwrap_or_else(|| "member".to_string()),
        email,
    })
}

pub fn dev(args: DevArgs) {
    let DevArgs { app: app_flag, .. } = &args;
    let app_flag = app_flag.clone();

    super::require_auth();

    let config = load_config();
    let client = super::init_client(Some(config));

    // --- Resolve app from config ---
    let cwd = super::read_cwd_or_exit();

    let resolved = match project_config::resolve_app_context(&cwd, app_flag.as_deref()) {
        Ok(r) => r,
        Err(e) => {
            output::error(&e.message, &e.code, e.suggestion.as_deref());
            process::exit(1);
        }
    };

    let app = super::resolve_app_or_exit(&client, &resolved.app_name);
    let app_id = app.id.clone();
    let app_name = app.name.clone();

    // --- Read service definitions from floo.app.toml ---
    let app_config = match super::load_app_config_for_resolved_app(&resolved) {
        Ok(c) => c,
        Err(e) => {
            output::error(&e.message, &e.code, e.suggestion.as_deref());
            process::exit(1);
        }
    };

    if app_config.services.is_empty() {
        output::error(
            "No services defined in floo.app.toml.",
            &ErrorCode::NoDeployableServices,
            Some("Add [services.<name>] sections with dev_command, path, and port."),
        );
        process::exit(1);
    }

    // --- Collect and validate service info ---
    let mut services: Vec<DevServiceInfo> = Vec::new();
    let mut missing_dev_command: Vec<String> = Vec::new();
    let mut skipped_external: Vec<String> = Vec::new();

    for (name, entry) in &app_config.services {
        let dev_command = match &entry.dev_command {
            Some(cmd) => cmd.clone(),
            None => {
                // External-repo services (`repo = "owner/repo"`) source their
                // code from a different GitHub repo and can't realistically
                // run a local dev command. Warn and skip instead of failing
                // the entire dev session — the rest of the multi-service app
                // can still come up locally.
                if entry.repo.is_some() {
                    skipped_external.push(name.clone());
                } else {
                    missing_dev_command.push(name.clone());
                }
                continue;
            }
        };

        let port = match entry.port {
            Some(p) => p,
            None => {
                output::error(
                    &format!("Service '{name}' is missing 'port' in floo.app.toml."),
                    &ErrorCode::MissingPort,
                    Some(&format!("Add port = <number> to [services.{name}].")),
                );
                process::exit(1);
            }
        };

        let path = match &entry.path {
            Some(p) => p.clone(),
            None => {
                output::error(
                    &format!("Service '{name}' is missing 'path' in floo.app.toml."),
                    &ErrorCode::InvalidProjectConfig,
                    Some(&format!("Add path = \"./subdir\" to [services.{name}].")),
                );
                process::exit(1);
            }
        };

        services.push(DevServiceInfo {
            name: name.clone(),
            port,
            path: path.clone(),
            dev_command,
            migrate_command: entry.migrate_command.clone(),
            local_env: super::env::LocalServiceEnv::load(entry, &resolved.config_dir.join(&path))
                .unwrap_or_else(|e| {
                    output::error(&e.message, &e.code, e.suggestion.as_deref());
                    process::exit(1);
                }),
        });
    }

    if !missing_dev_command.is_empty() {
        let names = missing_dev_command.join(", ");
        output::error(
            &format!("Services missing 'dev_command': {names}"),
            &ErrorCode::InvalidProjectConfig,
            Some("Add dev_command = \"<cmd>\" to each [services.<name>] in floo.app.toml."),
        );
        process::exit(1);
    }

    for name in &skipped_external {
        output::warn(&format!(
            "Skipping '{name}' (external repo, no dev_command) — \
             the service won't run locally. Hit its prod/preview URL or add a \
             dev_command if you want to run it locally."
        ));
    }

    // Determine whether identity-header injection should run for this session.
    // The proxy is only useful for accounts-mode apps: those are the apps that
    // sit behind floo's gateway in production and read X-Floo-User-* headers.
    // Other access modes don't get the headers in production either, so there
    // is nothing to mirror locally.
    let is_accounts_mode = matches!(app_config.app.access_mode, Some(AppAccessMode::Accounts));
    let fixture_user = build_fixture_user(&args);
    let fixture_active = fixture_user.is_some() && is_accounts_mode;

    if fixture_user.is_some() && !is_accounts_mode {
        output::warn(
            "--fixture-user was set but access_mode is not \"accounts\" — \
             the identity-header proxy only runs for accounts-mode apps. \
             Skipping proxy setup.",
        );
    }

    // Sort by name for deterministic ordering
    services.sort_by(|a, b| a.name.cmp(&b.name));

    // --- Check for port conflicts ---
    {
        let mut seen_ports: HashMap<u16, &str> = HashMap::new();
        for svc in &services {
            if let Some(existing) = seen_ports.get(&svc.port) {
                output::error(
                    &format!(
                        "Port conflict: services '{}' and '{}' both use port {}.",
                        existing, svc.name, svc.port
                    ),
                    &ErrorCode::InvalidProjectConfig,
                    Some("Each service must use a unique port."),
                );
                process::exit(1);
            }
            seen_ports.insert(svc.port, &svc.name);
        }
    }

    // --- Refuse ports another process already serves ---
    //
    // A leftover dev server would answer the printed URL with old code, and
    // Vite would silently move to the next port, leaving that URL dead.
    for svc in &services {
        if dev_proxy::connect_local(svc.port).is_ok() {
            output::error(
                &format!(
                    "Port {} for service '{}' is already in use by another process.",
                    svc.port, svc.name
                ),
                &ErrorCode::PortInUse,
                Some(&format!(
                    "Stop that process (find it with `lsof -i :{}`) or change port for [services.{}] in floo.app.toml.",
                    svc.port, svc.name
                )),
            );
            process::exit(1);
        }
    }

    // --- Dry run short-circuit ---
    //
    // Dry-run must NOT call create_dev_session. That endpoint has two real
    // side effects: (1) it registers a dev session row on the platform, and
    // (2) it returns managed-service credentials (DATABASE_URL, REDIS_URL, …).
    // Previously `floo dev --dry-run --json` did both — the returned env vars
    // then landed in stdout / agent logs. See feedback 6af7c0c2.
    //
    // Dry-run emits a plan describing which services WOULD start on which
    // ports, with no session, no env vars, and no child processes.
    if output::is_dry_run_mode() {
        let plan_services: Vec<serde_json::Value> = services
            .iter()
            .map(|svc| {
                serde_json::json!({
                    "name": svc.name,
                    "port": svc.port,
                    "url": format!("http://localhost:{}", svc.port),
                    "path": svc.path,
                    "dev_command": svc.dev_command,
                    "migrate_command": svc.migrate_command,
                })
            })
            .collect();
        let mut preview = format!(
            "Would start {} service(s) for '{app_name}':",
            services.len()
        );
        for svc in &services {
            preview.push_str(&format!(
                "\n    {} on http://localhost:{}",
                svc.name, svc.port
            ));
        }
        if !skipped_external.is_empty() {
            preview.push_str(&format!(
                "\nSkipping external service(s): {}",
                skipped_external.join(", ")
            ));
        }
        output::dry_run_preview(
            &preview,
            serde_json::json!({
                "action": "start_dev_session",
                "app": app_name,
                "services": plan_services,
                "skipped_external": skipped_external,
            }),
        );
        return;
    }

    // --- Create dev session via API ---
    let api_services: Vec<crate::api_types::DevSessionService> = services
        .iter()
        .map(|s| crate::api_types::DevSessionService {
            name: s.name.clone(),
            port: Some(s.port),
            managed: s.local_env.managed.clone(),
        })
        .collect();

    let spinner = output::Spinner::new("Creating dev session...");
    let session = match client.create_dev_session(&app_id, &api_services) {
        Ok(s) => {
            spinner.finish();
            s
        }
        Err(e) => {
            spinner.finish();
            output::error(
                &format!("Failed to create dev session: {}", e.message),
                &ErrorCode::from_api(&e.code),
                None,
            );
            process::exit(1);
        }
    };

    let session_id = session.session_id.clone();

    // Validate every service before readiness probes, proxies, migrations, or children.
    for svc in &mut services {
        if let Err(e) = svc.local_env.merge(&svc.name, &session, Some(svc.port)) {
            cleanup_session(&client, &app_id, &session_id);
            output::error(&e.message, &e.code, e.suggestion.as_deref());
            process::exit(1);
        }
    }

    let managed_without_credentials = managed_without_credentials(
        &project_config::discover_managed_services(&resolved),
        &session,
    );

    // --- Confirm Postgres reachability before handing off ---
    //
    // `postgres_authorized` means the API's Cloud SQL patch was ACCEPTED, not
    // that the rule is in effect (Cloud SQL applies it asynchronously). Starting
    // the developer's services now would race that apply and surface as a
    // connection refused/timeout inside their app. So we ask the only
    // authoritative source: can this machine open a socket to the instance?
    //
    // Runs outside the human-only block below because JSON mode reports it too.
    let postgres_ready = if session.postgres_authorized {
        let spinner = if output::is_json_mode() {
            None
        } else {
            Some(output::Spinner::new(
                "Waiting for Postgres authorization to take effect...",
            ))
        };
        let outcome =
            crate::postgres_ready::verify(&session.services, crate::postgres_ready::DEFAULT_BUDGET);
        if let Some(s) = spinner {
            s.finish();
        }
        outcome
    } else {
        None
    };

    // --- Print status messages (human only) ---
    // `output::info` in JSON mode writes {"success":true,"data":null} to
    // stdout; unguarded, these status lines would emit stray JSON objects
    // before the real payload and break single-object parsing (run.rs already
    // gates its identical block; this brings dev in line).
    if !output::is_json_mode() {
        output::info(
            &format!("Dev session started for {} ({})", app_name, session_id),
            None,
        );

        match &postgres_ready {
            Some(crate::postgres_ready::Readiness::Authorized { waited }) => {
                output::info(
                    &format!(
                        "  Postgres: your IP is authorized for direct connections (verified in {:.0}s)",
                        waited.as_secs_f32()
                    ),
                    None,
                );
            }
            Some(crate::postgres_ready::Readiness::TimedOut { waited }) => {
                output::warn(&format!(
                    "  Postgres: authorization was accepted but the database was still \
unreachable after {:.0}s. Starting anyway — direct connections may fail until \
the database finishes applying it.",
                    waited.as_secs_f32()
                ));
            }
            // Accepted, but the session carries no direct-Postgres endpoint to
            // probe (no managed Postgres, or no rewrite). Nothing to claim.
            None if session.postgres_authorized => {
                output::info(
                    "  Postgres: your IP is authorized for direct connections",
                    None,
                );
            }
            None => {}
        }

        if !session.withheld_secret_keys.is_empty() {
            output::info(
                &format!(
                    "  Write-only secrets withheld (floo never returns their values): {}",
                    session.withheld_secret_keys.join(", ")
                ),
                None,
            );
            output::info(
                "  Set them in your local shell if the app needs them.",
                None,
            );
        }

        for (handle, key) in &managed_without_credentials {
            output::warn(&format!(
                "floo.app.toml declares {handle}, but no local service got {key}. \
Managed services are created on the first `floo deploy`: run it once, then restart floo dev. \
If {handle} already exists, attach it with [services.<name>.env] managed = [\"{handle}\"]."
            ));
        }

        // Check if redis env vars were provided for any service
        let has_redis = session
            .services
            .values()
            .any(|env_map| env_map.keys().any(|k| k.starts_with("REDIS_")));
        if has_redis {
            output::info("  Redis: connection env vars injected", None);
        }
    }

    // --- Start local proxies: fixture-user headers and/or User accounts sign-in ---
    //
    // Started BEFORE the table is printed so the auth-proxied URL is known.
    // Started BEFORE child processes so the proxy port is bound by the time
    // the user copies the URL — the upstream connection will fail until the
    // dev_command actually listens, but the bind itself succeeds immediately.
    let mut proxy_ports: HashMap<String, u16> = HashMap::new();
    let role = dev_proxy::ProxyRole {
        user: fixture_active.then(|| fixture_user.clone()).flatten(),
        // A User accounts app gets FLOO_AUTH_URL; its /api/auth goes to dev's service.
        sign_in: session
            .services
            .values()
            .find_map(|env| env.get("FLOO_AUTH_URL").cloned()),
    };
    if let Some(user) = &role.user {
        output::info(
            &format!(
                "  Identity headers: injecting X-Floo-User-* as {} on accounts-mode services",
                user.email
            ),
            None,
        );
    }
    if let Some(sign_in) = &role.sign_in {
        output::info(
            &format!("  User accounts: the proxied URL forwards sign-in to {sign_in}"),
            None,
        );
    }
    if role.user.is_some() || role.sign_in.is_some() {
        for svc in &services {
            match dev_proxy::start_proxy(0, svc.port, role.clone()) {
                Ok((_handle, bound_port)) => {
                    proxy_ports.insert(svc.name.clone(), bound_port);
                }
                Err(e) => {
                    output::warn(&format!(
                        "Failed to start the local proxy for '{}': {e}. \
                         The raw service URL still works, without X-Floo-User-* \
                         headers or sign-in.",
                        svc.name
                    ));
                }
            }
        }
    }

    // --- Print service URL table ---
    let headers: &[&str] = if proxy_ports.is_empty() {
        &["Service", "Port", "URL"]
    } else {
        &["Service", "Port", "URL", "Auth-proxied URL"]
    };
    let rows: Vec<Vec<String>> = services
        .iter()
        .map(|svc| {
            let raw_url = format!("http://localhost:{}", svc.port);
            let mut row = vec![svc.name.clone(), svc.port.to_string(), raw_url];
            if !proxy_ports.is_empty() {
                let auth_cell = match proxy_ports.get(&svc.name) {
                    Some(p) => format!("http://localhost:{p}"),
                    None => String::from("—"),
                };
                row.push(auth_cell);
            }
            row
        })
        .collect();

    if output::is_json_mode() {
        let json_services: Vec<serde_json::Value> = services
            .iter()
            .map(|svc| {
                let env_vars = session.services.get(&svc.name).cloned().unwrap_or_default();
                let auth_url = proxy_ports
                    .get(&svc.name)
                    .map(|p| format!("http://localhost:{p}"));
                serde_json::json!({
                    "name": svc.name,
                    "port": svc.port,
                    "url": format!("http://localhost:{}", svc.port),
                    "auth_proxied_url": auth_url,
                    "env_vars": env_vars,
                })
            })
            .collect();
        output::print_json(&serde_json::json!({
            "success": true,
            "data": {
                "session_id": session_id,
                "app": app_name,
                "postgres_authorized": session.postgres_authorized,
                // Whether a TCP connection to Postgres actually succeeded.
                // `postgres_authorized` only says the Cloud SQL patch was accepted;
                // this says the rule is in effect. null when there was nothing to
                // verify (no direct-Postgres endpoint in this session).
                "postgres_reachable": match &postgres_ready {
                    Some(crate::postgres_ready::Readiness::Authorized { .. }) => serde_json::Value::Bool(true),
                    Some(crate::postgres_ready::Readiness::TimedOut { .. }) => serde_json::Value::Bool(false),
                    None => serde_json::Value::Null,
                },
                "withheld_secret_keys": session.withheld_secret_keys,
                // Declared in floo.app.toml but no service got its credentials:
                // not provisioned yet (first deploy creates it) or not attached.
                "managed_without_credentials": managed_without_credentials
                    .iter()
                    .map(|(handle, _)| handle)
                    .collect::<Vec<_>>(),
                "services": json_services,
            }
        }));
    } else {
        output::table(headers, &rows, None);
        eprintln!();
    }

    // --- Set up signal handling ---
    let shutdown = Arc::new(AtomicBool::new(false));
    {
        let shutdown_flag = Arc::clone(&shutdown);
        // Install a SIGINT (Ctrl+C) handler
        #[cfg(unix)]
        unsafe {
            libc::signal(
                libc::SIGINT,
                signal_handler as *const () as libc::sighandler_t,
            );
            libc::signal(
                libc::SIGTERM,
                signal_handler as *const () as libc::sighandler_t,
            );
        }
        SHUTDOWN_FLAG.store(0, Ordering::SeqCst);

        // On non-Unix, set the flag immediately on Ctrl+C via process exit
        // (Windows doesn't support libc signals; processes get killed directly)
        #[cfg(not(unix))]
        {
            // Just set the flag after a brief delay if the process is still alive
            let sf = Arc::clone(&shutdown_flag);
            thread::spawn(move || {
                // On Windows, rely on the process being killed externally
                loop {
                    thread::sleep(Duration::from_millis(500));
                    if sf.load(Ordering::Relaxed) {
                        break;
                    }
                }
            });
        }

        // Spawn a thread to watch for the signal and set our Arc flag
        #[cfg(unix)]
        thread::spawn(move || loop {
            if SHUTDOWN_FLAG.load(Ordering::SeqCst) != 0 {
                shutdown_flag.store(true, Ordering::Relaxed);
                break;
            }
            thread::sleep(Duration::from_millis(100));
        });
    }

    // --- Spawn child processes ---
    let mut children: Vec<(String, Child)> = Vec::new();

    for (idx, svc) in services.iter().enumerate() {
        let working_dir = resolved.config_dir.join(&svc.path);

        if !working_dir.exists() {
            output::error(
                &format!("Service '{}' path '{}' does not exist.", svc.name, svc.path),
                &ErrorCode::InvalidPath,
                Some("Check the 'path' value in floo.app.toml."),
            );
            // Kill already-spawned children before exiting
            cleanup_children(&mut children);
            cleanup_session(&client, &app_id, &session_id);
            process::exit(1);
        }

        let env_vars = svc.local_env.vars();

        // Run migrate_command before starting the service, if configured
        if let Some(ref migrate_cmd) = svc.migrate_command {
            output::info(&format!("  Running migrations for {}...", svc.name), None);
            let migrate_status = match Command::new("sh")
                .arg("-c")
                .arg(migrate_cmd)
                .current_dir(&working_dir)
                .envs(env_vars)
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
            {
                Ok(s) => s,
                Err(e) => {
                    output::error(
                        &format!("Failed to run migrate_command for '{}': {e}", svc.name),
                        &ErrorCode::InternalError,
                        Some(&format!("Command: {migrate_cmd}")),
                    );
                    cleanup_children(&mut children);
                    cleanup_session(&client, &app_id, &session_id);
                    process::exit(1);
                }
            };
            if !migrate_status.success() {
                output::warn(&format!(
                    "Migration for '{}' exited with code {} — continuing anyway.",
                    svc.name,
                    migrate_status.code().unwrap_or(-1)
                ));
            }
        }

        let child = match Command::new("sh")
            .arg("-c")
            .arg(&svc.dev_command)
            .current_dir(&working_dir)
            .envs(env_vars)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                output::error(
                    &format!("Failed to start service '{}': {e}", svc.name),
                    &ErrorCode::InternalError,
                    Some(&format!("Command: {}", svc.dev_command)),
                );
                cleanup_children(&mut children);
                cleanup_session(&client, &app_id, &session_id);
                process::exit(1);
            }
        };

        if !output::is_json_mode() {
            let prefix = format!("[{}]", svc.name);
            let colored = color_service_prefix(&prefix, idx);
            eprintln!("{colored} started (pid {})", child.id());
        }

        children.push((svc.name.clone(), child));
    }

    // --- Multiplex stdout/stderr from children ---
    let mut reader_handles: Vec<thread::JoinHandle<()>> = Vec::new();

    // We need to take ownership of the piped streams before the main loop
    // Use indices matching children vec for color assignment
    let mut child_entries: Vec<(String, Child)> = Vec::new();
    std::mem::swap(&mut children, &mut child_entries);

    for (idx, (name, mut child)) in child_entries.into_iter().enumerate() {
        let prefix = format!("[{}]", name);

        // Spawn stdout reader
        if let Some(stdout) = child.stdout.take() {
            let shutdown_ref = Arc::clone(&shutdown);
            let pfx = prefix.clone();
            let color_idx = idx;
            let json_mode = output::is_json_mode();
            let svc_name = name.clone();
            reader_handles.push(thread::spawn(move || {
                let reader = std::io::BufReader::new(stdout);
                for line in reader.lines() {
                    if shutdown_ref.load(Ordering::Relaxed) {
                        break;
                    }
                    match line {
                        Ok(text) => {
                            if json_mode {
                                output::print_json(&serde_json::json!({
                                    "event": "log",
                                    "service": svc_name,
                                    "stream": "stdout",
                                    "line": text,
                                }));
                            } else {
                                let colored_pfx = color_service_prefix(&pfx, color_idx);
                                eprintln!("{colored_pfx} {text}");
                            }
                        }
                        Err(_) => break,
                    }
                }
            }));
        }

        // Spawn stderr reader
        if let Some(stderr) = child.stderr.take() {
            let shutdown_ref = Arc::clone(&shutdown);
            let pfx = prefix.clone();
            let color_idx = idx;
            let json_mode = output::is_json_mode();
            let svc_name = name.clone();
            reader_handles.push(thread::spawn(move || {
                let reader = std::io::BufReader::new(stderr);
                for line in reader.lines() {
                    if shutdown_ref.load(Ordering::Relaxed) {
                        break;
                    }
                    match line {
                        Ok(text) => {
                            if json_mode {
                                output::print_json(&serde_json::json!({
                                    "event": "log",
                                    "service": svc_name,
                                    "stream": "stderr",
                                    "line": text,
                                }));
                            } else {
                                let colored_pfx = color_service_prefix(&pfx, color_idx);
                                eprintln!("{colored_pfx} {text}");
                            }
                        }
                        Err(_) => break,
                    }
                }
            }));
        }

        children.push((name, child));
    }

    // --- Wait for shutdown signal or all children to exit ---
    loop {
        if shutdown.load(Ordering::Relaxed) {
            if !output::is_json_mode() {
                eprintln!();
                eprintln!("{}", "Shutting down...".dimmed());
            }
            break;
        }

        // Check if any child has exited
        let mut all_exited = true;
        for (name, child) in &mut children {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success()
                        && !shutdown.load(Ordering::Relaxed)
                        && !output::is_json_mode()
                    {
                        eprintln!(
                            "{} Service '{}' exited with {}",
                            "Error:".red(),
                            name,
                            status
                        );
                    }
                }
                Ok(None) => {
                    all_exited = false;
                }
                Err(_) => {}
            }
        }

        if all_exited {
            break;
        }

        thread::sleep(Duration::from_millis(200));
    }

    // --- Cleanup ---
    cleanup_children(&mut children);

    // Wait for reader threads to finish
    for handle in reader_handles {
        let _ = handle.join();
    }

    cleanup_session(&client, &app_id, &session_id);

    if !output::is_json_mode() {
        output::info("Dev session ended.", None);
    } else {
        output::print_json(&serde_json::json!({
            "event": "session_ended",
            "session_id": session_id,
        }));
    }
}

/// Global flag set by the signal handler (must be static for the C signal handler).
static SHUTDOWN_FLAG: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Declared managed services whose primary env key reached no service, as
/// (attachment handle, missing key) pairs.
fn managed_without_credentials(
    declared: &[project_config::ManagedServiceDeclaration],
    session: &crate::api_types::DevSessionResponse,
) -> Vec<(String, String)> {
    declared
        .iter()
        .filter_map(|decl| {
            let handle = if decl.name == "default" {
                decl.service_type.clone()
            } else {
                format!("{}:{}", decl.service_type, decl.name)
            };
            let key = project_config::managed_env_attachment_keys(&handle)
                .into_iter()
                .next()?;
            (!session.services.values().any(|env| env.contains_key(&key))).then_some((handle, key))
        })
        .collect()
}

#[cfg(unix)]
extern "C" fn signal_handler(_sig: libc::c_int) {
    SHUTDOWN_FLAG.store(1, Ordering::SeqCst);
}

fn cleanup_children(children: &mut [(String, Child)]) {
    // Send SIGTERM (Unix) or kill (Windows) to all children
    for (name, child) in children.iter_mut() {
        #[cfg(unix)]
        unsafe {
            libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
        }
        #[cfg(not(unix))]
        {
            let _ = child.kill();
        }
        if !output::is_json_mode() {
            let prefix = format!("[{}]", name);
            eprintln!("{} shutting down", prefix.dimmed());
        }
    }

    // Wait up to 5 seconds for graceful exit
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let mut all_done = true;
        for (_, child) in children.iter_mut() {
            match child.try_wait() {
                Ok(Some(_)) => {}
                _ => {
                    all_done = false;
                }
            }
        }
        if all_done || std::time::Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }

    // Force-kill any remaining
    for (name, child) in children.iter_mut() {
        match child.try_wait() {
            Ok(Some(_)) => {}
            _ => {
                if !output::is_json_mode() {
                    let prefix = format!("[{}]", name);
                    eprintln!("{} force killing", prefix.dimmed());
                }
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

pub(super) fn cleanup_session(
    client: &crate::api_client::FlooClient,
    app_id: &str,
    session_id: &str,
) {
    if let Err(e) = client.delete_dev_session(app_id, session_id) {
        if !output::is_json_mode() {
            eprintln!(
                "{} Failed to delete dev session: {}",
                "Warning:".yellow(),
                e.message
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::managed_without_credentials;
    use crate::project_config::{self, AppServiceEntry, AppServiceType};

    fn entry_with(repo: Option<&str>, dev_command: Option<&str>) -> AppServiceEntry {
        AppServiceEntry {
            service_type: AppServiceType::Web,
            path: Some(".".into()),
            dockerfile: None,
            repo: repo.map(String::from),
            port: Some(3000),
            ingress: None,
            env_file: None,
            cpu: None,
            resources: None,
            memory: None,
            max_instances: None,
            max_request_body_mb: None,
            request_timeout_seconds: None,
            min_instances: None,
            instances: None,
            dev_command: dev_command.map(String::from),
            migrate_command: None,
            command: None,
            env: None,
        }
    }

    /// Mirror of the partition logic in `dev()` so we can assert the rule
    /// without spinning up subprocesses. If the dev() loop changes, update
    /// both this helper and the call sites.
    fn classify(entry: &AppServiceEntry) -> &'static str {
        match entry.dev_command {
            Some(_) => "runnable",
            None if entry.repo.is_some() => "skipped_external",
            None => "missing",
        }
    }

    #[test]
    fn managed_without_credentials_names_declared_services_no_service_received() {
        let declared: Vec<project_config::ManagedServiceDeclaration> = [
            ("postgres", "default"),
            ("redis", "cache"),
            ("storage", "default"),
        ]
        .into_iter()
        .map(|(kind, name)| project_config::ManagedServiceDeclaration {
            service_type: kind.into(),
            name: name.into(),
            tier: None,
            engine: None,
        })
        .collect();
        let session = crate::api_types::DevSessionResponse {
            session_id: "s".into(),
            services: HashMap::from([
                (
                    "web".into(),
                    HashMap::from([("REDIS_URL_CACHE".into(), "redis://".into())]),
                ),
                ("worker".into(), HashMap::new()),
            ]),
            postgres_authorized: false,
            withheld_secret_keys: Vec::new(),
        };
        assert_eq!(
            managed_without_credentials(&declared, &session),
            vec![
                ("postgres".to_string(), "DATABASE_URL".to_string()),
                ("storage".to_string(), "STORAGE_BUCKET".to_string()),
            ]
        );
    }

    #[test]
    fn external_repo_without_dev_command_is_skipped_not_an_error() {
        // Regression test for: floo-crm fixture service had `repo = ...` and
        // no dev_command, which hard-failed `floo dev` for the entire app.
        let entry = entry_with(Some("getfloo/floo-crm-fixture"), None);
        assert_eq!(classify(&entry), "skipped_external");
    }

    #[test]
    fn local_service_without_dev_command_is_a_hard_error() {
        let entry = entry_with(None, None);
        assert_eq!(classify(&entry), "missing");
    }

    #[test]
    fn local_service_with_dev_command_is_runnable() {
        let entry = entry_with(None, Some("npm run dev"));
        assert_eq!(classify(&entry), "runnable");
    }

    #[test]
    fn external_service_with_dev_command_still_runs() {
        // If the user explicitly opts into running an external-repo service
        // locally by providing a dev_command, respect it.
        let entry = entry_with(Some("getfloo/other"), Some("./run.sh"));
        assert_eq!(classify(&entry), "runnable");
    }
}
