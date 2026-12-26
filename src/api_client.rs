use std::time::Duration;

use reqwest::blocking::Client;
use serde_json::Value;

use crate::api_types::*;
use crate::config::{load_config, FlooConfig};
use crate::errors::FlooApiError;

/// How `env set` asks the API to store a variable. A field left at its
/// default (None, no hosts) keeps what the API decides or has stored.
#[derive(Clone, Copy, Default)]
pub struct EnvVarStorage<'a> {
    /// Secret or config; None lets the API choose for a new key.
    pub is_secret: Option<bool>,
    /// Hosts a sandbox may send the secret to.
    pub allowed_hosts: &'a [String],
}

pub struct FlooClient {
    client: Client,
    base_url: String,
    api_key: Option<String>,
    default_org: Option<String>,
}

/// The machine's IANA time zone, e.g. America/Chicago. The API keeps it with the user's
/// location when the call comes from their own network, not from a cloud machine.
fn timezone_header() -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    let zone = iana_time_zone::get_timezone().ok();
    if let Some(value) = zone.and_then(|z| reqwest::header::HeaderValue::from_str(&z).ok()) {
        headers.insert("X-Floo-Timezone", value);
    }
    headers
}

/// Whether `app` is on the source a create asked for: same kind, and same repo when one was named.
fn made_from(app: &App, source: &Value) -> bool {
    let Some(made) = &app.source else {
        return false;
    };
    let repo = source.get("repo").and_then(Value::as_str);
    source.get("kind").and_then(Value::as_str) == Some(made.kind.as_str())
        && repo.is_none_or(|repo| made.repo.as_deref() == Some(repo))
}

/// The longest `floo sandboxes create` waits: an image's first build, under the API's own limit.
const SANDBOX_CREATE_WAIT: Duration = Duration::from_secs(26 * 60);
/// An app create waits on GitHub making its repository, up to the API's 30 s for a template.
const APP_CREATE_WAIT: Duration = Duration::from_secs(120);
/// A managed service is made inside the request, within the API's 300 s provisioning deadline
/// (a Postgres took 31-73 s in prod's load test, 2026-12-16, past the client's default 30 s).
const MANAGED_SERVICE_CREATE_WAIT: Duration = Duration::from_secs(330);
/// A copy restores within 15 minutes on the API, after its database's log is carried.
const POSTGRES_COPY_WAIT: Duration = Duration::from_secs(30 * 60);

impl FlooClient {
    pub fn new(config: Option<FlooConfig>) -> Result<Self, FlooApiError> {
        let config = config.unwrap_or_else(load_config);
        let client = Client::builder()
            .user_agent(crate::constants::USER_AGENT)
            .default_headers(timezone_header())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| {
                FlooApiError::new(
                    0,
                    "CLIENT_INIT_FAILED",
                    format!("Failed to initialize HTTP client: {e}"),
                )
            })?;

        Ok(Self {
            client,
            base_url: config.api_url.clone(),
            api_key: config.api_key.clone(),
            default_org: crate::config::org_for_this_command()
                .map(str::to_string)
                .or(config.default_org),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    fn auth_header(&self) -> Option<String> {
        self.api_key.as_ref().map(|k| format!("Bearer {k}"))
    }

    /// Apply auth and org headers to a request builder.
    fn apply_headers(
        &self,
        mut req: reqwest::blocking::RequestBuilder,
    ) -> reqwest::blocking::RequestBuilder {
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", auth);
        }
        if let Some(org_id) = &self.default_org {
            req = req.header("X-Floo-Org-Id", org_id);
        }
        req
    }

    fn handle_error(&self, response: reqwest::blocking::Response) -> FlooApiError {
        let status = response.status().as_u16();
        let text = response.text().unwrap_or_default();
        let (code, message, extra) = if let Ok(body) = serde_json::from_str::<Value>(&text) {
            let detail = body.get("detail").unwrap_or(&body);
            if let Some(obj) = detail.as_object() {
                let code = obj
                    .get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("API_ERROR")
                    .to_string();
                let message = obj
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&text)
                    .to_string();
                // Capture any extra fields beyond code/message
                let mut extra_obj = obj.clone();
                extra_obj.remove("code");
                extra_obj.remove("message");
                let extra = if extra_obj.is_empty() {
                    None
                } else {
                    Some(Value::Object(extra_obj))
                };
                (code, message, extra)
            } else {
                (
                    "API_ERROR".to_string(),
                    detail.to_string().trim_matches('"').to_string(),
                    None,
                )
            }
        } else {
            ("API_ERROR".to_string(), text, None)
        };
        let mut err = FlooApiError::new(status, code, message);
        err.extra = extra;
        err
    }

    fn handle_response<T: serde::de::DeserializeOwned>(
        &self,
        response: reqwest::blocking::Response,
    ) -> Result<T, FlooApiError> {
        let status = response.status().as_u16();
        if status >= 400 {
            return Err(self.handle_error(response));
        }
        response.json::<T>().map_err(|e| {
            FlooApiError::new(
                status,
                "PARSE_ERROR",
                format!("Failed to parse response: {e}"),
            )
        })
    }

    fn handle_response_value(
        &self,
        response: reqwest::blocking::Response,
    ) -> Result<Value, FlooApiError> {
        self.handle_response(response)
    }

    fn get(&self, path: &str) -> Result<reqwest::blocking::Response, FlooApiError> {
        let req = self.apply_headers(self.client.get(self.url(path)));
        req.send()
            .map_err(|e| FlooApiError::new(0, "CONNECTION_ERROR", e.to_string()))
    }

