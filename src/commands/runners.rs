//! `floo runners`: run a GitHub account's Actions jobs in this org's sandboxes.
//!
//! `floo runners connect` opens the link that installs the floo Runners GitHub App
//! and binds the account to the current org; then a job that sets
//! `runs-on: floo-2vcpu-ubuntu-2404` runs in a fresh sandbox and bills as one.

use std::process;

use serde_json::Value;

use crate::errors::ErrorCode;
use crate::output;

fn fail(e: crate::errors::FlooApiError) -> ! {
    let suggestion = match e.code.as_str() {
        "GITHUB_RUNNERS_NOT_AVAILABLE" => Some("Runners are sandboxes: they need Pro or up."),
        _ => None,
    };
    output::error(&e.message, &ErrorCode::from_api(&e.code), suggestion);
    process::exit(1);
}

fn labels(runners: &Value) -> Vec<String> {
    runners["labels"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|label| label.as_str().map(str::to_string))
        .collect()
}

/// Ask for a connect link and open it; in JSON mode, print it for the caller to open.
pub fn connect(app: Option<&str>) {
    super::require_auth();
    let client = super::init_client(None);
    let link = client
        .connect_github_runners(app)
        .unwrap_or_else(|e| fail(e));
    let url = link["url"].as_str().unwrap_or_default().to_string();
    if output::is_json_mode() {
        output::success("", Some(serde_json::json!({ "url": url })));
        return;
    }
    output::info(
        "Opening GitHub: install floo Runners on an account you administer, then confirm the floo org.",
        None,
    );
    if open::that(&url).is_err() {
        output::warn(&format!("Open this URL manually: {url}"));
    }
    output::info(
        "Then set `runs-on: floo-2vcpu-ubuntu-2404` on a job. `floo runners list` shows what is connected.",
        None,
    );
}

/// List the GitHub accounts connected to this org, and the labels a job may ask for.
pub fn list() {
    super::require_auth();
    let client = super::init_client(None);
    let runners = client.list_github_runners().unwrap_or_else(|e| fail(e));
    if output::is_json_mode() {
        output::success("", Some(runners));
        return;
    }
    let rows: Vec<Vec<String>> = runners["connections"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|c| {
            vec![
                c["account_login"].as_str().unwrap_or_default().to_string(),
                c["app"].as_str().unwrap_or_default().to_string(),
                c["bound_at"].as_str().unwrap_or_default().to_string(),
            ]
        })
        .collect();
    if rows.is_empty() {
        output::info(
            "No GitHub account is connected. Run `floo runners connect`.",
            None,
        );
    } else {
        output::table(&["ACCOUNT", "APP", "CONNECTED"], &rows, None);
    }
    output::info(&format!("Labels: {}", labels(&runners).join(", ")), None);
}
