//! `floo db branch`, `floo db restore --new` and `floo db copies`: a floo
//! Postgres database copied, as it is now or as it was at an earlier time,
//! into a new database beside the original, which keeps running and is never
//! changed.

use std::process;

use chrono::{SecondsFormat, Utc};
use serde_json::Value;

use super::db::{exit_with, resolve_postgres, restore_time};
use crate::errors::ErrorCode;
use crate::output;

fn api_failed(e: &crate::errors::FlooApiError) -> ! {
    output::error(&e.message, &ErrorCode::from_api(&e.code), None);
    process::exit(1);
}

fn field<'a>(copy: &'a Value, name: &str) -> &'a str {
    copy.get(name).and_then(Value::as_str).unwrap_or("-")
}

/// Restore the environment's database, as it was at `to`, into a new one.
pub fn restore_new(app_flag: Option<&str>, name: Option<&str>, environment: &str, to: &str) {
    let at = match restore_time(to, Utc::now()) {
        Ok(at) => at.to_rfc3339_opts(SecondsFormat::Secs, true),
        Err(e) => exit_with(&e),
    };
    if output::is_dry_run_mode() {
        output::dry_run_preview(
            &format!(
                "Would restore the {environment} database, as it was at {at}, into a new database. The original would keep running unchanged."
            ),
            serde_json::json!({
                "action": "db_restore_new",
                "app": app_flag,
                "env": environment,
                "to": at,
                "destructive": false,
            }),
        );
        return;
    }

    made(app_flag, name, environment, Some(&at));
}

/// Copy the environment's database, as it is now, into a new one: a branch.
pub fn branch(app_flag: Option<&str>, name: Option<&str>, environment: &str) {
    if output::is_dry_run_mode() {
        output::dry_run_preview(
            &format!(
                "Would copy the {environment} database, as it is now, into a new database. The original would keep running unchanged."
            ),
            serde_json::json!({
                "action": "db_branch",
                "app": app_flag,
                "env": environment,
                "destructive": false,
            }),
        );
        return;
    }
    made(app_flag, name, environment, None);
}

/// Make the copy (as it was at `at`, or as it is now) and print its connection string once.
fn made(app_flag: Option<&str>, name: Option<&str>, environment: &str, at: Option<&str>) {
    super::require_auth();
    let client = super::init_client(None);
    let (app_id, app_name) = super::resolve_app_from_config(&client, app_flag);
    let service = resolve_postgres(&client, &app_id, &app_name, name);
    if !output::is_json_mode() {
        let doing = match at {
            Some(at) => format!(
                "Restoring the {environment} database of '{app_name}', as it was at {at}, into a new database. This can take a few minutes..."
            ),
            None => format!(
                "Copying the {environment} database of '{app_name}', as it is now, into a new database..."
            ),
        };
        output::info(&doing, None);
    }
    let copy = client
        .create_postgres_copy(&app_id, &service.id, environment, at)
        .unwrap_or_else(|e| api_failed(&e));
    let id = field(&copy, "id");
    if output::is_json_mode() {
        output::success("Copy made.", Some(copy.clone()));
        return;
    }
    output::success(
        &format!(
            "Copy {id} holds the {environment} database as it was at {}. It ends at {} unless you delete it first.",
            field(&copy, "restored_to"),
            field(&copy, "expires_at"),
        ),
        None,
    );
    output::info(
        "Its connection string, shown only now (the original's is unchanged):",
        None,
    );
    output::raw_value(field(&copy, "database_url"));
    output::info(
        &format!("Delete it when done: floo db copies delete {id} --app {app_name} --yes"),
        None,
    );
}

/// List the database's running copies.
pub fn list(app_flag: Option<&str>, name: Option<&str>) {
    super::require_auth();
    let client = super::init_client(None);
    let (app_id, app_name) = super::resolve_app_from_config(&client, app_flag);
    let service = resolve_postgres(&client, &app_id, &app_name, name);
    let listed = client
        .list_postgres_copies(&app_id, &service.id)
        .unwrap_or_else(|e| api_failed(&e));
    let copies = listed
        .get("copies")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if copies.is_empty() && !output::is_json_mode() {
        output::info(
            &format!("'{app_name}' has no running database copies."),
            None,
        );
        return;
    }
    let rows: Vec<Vec<String>> = copies
        .iter()
        .map(|c| {
            ["id", "env", "restored_to", "expires_at"]
                .iter()
                .map(|f| field(c, f).to_string())
                .collect()
        })
        .collect();
    output::table(&["ID", "FROM", "AS OF", "ENDS"], &rows, Some(listed));
}

/// End a copy and delete its data. The original is not touched.
pub fn delete(app_flag: Option<&str>, name: Option<&str>, copy_id: &str, yes: bool) {
    use crate::confirm::{confirm_tier2, ConfirmOutcome};

    super::require_auth();
    let client = super::init_client(None);
    let (app_id, app_name) = super::resolve_app_from_config(&client, app_flag);
    let service = resolve_postgres(&client, &app_id, &app_name, name);
    match confirm_tier2(
        "Delete",
        &format!("database copy {copy_id} of '{app_name}'"),
        yes,
    ) {
        ConfirmOutcome::Proceed => {}
        ConfirmOutcome::Aborted => {
            output::info("Cancelled.", Some(serde_json::json!({"cancelled": true})));
            process::exit(0);
        }
        ConfirmOutcome::Refused { suggestion } => crate::confirm::exit_refused(
            &format!("Refusing to delete database copy {copy_id} without confirmation."),
            &suggestion,
        ),
    }
    if let Err(e) = client.delete_postgres_copy(&app_id, &service.id, copy_id) {
        api_failed(&e);
    }
    output::success(
        &format!("Deleted database copy {copy_id}. The original is unchanged."),
        Some(serde_json::json!({"deleted": copy_id})),
    );
}