    fn get_with_query(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<reqwest::blocking::Response, FlooApiError> {
        let req = self.apply_headers(self.client.get(self.url(path)).query(query));
        req.send()
            .map_err(|e| FlooApiError::new(0, "CONNECTION_ERROR", e.to_string()))
    }

    fn post_json(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<reqwest::blocking::Response, FlooApiError> {
        let req = self.apply_headers(self.client.post(self.url(path)).json(body));
        req.send()
            .map_err(|e| FlooApiError::new(0, "CONNECTION_ERROR", e.to_string()))
    }

    fn patch_json(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<reqwest::blocking::Response, FlooApiError> {
        let req = self.apply_headers(self.client.patch(self.url(path)).json(body));
        req.send()
            .map_err(|e| FlooApiError::new(0, "CONNECTION_ERROR", e.to_string()))
    }

    fn put_json(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<reqwest::blocking::Response, FlooApiError> {
        let req = self.apply_headers(self.client.put(self.url(path)).json(body));
        req.send()
            .map_err(|e| FlooApiError::new(0, "CONNECTION_ERROR", e.to_string()))
    }

    fn delete(&self, path: &str) -> Result<reqwest::blocking::Response, FlooApiError> {
        let req = self.apply_headers(self.client.delete(self.url(path)));
        req.send()
            .map_err(|e| FlooApiError::new(0, "CONNECTION_ERROR", e.to_string()))
    }

    // --- Auth ---

    /// Revoke the key this client signs in with. The API lists keys masked, so
    /// the key is found by the two ends it shows; false when no single key matches.
    pub fn revoke_own_api_key(&self) -> Result<bool, FlooApiError> {
        let key = self.api_key.as_deref().unwrap_or_default();
        let (Some(prefix), Some(suffix)) = (
            key.get(..9),
            key.len().checked_sub(4).and_then(|at| key.get(at..)),
        ) else {
            return Ok(false);
        };
        let listed: Value = self.handle_response(self.get("/v1/auth/api-keys")?)?;
        let own: Vec<&str> = listed["api_keys"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|k| k["key_prefix"] == prefix && k["key_suffix"] == suffix)
            .filter_map(|k| k["id"].as_str())
            .collect();
        let [id] = own.as_slice() else {
            return Ok(false);
        };
        let resp = self.delete(&format!("/v1/auth/api-keys/{id}"))?;
        if !resp.status().is_success() {
            self.handle_response_value(resp)?;
        }
        Ok(true)
    }

    pub fn device_authorize(&self) -> Result<DeviceAuthorizeResponse, FlooApiError> {
        let resp = self.post_json("/v1/auth/device", &serde_json::json!({}))?;
        self.handle_response(resp)
    }

    pub fn device_token(&self, device_code: &str) -> Result<AuthTokenResponse, FlooApiError> {
        let body = serde_json::json!({"device_code": device_code});
        let resp = self.post_json("/v1/auth/device/token", &body)?;
        let status = resp.status().as_u16();
        if status == 202 {
            let resp_body: Value = resp.json().map_err(|e| {
                FlooApiError::new(
                    500,
                    "PARSE_ERROR",
                    format!("Failed to parse 202 response: {e}"),
                )
            })?;
            let poll_status = resp_body
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("pending");
            let code = if poll_status == "slow_down" {
                "DEVICE_SLOW_DOWN"
            } else {
                "DEVICE_PENDING"
            };
            return Err(FlooApiError::new(
                202,
                code,
                format!("Authorization {poll_status}"),
            ));
        }
        self.handle_response(resp)
    }

    pub fn whoami(&self) -> Result<WhoamiResponse, FlooApiError> {
        let resp = self.get("/v1/auth/whoami")?;
        self.handle_response(resp)
    }

    pub fn update_profile(&self, name: &str) -> Result<ProfileResponse, FlooApiError> {
        let body = serde_json::json!({"name": name});
        let resp = self.patch_json("/v1/auth/me", &body)?;
        self.handle_response(resp)
    }

    // --- Deploy plan ---

    /// Ask where a deploy's code comes from. Read-only: nothing is created.
    pub fn plan_deploy(&self, body: &Value) -> Result<DeployPlan, FlooApiError> {
        let response = self.post_json("/v1/deploy/plan", body)?;
        self.handle_response(response)
    }

    /// Create an app with its code source in one call; a refused source creates nothing.
    ///
    /// A create the API may have finished without its answer arriving (the wait ran out,
    /// the connection dropped, a 5xx) is settled by looking the app up by name, so an
    /// app that was made from this source is never reported as a failed create.
    pub fn create_app_with_source(&self, name: &str, source: &Value) -> Result<App, FlooApiError> {
        let body = serde_json::json!({"name": name, "source": source});
        let request = self.client.post(self.url("/v1/apps")).json(&body);
        let created = self
            .send_waiting(request, APP_CREATE_WAIT)
            .and_then(|response| self.handle_response(response));
        match created {
            Err(error) if error.status_code == 0 || error.status_code >= 500 => {
                match crate::resolve::resolve_app(self, name) {
                    Ok(app) if made_from(&app, source) => Ok(app),
                    _ => Err(error),
                }
            }
            answered => answered,
        }
    }

    /// Make a GitHub repo the app's source; a hosted app moves to it.
    pub fn set_app_source(&self, app_id: &str, source: &Value) -> Result<Value, FlooApiError> {
        let response = self.put_json(&format!("/v1/apps/{app_id}/source"), source)?;
        self.handle_response(response)
    }

    // --- Hosted repositories ---

    pub fn project_git_token(&self, app_id: &str) -> Result<ProjectGitTokenResponse, FlooApiError> {
        let response = self.post_json(
            &format!("/v1/apps/{app_id}/git-token"),
            &serde_json::json!({}),
        )?;
        self.handle_response(response)
    }

    // --- Org ---

    pub fn list_orgs(&self) -> Result<ListOrgsResponse, FlooApiError> {
        let resp = self.get("/v1/orgs")?;
        self.handle_response(resp)
    }

    pub fn get_org_me(&self) -> Result<OrgResponse, FlooApiError> {
        let resp = self.get("/v1/orgs/me")?;
        self.handle_response(resp)
    }

    pub fn get_org(&self, org_id: &str) -> Result<OrgResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/orgs/{org_id}"))?;
        self.handle_response(resp)
    }

    pub fn list_members(&self, org_id: &str) -> Result<ListMembersResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/orgs/{org_id}/members"))?;
        self.handle_response(resp)
    }

    pub fn get_notification_preferences(
        &self,
    ) -> Result<NotificationPreferencesResponse, FlooApiError> {
        let resp = self.get("/v1/notification-preferences")?;
        self.handle_response(resp)
    }

    pub fn set_notification_preference(
        &self,
        category: &str,
        enabled: bool,
    ) -> Result<NotificationPreferencesResponse, FlooApiError> {
        let body = serde_json::json!({ "category": category, "enabled": enabled });
        let resp = self.patch_json("/v1/notification-preferences", &body)?;
        self.handle_response(resp)
    }

    pub fn list_github_runners(&self) -> Result<Value, FlooApiError> {
        let resp = self.get("/v1/orgs/github-runners")?;
        self.handle_response_value(resp)
    }

    pub fn connect_github_runners(&self, app: Option<&str>) -> Result<Value, FlooApiError> {
        let body = match app {
            Some(app) => serde_json::json!({ "app": app }),
            None => serde_json::json!({}),
        };
        let resp = self.post_json("/v1/orgs/github-runners/connect", &body)?;
        self.handle_response_value(resp)
    }

    pub fn list_email_domains(&self) -> Result<Value, FlooApiError> {
        let resp = self.get("/v1/orgs/email-domains")?;
        self.handle_response_value(resp)
    }

    pub fn add_email_domain(&self, name: &str) -> Result<Value, FlooApiError> {
        let body = serde_json::json!({ "name": name });
        let resp = self.post_json("/v1/orgs/email-domains", &body)?;
        self.handle_response_value(resp)
    }

    pub fn verify_email_domain(&self, name: &str) -> Result<Value, FlooApiError> {
        let path = format!("/v1/orgs/email-domains/{name}/verify");
        let resp = self.post_json(&path, &serde_json::json!({}))?;
        self.handle_response_value(resp)
    }

    pub fn remove_email_domain(&self, name: &str) -> Result<(), FlooApiError> {
        let resp = self.delete(&format!("/v1/orgs/email-domains/{name}"))?;
        if resp.status().is_success() {
            return Ok(());
        }
        self.handle_response_value(resp)?;
        Ok(())
    }

    pub fn update_member_role(
        &self,
        org_id: &str,
        user_id: &str,
        role: &str,
    ) -> Result<MemberRoleResponse, FlooApiError> {
        let body = serde_json::json!({"role": role});
        let resp = self.patch_json(&format!("/v1/orgs/{org_id}/members/{user_id}"), &body)?;
        self.handle_response(resp)
    }

    pub fn create_org_invite(
        &self,
        org_id: &str,
        email: &str,
        role: &str,
    ) -> Result<CreateInviteResponse, FlooApiError> {
        let body = serde_json::json!({"email": email, "role": role});
        let resp = self.post_json(&format!("/v1/orgs/{org_id}/invites"), &body)?;
        self.handle_response(resp)
    }

    pub fn get_organization_sso_status(
        &self,
        org_id: &str,
    ) -> Result<OrganizationSsoStatusResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/organizations/{org_id}/sso"))?;
        self.handle_response(resp)
    }

    pub fn get_organization_sso_doctor(
        &self,
        org_id: &str,
    ) -> Result<OrganizationSsoDoctorResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/organizations/{org_id}/sso/doctor"))?;
        self.handle_response(resp)
    }

