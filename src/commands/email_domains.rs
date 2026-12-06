//! `floo email-domains`: the org's own domains its apps send email from.
//!
//! An org admin adds a domain, publishes the DNS records floo prints, then runs
//! `floo email-domains verify`. Once verified, an app whose floo.app.toml sets
//! `[managed.<db>.users] email_from` sends its sign-in codes from that address.

use std::process;

use serde_json::Value;

use crate::confirm::{confirm_tier2, ConfirmOutcome};
use crate::errors::ErrorCode;
use crate::output;

fn fail(e: crate::errors::FlooApiError) -> ! {
    output::error(&e.message, &ErrorCode::from_api(&e.code), None);
    process::exit(1);
}

fn text(value: &Value, key: &str) -> String {
    match &value[key] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Print one domain's state and, until it is verified, the records to publish.
fn print_domain(domain: &Value) {
    let name = text(domain, "name");
    let status = text(domain, "status");
    output::info(&format!("{name}: {status}"), None);
    if status == "verified" {
        return;
    }
    let rows: Vec<Vec<String>> = domain["records"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|record| {
            let host = text(record, "name");
            vec![
                text(record, "type"),
                format!("{host}.{name}"),
                text(record, "value"),
                text(record, "priority"),
                text(record, "status"),
            ]
        })
        .collect();
    output::table(
        &["TYPE", "NAME", "VALUE", "PRIORITY", "STATUS"],
        &rows,
        None,
    );
}

/// Add a domain and print the DNS records it needs.
pub fn add(name: &str) {
    super::require_auth();
    let client = super::init_client(None);
    let domain = client.add_email_domain(name).unwrap_or_else(|e| fail(e));
    if output::is_json_mode() {
        output::success("Email domain added.", Some(domain));
        return;
    }
    print_domain(&domain);
    if text(&domain, "status") != "verified" {
        output::info(
            &format!(
                "Add these records where {name}'s DNS is hosted, then run `floo email-domains verify {name}`."
            ),
            None,
        );
    }
}

/// List the org's email domains.
pub fn list() {
    super::require_auth();
    let client = super::init_client(None);
    let result = client.list_email_domains().unwrap_or_else(|e| fail(e));
    if output::is_json_mode() {
        output::success("Email domains retrieved.", Some(result));
        return;
    }
    let domains = result["domains"].as_array().cloned().unwrap_or_default();
    if domains.is_empty() {
        output::info(
            "No email domains. Add one with `floo email-domains add <domain>`.",
            None,
        );
    }
    for domain in &domains {
        print_domain(domain);
    }
}

/// Ask floo to check the domain's DNS records now.
pub fn verify(name: &str) {
    super::require_auth();
    let client = super::init_client(None);
    let domain = client.verify_email_domain(name).unwrap_or_else(|e| fail(e));
    if output::is_json_mode() {
        output::success("Email domain checked.", Some(domain));
        return;
    }
    print_domain(&domain);
    if text(&domain, "status") == "verified" {
        output::success(
            &format!("{name} is verified. Apps whose email_from is on it now send from it."),
            None,
        );
    } else {
        output::info(
            "DNS changes can take a few minutes to be seen. Run this again in a while.",
            None,
        );
    }
}

/// Remove a domain; its apps go back to floo's sender.
pub fn remove(name: &str, yes: bool) {
    super::require_auth();
    match confirm_tier2("Remove email domain", name, yes) {
        ConfirmOutcome::Proceed => {}
        ConfirmOutcome::Aborted => {
            if output::is_json_mode() {
                output::success("Cancelled.", Some(serde_json::json!({"cancelled": true})));
            } else {
                output::info("Cancelled.", None);
            }
            process::exit(0);
        }
        ConfirmOutcome::Refused { suggestion } => {
            crate::confirm::exit_refused(
                &format!("Refusing to remove email domain {name} without explicit confirmation."),
                &suggestion,
            );
        }
    }
    let client = super::init_client(None);
    client.remove_email_domain(name).unwrap_or_else(|e| fail(e));
    output::success(
        &format!("Removed {name}. Apps that sent from it now send from noreply@auth.getfloo.app."),
        Some(serde_json::json!({"removed": name})),
    );
}