    /// Opens the provider's setup portal for SSO, or with `directory` for the SCIM directory.
    pub fn create_organization_sso_portal(
        &self,
        org_id: &str,
        directory: bool,
    ) -> Result<OrganizationSsoPortalSessionResponse, FlooApiError> {
        let path = if directory {
            "sso/directory/portal-session"
        } else {
            "sso/portal-session"
        };
        let resp = self.post_json(
            &format!("/v1/organizations/{org_id}/{path}"),
            &serde_json::json!({}),
        )?;
        self.handle_response(resp)
    }

    // --- Access ---

    pub fn create_app_invite(
        &self,
        app_id: &str,
        email: &str,
        role: &str,
    ) -> Result<Value, FlooApiError> {
        let body = serde_json::json!({"email": email, "role": role});
        let resp = self.post_json(&format!("/v1/apps/{app_id}/invites"), &body)?;
        self.handle_response(resp)
    }

    pub fn list_app_invites(
        &self,
        app_id: &str,
        cursor: Option<&str>,
    ) -> Result<Value, FlooApiError> {
        let mut query = Vec::new();
        if let Some(cursor) = cursor {
            query.push(("cursor", cursor));
        }
        let resp = self.get_with_query(&format!("/v1/apps/{app_id}/invites"), &query)?;
        self.handle_response(resp)
    }

    pub fn resend_app_invite(&self, app_id: &str, invite_id: &str) -> Result<Value, FlooApiError> {
        let resp = self.post_json(
            &format!("/v1/apps/{app_id}/invites/{invite_id}/resend"),
            &serde_json::json!({}),
        )?;
        self.handle_response(resp)
    }

    pub fn revoke_app_invite(&self, app_id: &str, invite_id: &str) -> Result<(), FlooApiError> {
        let resp = self.delete(&format!("/v1/apps/{app_id}/invites/{invite_id}"))?;
        if resp.status().is_success() {
            return Ok(());
        }
        self.handle_response_value(resp)?;
        Ok(())
    }

    /// List all API key consumers for an app.
    pub fn list_app_consumers(&self, app_id: &str) -> Result<Value, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/consumers"))?;
        self.handle_response(resp)
    }

    /// Create an app API key consumer with the given name.
    pub fn create_app_consumer(&self, app_id: &str, name: &str) -> Result<Value, FlooApiError> {
        let resp = self.post_json(
            &format!("/v1/apps/{app_id}/consumers"),
            &serde_json::json!({"name": name}),
        )?;
        self.handle_response(resp)
    }

    /// Delete a consumer and revoke its active keys.
    pub fn delete_app_consumer(&self, app_id: &str, consumer_id: &str) -> Result<(), FlooApiError> {
        let resp = self.delete(&format!("/v1/apps/{app_id}/consumers/{consumer_id}"))?;
        if !resp.status().is_success() {
            self.handle_response_value(resp)?;
        }
        Ok(())
    }

    /// List active keys for an app consumer.
    pub fn list_app_consumer_keys(
        &self,
        app_id: &str,
        consumer_id: &str,
    ) -> Result<Value, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/consumers/{consumer_id}/keys"))?;
        self.handle_response(resp)
    }

    /// Create a scoped key; raw_key is a one-time secret in the response.
    pub fn create_app_consumer_key(
        &self,
        app_id: &str,
        consumer_id: &str,
        body: &Value,
    ) -> Result<Value, FlooApiError> {
        let resp = self.post_json(
            &format!("/v1/apps/{app_id}/consumers/{consumer_id}/keys"),
            body,
        )?;
        self.handle_response(resp)
    }

    /// Revoke a key by ID; repeated revocations are safe.
    pub fn revoke_app_api_key(&self, app_id: &str, key_id: &str) -> Result<(), FlooApiError> {
        let resp = self.delete(&format!("/v1/apps/{app_id}/api-keys/{key_id}"))?;
        if !resp.status().is_success() {
            self.handle_response_value(resp)?;
        }
        Ok(())
    }

    pub fn list_app_members(
        &self,
        app_id: &str,
        cursor: Option<&str>,
    ) -> Result<Value, FlooApiError> {
        let mut query = Vec::new();
        if let Some(cursor) = cursor {
            query.push(("cursor", cursor));
        }
        let resp = self.get_with_query(&format!("/v1/apps/{app_id}/members"), &query)?;
        self.handle_response(resp)
    }

    pub fn update_app_member_role(
        &self,
        app_id: &str,
        membership_id: &str,
        role: &str,
    ) -> Result<Value, FlooApiError> {
        let resp = self.patch_json(
            &format!("/v1/apps/{app_id}/members/{membership_id}"),
            &serde_json::json!({"role": role}),
        )?;
        self.handle_response(resp)
    }

    pub fn remove_app_member(&self, app_id: &str, membership_id: &str) -> Result<(), FlooApiError> {
        let resp = self.delete(&format!("/v1/apps/{app_id}/members/{membership_id}"))?;
        if resp.status().is_success() {
            return Ok(());
        }
        self.handle_response_value(resp)?;
        Ok(())
    }

    // --- Billing ---

    /// Fetch the org's prepaid auto top-up state.
    pub fn get_auto_top_up(&self) -> Result<AutoTopUpResponse, FlooApiError> {
        let resp = self.get("/v1/billing/paygo/auto-top-up")?;
        self.handle_response(resp)
    }

    /// Request an auto top-up state and return the API's resulting state.
    pub fn set_auto_top_up(&self, enabled: bool) -> Result<AutoTopUpResponse, FlooApiError> {
        let body = serde_json::json!({"enabled": enabled});
        let resp = self.post_json("/v1/billing/paygo/auto-top-up", &body)?;
        self.handle_response(resp)
    }

    pub fn set_spend_cap(&self, spend_cap: u64) -> Result<Value, FlooApiError> {
        let body = serde_json::json!({"spend_cap": spend_cap});
        let resp = self.post_json("/v1/billing/spend-cap", &body)?;
        self.handle_response(resp)
    }

    pub fn get_paygo_balance(&self) -> Result<PaygoBalanceResponse, FlooApiError> {
        let resp = self.get("/v1/billing/paygo/balance")?;
        self.handle_response(resp)
    }

    pub fn get_paygo_notifications(
        &self,
        limit: u8,
        before_id: Option<&str>,
    ) -> Result<PaygoNotificationsResponse, FlooApiError> {
        let limit = limit.to_string();
        let mut query = vec![("limit", limit.as_str())];
        if let Some(cursor) = before_id {
            query.push(("before_id", cursor));
        }
        let resp = self.get_with_query("/v1/billing/paygo/notifications", &query)?;
        self.handle_response(resp)
    }

    pub fn get_billing_limits(&self) -> Result<PlanLimitsResponse, FlooApiError> {
        let resp = self.get("/v1/billing/limits")?;
        self.handle_response(resp)
    }

    // --- Apps ---

    pub fn list_apps(&self, page: u32, per_page: u32) -> Result<ListAppsResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/apps?page={page}&per_page={per_page}"))?;
        self.handle_response(resp)
    }

    /// Whether `commit` (or the newest dev deploy) is live on dev, and if not, why.
    pub fn get_app_status(
        &self,
        app_id: &str,
        commit: Option<&str>,
    ) -> Result<serde_json::Value, FlooApiError> {
        let query = commit.map_or(String::new(), |sha| format!("?commit={sha}"));
        let resp = self.get(&format!("/v1/apps/{app_id}/status{query}"))?;
        self.handle_response(resp)
    }

    pub fn get_app(&self, app_id: &str) -> Result<App, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}"))?;
        self.handle_response(resp)
    }

    pub fn list_envs(&self, app_id: &str) -> Result<EnvironmentListResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/envs"))?;
        self.handle_response(resp)
    }

    pub fn list_edge_routes(
        &self,
        app_id: &str,
        environment: Option<&str>,
    ) -> Result<EdgeRouteListResponse, FlooApiError> {
        let mut path = format!("/v1/apps/{app_id}/edge/routes");
        if let Some(env) = environment {
            path.push_str(&format!("?env={env}"));
        }
        let resp = self.get(&path)?;
        self.handle_response(resp)
    }

    pub fn get_edge_cache(&self, app_id: &str) -> Result<EdgeCacheResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/edge/cache"))?;
        self.handle_response(resp)
    }

    pub fn get_edge_policy(&self, app_id: &str, env: &str) -> Result<EdgePolicyData, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/envs/{env}/edge-policy"))?;
        self.handle_response(resp)
    }

    pub fn delete_app(&self, app_id: &str) -> Result<(), FlooApiError> {
        let resp = self.delete(&format!("/v1/apps/{app_id}"))?;
        if resp.status().as_u16() == 204 {
            return Ok(());
        }
        self.handle_response_value(resp)?;
        Ok(())
    }

    // --- Deploys ---

    /// Request a dev deploy from the committed manifest, optionally selecting service names.
    pub fn create_deploy(
        &self,
        app_id: &str,
        framework: Option<&str>,
        services: &[String],
        skip_migrations: bool,
        rebuild: bool,
    ) -> Result<Deploy, FlooApiError> {
        let mut body = serde_json::json!({"env": "dev"});
        if let Some(fw) = framework {
            body["framework"] = Value::String(fw.to_string());
        }
        if !services.is_empty() {
            body["services"] = serde_json::json!(services);
        }
        if skip_migrations {
            body["skip_migrations"] = Value::Bool(true);
        }
        // Without this the server reuses an image whose source and build args
        // are unchanged, so `--rebuild` would not build anything.
        if rebuild {
            body["rebuild"] = Value::Bool(true);
        }
        let resp = self.post_json(&format!("/v1/apps/{app_id}/deploys"), &body)?;
        self.handle_response(resp)
    }

    pub fn list_deploys(&self, app_id: &str) -> Result<ListDeploysResponse, FlooApiError> {
        let resp = self.get_with_query(
            &format!("/v1/apps/{app_id}/deploys"),
            &[("include_build_logs", "false")],
        )?;
        self.handle_response(resp)
    }

    pub fn list_deploys_paginated(
        &self,
        app_id: &str,
        limit: u32,
        cursor: Option<&str>,
        env: Option<&str>,
    ) -> Result<ListDeploysResponse, FlooApiError> {
        let limit_value = limit.to_string();
        let mut owned_query: Vec<(&str, String)> = vec![
            ("include_build_logs", "false".to_string()),
            ("limit", limit_value),
        ];
        if let Some(cursor) = cursor {
            owned_query.push(("cursor", cursor.to_string()));
        }
        if let Some(env) = env {
            owned_query.push(("env", env.to_string()));
        }
        let query: Vec<(&str, &str)> = owned_query
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        let resp = self.get_with_query(&format!("/v1/apps/{app_id}/deploys"), &query)?;
        self.handle_response(resp)
    }

    // --- Doctor ---

    pub fn diagnose_accounts(
        &self,
        app_id: &str,
    ) -> Result<crate::api_types::AccountsDoctorResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/doctor/accounts"))?;
        self.handle_response(resp)
    }

    pub fn diagnose_managed_services(
        &self,
        app_id: &str,
    ) -> Result<crate::api_types::ManagedServicesDoctorResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/doctor/managed-services"))?;
        self.handle_response(resp)
    }

    // --- Cron Jobs ---

    pub fn list_cron_jobs(
        &self,
        app_id: &str,
        env: &str,
    ) -> Result<CronJobListResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/cron?env={env}"))?;
        self.handle_response(resp)
    }

    pub fn get_cron_job(
        &self,
        app_id: &str,
        name: &str,
        env: &str,
    ) -> Result<CronJobResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/cron/{name}?env={env}"))?;
        self.handle_response(resp)
    }

    pub fn run_cron_job(
        &self,
        app_id: &str,
        name: &str,
        env: &str,
    ) -> Result<CronJobRunResponse, FlooApiError> {
        let resp = self.post_json(
            &format!("/v1/apps/{app_id}/cron/{name}/run?env={env}"),
            &serde_json::json!({}),
        )?;
        self.handle_response(resp)
    }

    pub fn get_deploy(&self, app_id: &str, deploy_id: &str) -> Result<Deploy, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/deploys/{deploy_id}"))?;
        self.handle_response(resp)
    }

    pub fn stream_deploy_logs(
        &self,
        app_id: &str,
        deploy_id: &str,
    ) -> Result<reqwest::blocking::Response, FlooApiError> {
        let streaming_client = Client::builder()
            .user_agent(crate::constants::USER_AGENT)
            .timeout(Duration::from_secs(1200))
            .build()
            .map_err(|e| {
                FlooApiError::new(
                    0,
                    "CONNECTION_ERROR",
                    format!("Failed to create streaming client: {e}"),
                )
            })?;

        let url = format!(
            "{}/v1/apps/{}/deploys/{}/logs/stream",
            self.base_url, app_id, deploy_id
        );
        let mut req = streaming_client
            .get(&url)
            .header("Accept", "text/event-stream");
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", auth);
        }
        if let Some(org_id) = &self.default_org {
            req = req.header("X-Floo-Org-Id", org_id);
        }
        let response = req
            .send()
            .map_err(|e| FlooApiError::new(0, "CONNECTION_ERROR", e.to_string()))?;

        if response.status().as_u16() == 404 {
            return Err(FlooApiError::new(
                404,
                "NOT_FOUND",
                "Stream endpoint not available",
            ));
        }
        if !response.status().is_success() {
            return Err(FlooApiError::new(
                response.status().as_u16(),
                "STREAM_ERROR",
                format!("Stream endpoint returned {}", response.status()),
            ));
        }
        Ok(response)
    }

    // --- Env vars ---

    pub fn set_env_var(
        &self,
        app_id: &str,
        key: &str,
        value: &str,
        service_id: Option<&str>,
        env: &str,
        storage: &EnvVarStorage,
    ) -> Result<SetEnvVarResponse, FlooApiError> {
        let EnvVarStorage {
            is_secret,
            allowed_hosts,
        } = *storage;
        let mut body = serde_json::json!({"key": key, "value": value});
        if let Some(sid) = service_id {
            body.as_object_mut()
                .unwrap()
                .insert("service_id".to_string(), Value::String(sid.to_string()));
        }
        // Omitted, the API makes a new key a secret unless it has a
        // build-time prefix, and keeps an existing key's type.
        if let Some(is_secret) = is_secret {
            body.as_object_mut()
                .unwrap()
                .insert("is_secret".to_string(), Value::Bool(is_secret));
        }
        // Omitted, the API keeps a secret's stored hosts.
        if !allowed_hosts.is_empty() {
            body["allowed_hosts"] = serde_json::json!(allowed_hosts);
        }
        let resp = self.post_json(&format!("/v1/apps/{app_id}/env?env={env}"), &body)?;
        self.handle_response(resp)
    }

    pub fn list_env_vars(
        &self,
        app_id: &str,
        service_id: Option<&str>,
        env: &str,
    ) -> Result<ListEnvVarsResponse, FlooApiError> {
        let mut path = format!("/v1/apps/{app_id}/env?env={env}");
        if let Some(sid) = service_id {
            path.push_str(&format!("&service_id={sid}"));
        }
        let resp = self.get(&path)?;
        self.handle_response(resp)
    }

    pub fn delete_env_var(
        &self,
        app_id: &str,
        key: &str,
        service_id: Option<&str>,
        env: &str,
    ) -> Result<(), FlooApiError> {
        let mut path = format!("/v1/apps/{app_id}/env/{key}?env={env}");
        if let Some(sid) = service_id {
            path.push_str(&format!("&service_id={sid}"));
        }
        let resp = self.delete(&path)?;
        if resp.status().as_u16() == 204 {
            return Ok(());
        }
        self.handle_response_value(resp)?;
        Ok(())
    }

    pub fn get_env_var(
        &self,
        app_id: &str,
        key: &str,
        service_id: Option<&str>,
        env: &str,
    ) -> Result<EnvVar, FlooApiError> {
        let mut path = format!("/v1/apps/{app_id}/env/{key}?env={env}");
        if let Some(sid) = service_id {
            path.push_str(&format!("&service_id={sid}"));
        }
        let resp = self.get(&path)?;
        self.handle_response(resp)
    }

    pub fn import_env_vars(
        &self,
        app_id: &str,
        env_vars: &[(String, String)],
        service_id: Option<&str>,
        env: &str,
        is_secret: Option<bool>,
    ) -> Result<Value, FlooApiError> {
        let vars: Vec<Value> = env_vars
            .iter()
            .map(|(k, v)| {
                if let Some(is_secret) = is_secret {
                    serde_json::json!({"key": k, "value": v, "is_secret": is_secret})
                } else {
                    serde_json::json!({"key": k, "value": v})
                }
            })
            .collect();
        let mut body = serde_json::json!({"env_vars": vars});
        if let Some(sid) = service_id {
            body.as_object_mut()
                .unwrap()
                .insert("service_id".to_string(), Value::String(sid.to_string()));
        }
        let resp = self.post_json(&format!("/v1/apps/{app_id}/env/import?env={env}"), &body)?;
        self.handle_response(resp)
    }

    pub fn list_services(
        &self,
        app_id: &str,
        environment: Option<&str>,
    ) -> Result<ListServicesResponse, FlooApiError> {
        let mut path = format!("/v1/apps/{app_id}/services?page=1&per_page=100");
        if let Some(env) = environment {
            path.push_str(&format!("&env={env}"));
        }
        let resp = self.get(&path)?;
        self.handle_response(resp)
    }

    // --- Managed services ---

    pub fn list_managed_services(
        &self,
        app_id: &str,
    ) -> Result<ListManagedServicesResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/managed-services"))?;
        self.handle_response(resp)
    }

    pub fn get_managed_service(
        &self,
        app_id: &str,
        service_id: &str,
    ) -> Result<ManagedServiceDetail, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/managed-services/{service_id}"))?;
        self.handle_response(resp)
    }

    pub fn create_managed_service(
        &self,
        app_id: &str,
        body: &CreateManagedServiceRequest<'_>,
    ) -> Result<ManagedServiceDetail, FlooApiError> {
        let value = serde_json::to_value(body).map_err(|e| {
            FlooApiError::new(
                500,
                "SERIALIZE_ERROR",
                format!("Failed to serialize managed service request: {e}"),
            )
        })?;
        let path = format!("/v1/apps/{app_id}/managed-services");
        let req = self.client.post(self.url(&path)).json(&value);
        let resp = self.send_waiting(req, MANAGED_SERVICE_CREATE_WAIT)?;
        self.handle_response(resp)
    }

    pub fn delete_managed_service(
        &self,
        app_id: &str,
        service_id: &str,
    ) -> Result<(), FlooApiError> {
        let resp = self.delete(&format!("/v1/apps/{app_id}/managed-services/{service_id}"))?;
        let status = resp.status().as_u16();
        if status >= 400 {
            return Err(self.handle_error(resp));
        }
        Ok(())
    }

    pub fn list_storage_object_versions(
        &self,
        app_id: &str,
        service_id: &str,
        object_path: &str,
        env: &str,
    ) -> Result<StorageObjectVersionsResponse, FlooApiError> {
        let limit = "75";
        let query = [("object_path", object_path), ("env", env), ("limit", limit)];
        let resp = self.get_with_query(
            &format!("/v1/apps/{app_id}/managed-services/{service_id}/storage/versions"),
            &query,
        )?;
        self.handle_response(resp)
    }

    pub fn list_storage_objects(
        &self,
        app_id: &str,
        service_id: &str,
        env: &str,
        prefix: &str,
        limit: u8,
    ) -> Result<StorageObjectsResponse, FlooApiError> {
        let limit = limit.to_string();
        let query = [("env", env), ("prefix", prefix), ("limit", limit.as_str())];
        let resp = self.get_with_query(
            &format!("/v1/apps/{app_id}/managed-services/{service_id}/objects"),
            &query,
        )?;
        self.handle_response(resp)
    }

    pub fn get_storage_usage(
        &self,
        app_id: &str,
        service_id: &str,
        env: &str,
    ) -> Result<StorageUsageResponse, FlooApiError> {
        let resp = self.get_with_query(
            &format!("/v1/apps/{app_id}/managed-services/{service_id}/usage"),
            &[("env", env)],
        )?;
        self.handle_response(resp)
    }

    pub fn delete_storage_object(
        &self,
        app_id: &str,
        service_id: &str,
        env: &str,
        object_path: &str,
    ) -> Result<(), FlooApiError> {
        let path = format!("/v1/apps/{app_id}/managed-services/{service_id}/objects");
        let req = self.apply_headers(
            self.client
                .delete(self.url(&path))
                .query(&[("env", env), ("path", object_path)]),
        );
        let resp = req
            .send()
            .map_err(|e| FlooApiError::new(0, "CONNECTION_ERROR", e.to_string()))?;
        if resp.status().as_u16() >= 400 {
            return Err(self.handle_error(resp));
        }
        Ok(())
    }

    pub fn restore_storage_object_generation(
        &self,
        app_id: &str,
        service_id: &str,
        object_path: &str,
        generation: &str,
        env: &str,
    ) -> Result<StorageObjectRestoreResponse, FlooApiError> {
        let body = serde_json::json!({
            "object_path": object_path,
            "generation": generation,
        });
        let resp = self.post_json(
            &format!("/v1/apps/{app_id}/managed-services/{service_id}/storage/restore?env={env}"),
            &body,
        )?;
        self.handle_response(resp)
    }

    pub fn restore_postgres(
        &self,
        app_id: &str,
        service_id: &str,
        env: &str,
        to: &str,
    ) -> Result<Value, FlooApiError> {
        let body = serde_json::json!({ "env": env, "to": to });
        let resp = self.post_json(
            &format!("/v1/apps/{app_id}/managed-services/{service_id}/postgres/restore"),
            &body,
        )?;
        self.handle_response(resp)
    }

    /// Restore one environment's floo Postgres, as it was at `to`, into a new
    /// database. The API restores it before it answers, which can take minutes.
    pub fn create_postgres_copy(
        &self,
        app_id: &str,
        service_id: &str,
        env: &str,
        to: Option<&str>,
    ) -> Result<Value, FlooApiError> {
        let path = format!("/v1/apps/{app_id}/managed-services/{service_id}/postgres/copies");
        let mut body = serde_json::json!({ "env": env });
        if let Some(to) = to {
            body["to"] = to.into(); // left out: a branch of the database as it is now
        }
        let req = self.client.post(self.url(&path)).json(&body);
        let resp = self.send_waiting(req, POSTGRES_COPY_WAIT)?;
        self.handle_response_value(resp)
    }

    pub fn list_postgres_copies(
        &self,
        app_id: &str,
        service_id: &str,
    ) -> Result<Value, FlooApiError> {
        let resp = self.get(&format!(
            "/v1/apps/{app_id}/managed-services/{service_id}/postgres/copies"
        ))?;
        self.handle_response_value(resp)
    }

    pub fn delete_postgres_copy(
        &self,
        app_id: &str,
        service_id: &str,
        copy_id: &str,
    ) -> Result<(), FlooApiError> {
        let resp = self.delete(&format!(
            "/v1/apps/{app_id}/managed-services/{service_id}/postgres/copies/{copy_id}"
        ))?;
        if !resp.status().is_success() {
            self.handle_response_value(resp)?;
        }
        Ok(())
    }

    // --- Previews ---

    pub fn list_previews(
        &self,
        app_id: &str,
    ) -> Result<PreviewEnvironmentListResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/previews"))?;
        self.handle_response(resp)
    }

    pub fn get_preview(
        &self,
        app_id: &str,
        preview_slug: &str,
    ) -> Result<PreviewEnvironment, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/previews/{preview_slug}"))?;
        self.handle_response(resp)
    }

    pub fn create_preview_deploy(
        &self,
        app_id: &str,
        request: &CreatePreviewDeployRequest<'_>,
    ) -> Result<Deploy, FlooApiError> {
        let mut body = serde_json::json!({
            "env": request.environment,
            "branch": request.branch,
        });
        if let Some(commit_sha) = request.commit_sha {
            body["commit_sha"] = Value::String(commit_sha.to_string());
        }
        if let Some(ref_name) = request.ref_name {
            body["ref"] = Value::String(ref_name.to_string());
        }
        let resp = self.post_json(&format!("/v1/apps/{app_id}/deploys"), &body)?;
        self.handle_response(resp)
    }

    pub fn delete_preview(&self, app_id: &str, preview_slug: &str) -> Result<(), FlooApiError> {
        let resp = self.delete(&format!("/v1/apps/{app_id}/previews/{preview_slug}"))?;
        if resp.status().as_u16() == 204 {
            return Ok(());
        }
        self.handle_response_value(resp)?;
        Ok(())
    }

    pub fn list_preview_managed_resource_branches(
        &self,
        app_id: &str,
        preview_slug: &str,
    ) -> Result<PreviewManagedResourceBranchListResponse, FlooApiError> {
        let resp = self.get(&format!(
            "/v1/apps/{app_id}/previews/{preview_slug}/resources"
        ))?;
        self.handle_response(resp)
    }

    pub fn reset_preview_managed_resource_branch(
        &self,
        app_id: &str,
        preview_slug: &str,
        resource_key: &str,
    ) -> Result<PreviewManagedResourceBranch, FlooApiError> {
        let encoded_resource_key = resource_key.replace(':', "%3A");
        let resp = self.post_json(
            &format!(
                "/v1/apps/{app_id}/previews/{preview_slug}/resources/{encoded_resource_key}/reset"
            ),
            &serde_json::json!({}),
        )?;
        self.handle_response(resp)
    }

    // --- Preflight ---

    pub fn preflight(
        &self,
        app_id: &str,
        declared: &DeclaredState,
    ) -> Result<PreflightPlan, FlooApiError> {
        let body = serde_json::to_value(declared).map_err(|e| {
            FlooApiError::new(
                500,
                "SERIALIZE_ERROR",
                format!("Failed to serialize preflight declared state: {e}"),
            )
        })?;
        let resp = self.post_json(&format!("/v1/apps/{app_id}/preflight"), &body)?;
        self.handle_response(resp)
    }

    // --- Domains ---

    pub fn list_domains(&self, app_id: &str) -> Result<ListDomainsResponse, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/domains"))?;
        self.handle_response(resp)
    }

    // --- Rollbacks ---

    pub fn rollback_deploy(&self, app_id: &str, deploy_id: &str) -> Result<Deploy, FlooApiError> {
        let body = serde_json::json!({"deploy_id": deploy_id});
        let mut req = self
            .client
            .post(self.url(&format!("/v1/apps/{app_id}/rollback")))
            .json(&body)
            .timeout(Duration::from_secs(120));
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", auth);
        }
        if let Some(org_id) = &self.default_org {
            req = req.header("X-Floo-Org-Id", org_id);
        }
        let resp = req
            .send()
            .map_err(|e| FlooApiError::new(0, "CONNECTION_ERROR", e.to_string()))?;
        self.handle_response(resp)
    }

    // --- Logs ---

    #[allow(clippy::too_many_arguments)]
    pub fn get_logs(
        &self,
        app_id: &str,
        limit: u32,
        since: Option<&str>,
        severity: Option<&str>,
        service: Option<&str>,
        cron: Option<&str>,
        search: Option<&str>,
        deployment: Option<&str>,
        environment: Option<&str>,
        cursor: Option<&str>,
    ) -> Result<LogsResponse, FlooApiError> {
        let limit_str = limit.to_string();
        let mut params: Vec<(&str, &str)> = vec![("limit", &limit_str)];
        if let Some(s) = since {
            params.push(("since", s));
        }
        if let Some(sev) = severity {
            params.push(("severity", sev));
        }
        if let Some(svc) = service {
            params.push(("service", svc));
        }
        if let Some(c) = cron {
            params.push(("cron", c));
        }
        if let Some(q) = search {
            params.push(("search", q));
        }
        if let Some(dep) = deployment {
            params.push(("deployment", dep));
        }
        if let Some(env) = environment {
            params.push(("env", env));
        }
        if let Some(cursor) = cursor {
            params.push(("cursor", cursor));
        }
        let resp = self.get_with_query(&format!("/v1/apps/{app_id}/logs"), &params)?;
        self.handle_response(resp)
    }

    pub fn get_request_logs(
        &self,
        app_id: &str,
        limit: u32,
        since: Option<&str>,
        until: Option<&str>,
        cursor: Option<&str>,
    ) -> Result<RequestLogsResponse, FlooApiError> {
        let limit_str = limit.to_string();
        let mut params: Vec<(&str, &str)> = vec![("limit", &limit_str)];
        for (name, value) in [("since", since), ("until", until), ("cursor", cursor)] {
            if let Some(value) = value {
                params.push((name, value));
            }
        }
        let resp = self.get_with_query(&format!("/v1/apps/{app_id}/requests"), &params)?;
        self.handle_response(resp)
    }

    // --- GitHub ---

    /// Start GitHub setup: the returned link authorizes the person on GitHub,
    /// installs the floo App where they choose, and links it to this org.
    /// Naming the repository's `owner` settles which installation to link when
    /// the person reaches the App on several accounts.
    pub fn github_setup_begin(&self, owner: &str) -> Result<Value, FlooApiError> {
        let owner: String = url::form_urlencoded::byte_serialize(owner.as_bytes()).collect();
        let path = format!("/v1/github/setup/begin?owner={owner}");
        let resp = self.post_json(&path, &serde_json::json!({}))?;
        self.handle_response(resp)
    }

    pub fn github_check_repo_access(&self, repo: &str) -> Result<Value, FlooApiError> {
        let encoded = repo.replace('/', "%2F");
        let resp = self.get(&format!("/v1/github/check-repo-access?repo={encoded}"))?;
        self.handle_response(resp)
    }

    // --- Releases ---

    pub fn promote_app(
        &self,
        app_id: &str,
        tag: Option<&str>,
    ) -> Result<PromoteResponse, FlooApiError> {
        let mut body = serde_json::json!({});
        if let Some(t) = tag {
            body.as_object_mut()
                .unwrap()
                .insert("tag".to_string(), Value::String(t.to_string()));
        }
        let resp = self.post_json(&format!("/v1/apps/{app_id}/promote"), &body)?;
        self.handle_response(resp)
    }

    pub fn restart_app(
        &self,
        app_id: &str,
        services: Option<&[String]>,
    ) -> Result<Value, FlooApiError> {
        let body = match services {
            Some(svcs) => serde_json::json!({"services": svcs}),
            None => serde_json::json!({}),
        };
        let resp = self.post_json(&format!("/v1/apps/{app_id}/restart"), &body)?;
        self.handle_response(resp)
    }

    pub fn preflight_restart(
        &self,
        app_id: &str,
        services: Option<&[String]>,
    ) -> Result<(), FlooApiError> {
        let query: Vec<(&str, &str)> = services
            .unwrap_or_default()
            .iter()
            .map(|service| ("services", service.as_str()))
            .collect();
        let resp = self.get_with_query(&format!("/v1/apps/{app_id}/restart/preflight"), &query)?;
        if resp.status().as_u16() >= 400 {
            return Err(self.handle_error(resp));
        }
        Ok(())
    }

    pub fn list_releases(
        &self,
        app_id: &str,
        page: u32,
        per_page: u32,
    ) -> Result<ListReleasesResponse, FlooApiError> {
        let resp = self.get(&format!(
            "/v1/apps/{app_id}/releases?page={page}&per_page={per_page}"
        ))?;
        self.handle_response(resp)
    }

    // --- Dev Sessions ---

    pub fn create_dev_session(
        &self,
        app_id: &str,
        services: &[crate::api_types::DevSessionService],
    ) -> Result<crate::api_types::DevSessionResponse, FlooApiError> {
        let body = serde_json::json!({ "services": services });
        let resp = self.post_json(&format!("/v1/apps/{app_id}/dev-session"), &body)?;
        self.handle_response(resp)
    }

    pub fn delete_dev_session(&self, app_id: &str, session_id: &str) -> Result<(), FlooApiError> {
        let resp = self.delete(&format!("/v1/apps/{app_id}/dev-session/{session_id}"))?;
        if resp.status().as_u16() == 204 || resp.status().is_success() {
            return Ok(());
        }
        self.handle_response_value(resp)?;
        Ok(())
    }

    // --- Billing usage ---

    /// Fetch recorded per-service and managed-resource costs for an app.
    pub fn get_app_cost_breakdown(
        &self,
        app_id: &str,
        period: &str,
    ) -> Result<AppCostBreakdownResponse, FlooApiError> {
        let resp = self.get_with_query(
            &format!("/v1/billing/apps/{app_id}/cost-breakdown"),
            &[("period", period)],
        )?;
        self.handle_response(resp)
    }

    pub fn get_sandbox_costs(
        &self,
        query: &[(&str, &str)],
    ) -> Result<SandboxCostsResponse, FlooApiError> {
        let resp = self.get_with_query("/v1/billing/orgs/me/sandbox-costs", query)?;
        self.handle_response(resp)
    }

    pub fn get_org_cost_breakdown(
        &self,
        period: &str,
    ) -> Result<OrgCostBreakdownResponse, FlooApiError> {
        let resp =
            self.get_with_query("/v1/billing/orgs/me/cost-breakdown", &[("period", period)])?;
        self.handle_response(resp)
    }

    // --- Analytics ---

    pub fn get_app_analytics(
        &self,
        app_id: &str,
        period: &str,
    ) -> Result<AppAnalyticsResponse, FlooApiError> {
        let resp = self.get_with_query(
            &format!("/v1/apps/{app_id}/analytics"),
            &[("period", period)],
        )?;
        self.handle_response(resp)
    }

    pub fn get_org_analytics(&self, period: &str) -> Result<AppAnalyticsResponse, FlooApiError> {
        let resp = self.get_with_query("/v1/orgs/analytics", &[("period", period)])?;
        self.handle_response(resp)
    }

    // --- Database query/schema ---

    pub fn db_query(
        &self,
        app_id: &str,
        sql: &str,
        environment: &str,
        limit: u32,
        copy_id: Option<&str>,
    ) -> Result<Value, FlooApiError> {
        let mut body = serde_json::json!({
            "sql": sql,
            "env": environment,
            "limit": limit,
        });
        if let Some(id) = copy_id {
            body["copy_id"] = Value::String(id.to_string());
        }
        let resp = self.post_json(&format!("/v1/apps/{app_id}/db/query"), &body)?;
        self.handle_response_value(resp)
    }

    pub fn db_schema(&self, app_id: &str) -> Result<Value, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/db/schema"))?;
        self.handle_response_value(resp)
    }

    // --- Sandboxes ---

    pub fn list_sandboxes(
        &self,
        app_id: Option<&str>,
        tags: &[String],
    ) -> Result<Value, FlooApiError> {
        let mut query: Vec<(&str, &str)> = tags.iter().map(|t| ("tag", t.as_str())).collect();
        if let Some(app_id) = app_id {
            query.push(("app_id", app_id));
        }
        let resp = self.get_with_query("/v1/orgs/sandboxes", &query)?;
        self.handle_response_value(resp)
    }

    pub fn sandbox_logs(&self, sandbox_id: &str) -> Result<Value, FlooApiError> {
        let resp = self.get(&format!("/v1/orgs/sandboxes/{sandbox_id}/logs"))?;
        self.handle_response_value(resp)
    }

    pub fn set_sandbox_tags(&self, sandbox_id: &str, tags: &Value) -> Result<Value, FlooApiError> {
        let path = format!("/v1/orgs/sandboxes/{sandbox_id}/tags");
        let resp = self.put_json(&path, &serde_json::json!({ "tags": tags }))?;
        self.handle_response_value(resp)
    }

    pub fn set_sandbox_network(&self, id: &str, body: &Value) -> Result<(), FlooApiError> {
        self.done(self.put_json(&format!("/v1/orgs/sandboxes/{id}/network"), body)?)
    }

    /// Create a sandbox. Its image builds the first time it is asked for, which
    /// can take minutes, so this waits as long as the API does.
    pub fn create_sandbox(&self, body: &Value) -> Result<Value, FlooApiError> {
        let req = self.client.post(self.url("/v1/orgs/sandboxes")).json(body);
        let resp = self.send_waiting(req, SANDBOX_CREATE_WAIT)?;
        self.handle_response_value(resp)
    }

    /// Run a command in a sandbox and wait for it to end, up to its own timeout.
    pub fn exec_in_sandbox(
        &self,
        sandbox_id: &str,
        body: &Value,
        timeout_secs: u64,
    ) -> Result<Value, FlooApiError> {
        let path = format!("/v1/orgs/sandboxes/{sandbox_id}/exec");
        let req = self.client.post(self.url(&path)).json(body);
        let resp = self.send_waiting(req, Duration::from_secs(timeout_secs + 60))?;
        self.handle_response_value(resp)
    }

    /// Open a terminal in a sandbox, which may have to attach a machine first.
    pub fn open_sandbox_terminal(&self, id: &str, body: &Value) -> Result<Value, FlooApiError> {
        let path = format!("/v1/orgs/sandboxes/{id}/terminals");
        let req = self.client.post(self.url(&path)).json(body);
        let resp = self.send_waiting(req, Duration::from_secs(120))?;
        self.handle_response_value(resp)
    }

    /// Read what the terminal at `path` printed after the last read's `after`.
    pub fn read_terminal(&self, path: &str, after: u64) -> Result<Value, FlooApiError> {
        // The API waits up to 20 s for something to be printed.
        let req = self.client.get(self.url(&format!("{path}/output")));
        let req = req.query(&[("after", after)]);
        let resp = self.send_waiting(req, Duration::from_secs(60))?;
        self.handle_response_value(resp)
    }

    pub fn type_in_terminal(&self, path: &str, input: &Value) -> Result<(), FlooApiError> {
        self.done(self.post_json(&format!("{path}/input"), input)?)
    }

    pub fn resize_terminal(&self, path: &str, size: (u16, u16)) -> Result<(), FlooApiError> {
        let body = serde_json::json!({ "rows": size.0, "columns": size.1 });
        self.done(self.put_json(&format!("{path}/size"), &body)?)
    }

    pub fn close_terminal(&self, path: &str) -> Result<(), FlooApiError> {
        self.done(self.post_json(&format!("{path}/close"), &serde_json::json!({}))?)
    }

    /// Take an answer that says nothing but that the call worked.
    fn done(&self, resp: reqwest::blocking::Response) -> Result<(), FlooApiError> {
        if resp.status().is_success() {
            return Ok(());
        }
        Err(self.handle_error(resp))
    }

    pub fn list_sandbox_files(&self, sandbox_id: &str, path: &str) -> Result<Value, FlooApiError> {
        let url = format!("/v1/orgs/sandboxes/{sandbox_id}/files");
        let resp = self.get_with_query(&url, &[("path", path)])?;
        self.handle_response_value(resp)
    }

    pub fn read_sandbox_file(&self, sandbox_id: &str, path: &str) -> Result<Value, FlooApiError> {
        let url = format!("/v1/orgs/sandboxes/{sandbox_id}/files/content");
        let resp = self.get_with_query(&url, &[("path", path)])?;
        self.handle_response_value(resp)
    }

    pub fn write_sandbox_file(
        &self,
        sandbox_id: &str,
        path: &str,
        body: &Value,
    ) -> Result<(), FlooApiError> {
        let url = format!("/v1/orgs/sandboxes/{sandbox_id}/files/content");
        let req = self
            .client
            .put(self.url(&url))
            .query(&[("path", path)])
            .json(body);
        let resp = self.send_waiting(req, Duration::from_secs(120))?;
        if !resp.status().is_success() {
            self.handle_response_value(resp)?;
        }
        Ok(())
    }

    /// Send a request that may take longer than the client's usual 30 s.
    fn send_waiting(
        &self,
        req: reqwest::blocking::RequestBuilder,
        wait: Duration,
    ) -> Result<reqwest::blocking::Response, FlooApiError> {
        self.apply_headers(req.timeout(wait))
            .send()
            .map_err(|e| FlooApiError::new(0, "CONNECTION_ERROR", e.to_string()))
    }

    pub fn terminate_sandbox(&self, sandbox_id: &str) -> Result<(), FlooApiError> {
        let path = format!("/v1/orgs/sandboxes/{sandbox_id}/terminate");
        self.done(self.post_json(&path, &serde_json::json!({}))?)
    }

    // --- Agent events ---

    pub fn agent_events(&self, app_id: &str, status: Option<&str>) -> Result<Value, FlooApiError> {
        // The server route still carries the old feature name. It is internal
        // (customers reach this through `floo events list`), so it is renamed
        // server-side separately rather than blocking the CLI surface.
        let path = format!("/v1/apps/{app_id}/reparo/events");
        let resp = if let Some(s) = status {
            self.get_with_query(&path, &[("status", s)])?
        } else {
            self.get(&path)?
        };
        self.handle_response_value(resp)
    }

    pub fn repair_diff(&self, app_id: &str, event_id: &str) -> Result<Value, FlooApiError> {
        let resp = self.get(&format!("/v1/apps/{app_id}/reparo/events/{event_id}/diff"))?;
        self.handle_response_value(resp)
    }

    pub fn approve_repair(
        &self,
        app_id: &str,
        event_id: &str,
        commit_sha: &str,
    ) -> Result<Value, FlooApiError> {
        let path = format!("/v1/apps/{app_id}/reparo/events/{event_id}/approve");
        let resp = self.post_json(&path, &serde_json::json!({ "commit_sha": commit_sha }))?;
        self.handle_response_value(resp)
    }

    pub fn merge_repair(&self, app_id: &str, event_id: &str) -> Result<Value, FlooApiError> {
        let path = format!("/v1/apps/{app_id}/reparo/events/{event_id}/merge");
        let resp = self.post_json(&path, &serde_json::json!({}))?;
        self.handle_response_value(resp)
    }

    pub fn start_repair(&self, app_id: &str, event_id: &str) -> Result<Value, FlooApiError> {
        let path = format!("/v1/apps/{app_id}/reparo/events/{event_id}/repair");
        let resp = self.post_json(&path, &serde_json::json!({}))?;
        self.handle_response_value(resp)
    }

    // --- Feedback ---

    pub fn submit_feedback(
        &self,
        category: &str,
        message: &str,
        source: &str,
        context: Option<&str>,
        app_name: Option<&str>,
    ) -> Result<(), FlooApiError> {
        let mut body = serde_json::json!({
            "category": category,
            "message": message,
            "source": source,
        });
        if let Some(ctx) = context {
            body["context"] = Value::String(ctx.to_owned());
        }
        if let Some(app) = app_name {
            body["app_name"] = Value::String(app.to_owned());
        }
        let resp = self.post_json("/v1/feedback", &body)?;
        self.handle_response_value(resp)?;
        Ok(())
    }
}
