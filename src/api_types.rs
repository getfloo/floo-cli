use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

// --- Deploy plan (POST /v1/deploy/plan) ---

/// Where an app's code lives: `github` (the customer's repo) or `floo` (hosted).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppSource {
    pub kind: String,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
}

/// One way forward, spelled for each surface. `open` is a page a person visits.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NextStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
}

/// The API's answer to "where does this deploy's code come from?". `ok` false is
/// a stop: nothing was created and `next` holds the fix.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeployPlan {
    pub ok: bool,
    pub app: String,
    pub org: String,
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    pub message: String,
    #[serde(default)]
    pub source: Option<AppSource>,
    /// Who can open the dev URL now, or once the plan is carried out.
    #[serde(default)]
    pub access_mode: Option<String>,
    #[serde(default)]
    pub next: Vec<NextStep>,
    #[serde(default)]
    pub suggested_names: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

// --- Managed projects ---

// Deliberately no Debug: this credential belongs only on git's password line.
#[derive(Serialize, Deserialize)]
pub struct ProjectGitTokenResponse {
    pub token: String,
    pub expires_at: String,
    pub clone_url: String,
}

// --- Auth ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhoamiResponse {
    pub email: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceAuthorizeResponse {
    pub user_code: String,
    pub verification_uri_complete: String,
    pub device_code: String,
    pub interval: u64,
    pub expires_in: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthTokenResponse {
    pub api_key: String,
    pub email: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileResponse {
    pub name: String,
}

// --- Billing ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaygoActivation {
    Dormant,
    Scheduled,
    Active,
}

/// Recorded admission inputs; reading them does not authorize a later operation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaygoAuthority {
    pub state: PaygoSpendState,
    pub binding_authority: PaygoBindingAuthority,
    pub balance_sequence: i64,
    pub funds_remaining_nanodollars: String,
    pub period_usage_nanodollars: String,
    pub hard_limit_nanodollars: String,
    pub remaining_nanodollars: String,
    pub observed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaygoSpendState {
    PendingActivation,
    Available,
    Low,
    Imminent,
    Exhausted,
    Recovered,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaygoBindingAuthority {
    Funds,
    HardLimit,
    Activation,
    MeterFreshness,
    Unknown,
}

/// Recorded provider convergence, not live workload health.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaygoEnforcement {
    pub desired_blocked: bool,
    pub generation: i64,
    pub applied_generation: i64,
}

/// Committed money plus separate admission and provider-enforcement observations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaygoBalanceResponse {
    pub billing_mode: Option<String>,
    pub funding_eligible: bool,
    pub activation: PaygoActivation,
    pub usage_started_at: Option<String>,
    pub pending_nanodollars: String,
    pub balance_nanodollars: String,
    pub recorded_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<PaygoAuthority>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enforcement: Option<PaygoEnforcement>,
}

/// Frozen customer email evidence, distinct from current authority or inbox delivery.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaygoNotification {
    pub id: String,
    pub state: PaygoSpendState,
    pub subject: String,
    pub body: String,
    pub first_attempt_at: Option<String>,
    pub last_attempt_at: Option<String>,
    pub provider_accepted: bool,
    pub closed_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaygoNotificationsResponse {
    pub records: Vec<PaygoNotification>,
    pub next_before_id: Option<String>,
}

/// API spend-cap policy, preserving future policy strings for JSON output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpendCapPolicy {
    AlertsOnly,
    FreezeNewSpend,
    HardStop,
    #[serde(untagged)]
    Unknown(String),
}

/// API-owned prepaid auto top-up state; off reasons preserve future strings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoTopUpResponse {
    pub enabled: bool,
    pub off_reason: Option<String>,
    pub threshold_cents: u64,
    pub amount_cents: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppCostSummary {
    pub app_id: String,
    pub name: String,
    pub total_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CostBreakdownPeriod {
    pub start: String,
    pub end: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrgCostBreakdownResponse {
    pub period: CostBreakdownPeriod,
    pub total_cost_usd: f64,
    pub included_cost_usd: f64,
    pub apps: Vec<AppCostSummary>,
    #[serde(default)]
    pub lines: Vec<CostLine>,
}

/// Recorded billing evidence; legacy usage can have unknown rate metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CostLine {
    pub rate_key: Option<String>,
    pub label: Option<String>,
    pub quantity: f64,
    pub unit: String,
    pub display_unit: Option<String>,
    pub rate: Option<f64>,
    pub display_rate: Option<f64>,
    pub rate_card_version: Option<String>,
    pub effective_from: Option<String>,
    pub cost_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
}

/// API cost total for one resource type.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceCost {
    pub cost_usd: f64,
}

/// Recorded costs and lines attributed to an application service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceCostBreakdown {
    pub service_id: Option<String>,
    pub name: String,
    pub costs: BTreeMap<String, ResourceCost>,
    #[serde(default)]
    pub lines: Vec<CostLine>,
    pub total_usd: f64,
}

/// Recorded costs and lines attributed to a managed resource and environment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedResourceCostBreakdown {
    pub managed_service_id: Option<String>,
    pub env_managed_resource_id: Option<String>,
    pub name: String,
    pub env: Option<String>,
    pub costs: BTreeMap<String, ResourceCost>,
    #[serde(default)]
    pub lines: Vec<CostLine>,
    pub total_usd: f64,
}

/// Per-app billing evidence returned by the cost-breakdown endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppCostBreakdownResponse {
    pub app_id: String,
    pub period: CostBreakdownPeriod,
    pub total_cost_usd: f64,
    pub services: Vec<ServiceCostBreakdown>,
    #[serde(default)]
    pub managed_resources: Vec<ManagedResourceCostBreakdown>,
    #[serde(default)]
    pub unattributed_cost_usd: f64,
    /// The app's sandboxes: billed on the org's Sandboxes line, not in `total_cost_usd`.
    #[serde(default)]
    pub sandboxes: Vec<SandboxCostBreakdown>,
    #[serde(default)]
    pub sandboxes_cost_usd: f64,
}

/// What one sandbox's machine billed in a window, from the ledger rows that name it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxCostBreakdown {
    pub sandbox_id: String,
    pub app_id: Option<String>,
    pub app_name: Option<String>,
    pub name: Option<String>,
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
    pub created_at: Option<String>,
    pub first_metered_at: String,
    pub last_metered_at: String,
    pub lines: Vec<CostLine>,
    pub total_cost_usd: f64,
}

/// The Sandboxes line's rows that name no sandbox (workspace storage, older segments).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnallocatedSandboxCost {
    pub lines: Vec<CostLine>,
    pub total_cost_usd: f64,
}

/// The org's sandboxes' costs in a window: the billing export by sandbox ID.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxCostsResponse {
    pub period: CostBreakdownPeriod,
    pub currency: String,
    pub status: String,
    pub settled_at: String,
    pub sandboxes: Vec<SandboxCostBreakdown>,
    pub unallocated: Option<UnallocatedSandboxCost>,
    pub total_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanLimitsResponse {
    pub plan: Option<String>,
    pub max_spend_cap_cents: Option<u64>,
}

// --- Org ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrgResponse {
    pub id: String,
    pub name: Option<String>,
    pub slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub my_role: Option<String>,
    pub plan: Option<String>,
    pub spend_cap: Option<u64>,
    pub current_period_spend_cents: Option<u64>,
    pub spend_cap_exceeded: Option<bool>,
    pub spend_cap_policy: Option<SpendCapPolicy>,
}

impl OrgResponse {
    /// Human-readable display name: prefers slug, falls back to name.
    pub fn display_name(&self) -> Option<&str> {
        self.slug.as_deref().or(self.name.as_deref())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListOrgsResponse {
    pub orgs: Vec<OrgResponse>,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListMembersResponse {
    pub members: Vec<OrgMember>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrgMember {
    pub user_id: String,
    pub email: String,
    pub role: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemberRoleResponse {
    pub email: String,
    pub role: String,
}

/// Response from creating an org invite. `invite_url` is a one-time link and is
/// treated as secret-shaped by the redactor (see `redact::SECRET_FIELD_NAMES`),
/// so it is redacted in `--json` output unless `--reveal-secrets` is passed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateInviteResponse {
    pub email: String,
    pub role: String,
    pub status: String,
    pub invite_url: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizationSsoDomain {
    pub domain: String,
    pub state: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganizationSsoLifecycle {
    Enabled,
    Disabled,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganizationSsoProviderState {
    Pending,
    Active,
    Inactive,
    Deleted,
    Invalid,
    ProviderUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganizationSsoProviderType {
    Saml,
    Oidc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganizationSsoEnforcementPolicy {
    Optional,
    Enforced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganizationSsoCredentialStatus {
    ExactCurrentSso,
    NotExactCurrentSso,
    NotApplicable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OrganizationSsoCredentialReason {
    NoBinding,
    SessionCredential,
    ExactCurrentBinding,
    PolicyEnforcedCredentialIncompatible,
    CredentialNotExactCurrentSso,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganizationSsoEnforcementAccess {
    NotRequired,
    Allowed,
    StepUpRequired,
    BindingUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganizationSsoProviderReachability {
    Reachable,
    Unavailable,
    NotConfigured,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OrganizationSsoNextAction {
    OpenSsoSetup,
    UseOrganizationSsoRecovery,
    CliReauthenticateWithOrgSso,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizationSsoStatusResponse {
    pub id: String,
    pub lifecycle: OrganizationSsoLifecycle,
    pub status: OrganizationSsoProviderState,
    pub provider_type: Option<OrganizationSsoProviderType>,
    pub domains: Vec<OrganizationSsoDomain>,
    pub enforcement_ready: bool,
    pub enforcement_policy: OrganizationSsoEnforcementPolicy,
    pub recovery_ready: bool,
    pub observed_at: Option<String>,
    pub directory: Option<OrganizationDirectoryStatus>,
}

/// The org's SCIM directory as floo last synced it. `status`, `provider_type`, and `issue`
/// stay strings: they are the provider's and the API's words, shown rather than branched on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizationDirectoryStatus {
    pub status: String,
    pub provider_type: String,
    pub synced_at: Option<String>,
    pub issue: Option<String>,
    pub people: u64,
    /// False while floo is not syncing it: the org is not on Enterprise or SSO is not enabled.
    pub syncing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizationSsoDoctorResponse {
    pub credential_status: OrganizationSsoCredentialStatus,
    pub credential_reason: OrganizationSsoCredentialReason,
    pub enforcement_access: OrganizationSsoEnforcementAccess,
    pub provider_reachability: OrganizationSsoProviderReachability,
    pub next_action: Option<OrganizationSsoNextAction>,
    pub status: Option<OrganizationSsoStatusResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizationSsoPortalSessionResponse {
    pub id: String,
    /// A live Admin Portal session for whoever holds it: emitted as `portal_url`, which the
    /// `--json` redactor treats as a secret unless `--reveal-secrets` is set.
    #[serde(rename(serialize = "portal_url"))]
    pub url: String,
    pub expires_in_seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizationSsoBrowserHandoff {
    pub organization_id: String,
    pub action: String,
    pub url: String,
}

// --- App ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvironmentSummary {
    pub name: String,
    pub url: Option<String>,
    /// GCP service account this environment runs as, for customers to grant
    /// access to private Google APIs. Only `GET /v1/apps/{id}/envs` carries
    /// it; null when the environment has no dedicated identity.
    #[serde(default)]
    pub runtime_service_account: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvironmentListResponse {
    pub envs: Vec<EnvironmentSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct App {
    pub id: String,
    pub name: String,
    pub org_id: Option<String>,
    pub status: Option<String>,
    #[serde(default)]
    pub lifecycle_state: Option<String>,
    pub url: Option<String>,
    pub created_at: Option<String>,
    #[serde(default)]
    pub envs: Vec<EnvironmentSummary>,
    /// The connected repo pushes deploy from; absent before one is connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<AppSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListAppsResponse {
    pub apps: Vec<App>,
    pub total: Option<u64>,
}

// --- Edge ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeRoute {
    pub id: String,
    pub host: String,
    pub path_prefix: String,
    pub env_id: Option<String>,
    pub env: Option<String>,
    pub env_slug: Option<String>,
    pub service_id: Option<String>,
    pub service_name: Option<String>,
    pub service_type: Option<String>,
    pub access_mode: String,
    pub api_key_enabled: bool,
    pub required_scope: Option<String>,
    pub source: String,
    pub source_of_truth: String,
    pub propagation_status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeRouteListResponse {
    pub routes: Vec<EdgeRoute>,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeCacheRule {
    pub path: String,
    pub ttl: u64,
    pub stale_while_revalidate: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeCacheEnvironment {
    pub env: String,
    pub env_slug: String,
    pub rules: Vec<EdgeCacheRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeCacheResponse {
    pub envs: Vec<EdgeCacheEnvironment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgePolicyRule {
    pub action: String,
    pub cidr: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgePolicyData {
    pub id: String,
    pub app_id: String,
    pub env: String,
    pub rules: Vec<EdgePolicyRule>,
    pub default_action: String,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

// --- Deploy ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureRootCause {
    pub stage: Option<String>,
    pub reason: Option<String>,
    #[serde(default)]
    pub details: Option<serde_json::Value>,
    #[serde(default)]
    pub first_failure_at: Option<String>,
    #[serde(default)]
    pub root_cause_event_excerpt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoalescedCommit {
    pub requested_commit_sha: String,
    pub source_repo_full_name: String,
    pub github_ref: String,
    pub created_at: String,
    #[serde(default)]
    pub resolved_at: Option<String>,
}

/// One API-authored deploy diagnostic, including actionable DNS or repair steps.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeployDiagnostic {
    pub id: String,
    pub step_name: Option<String>,
    pub service_name: Option<String>,
    pub code: String,
    pub severity: String,
    pub source: String,
    pub title: String,
    pub message: String,
    pub fix: String,
    pub knowledge_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deploy {
    pub id: String,
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub env_id: Option<String>,
    pub status: Option<String>,
    pub url: Option<String>,
    pub build_logs: Option<String>,
    pub created_at: Option<String>,
    pub triggered_by: Option<String>,
    pub commit_sha: Option<String>,
    #[serde(default)]
    pub coalesced_commits: Vec<CoalescedCommit>,
    #[serde(default)]
    pub diagnostics: Vec<DeployDiagnostic>,
    #[serde(default)]
    pub github_ref: Option<String>,
    #[serde(default)]
    pub env: Option<String>,
    #[serde(default)]
    pub preview_slug: Option<String>,
    #[serde(default)]
    pub source_branch: Option<String>,
    #[serde(default)]
    pub failure_category: Option<String>,
    #[serde(default)]
    pub failure_message: Option<String>,
    #[serde(default)]
    pub failure_step: Option<String>,
    #[serde(default)]
    pub failure_root_cause: Option<FailureRootCause>,
    #[serde(default)]
    pub failure_reason: Option<String>,
    #[serde(default)]
    pub failure_stage: Option<String>,
    #[serde(default)]
    pub failing_stage: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<DeployStep>,
}

/// One pipeline step of a deploy. A skipped step says why in `skip_reason`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeployStep {
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub skip_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListDeploysResponse {
    pub deploys: Vec<Deploy>,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub per_page: Option<u32>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub next_cursor: Option<String>,
    #[serde(default)]
    pub has_more: bool,
}

// --- Env Var ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvVar {
    pub key: String,
    pub value: Option<String>,
    pub masked_value: Option<String>,
    // Present on `env list` rows (the API serializes `service_id` per var); used
    // to label which service each var belongs to in the all-services read view.
    // `None` = app-level var. Absent on `env get` responses (defaults to None).
    #[serde(default)]
    pub service_id: Option<String>,
    // Write-only marker (#200 / getfloo/floo#1018): the API never returns this
    // row's value in plaintext. Absent on `env get` responses (a write-only row
    // refuses `get` with ENV_VAR_WRITE_ONLY before a body is ever built).
    #[serde(default)]
    pub is_secret: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListEnvVarsResponse {
    pub env_vars: Vec<EnvVar>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetEnvVarResponse {
    pub id: String,
    pub app_id: String,
    pub env_id: String,
    pub service_id: Option<String>,
    pub key: String,
    pub masked_value: Option<String>,
    #[serde(default)]
    pub is_secret: bool,
    pub created_at: String,
    pub updated_at: String,
}

// --- Service ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiRuntimeValues {
    pub cpu: Option<String>,
    pub memory: Option<String>,
    pub min_instances: Option<u64>,
    pub max_instances: Option<u64>,
    pub instances: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiRuntimeSources {
    pub cpu: Option<String>,
    pub memory: Option<String>,
    pub min_instances: Option<String>,
    pub max_instances: Option<String>,
    pub instances: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiRuntimeInstanceTotal {
    pub cpu: String,
    pub memory: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiRuntimeComponent {
    pub name: String,
    pub cpu: String,
    pub memory: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiRuntimePlan {
    pub env: Option<String>,
    pub service_type: String,
    pub availability: String,
    pub declared: ApiRuntimeValues,
    pub effective: ApiRuntimeValues,
    #[serde(default)]
    pub instance_total: Option<ApiRuntimeInstanceTotal>,
    #[serde(default)]
    pub components: Vec<ApiRuntimeComponent>,
    pub sources: ApiRuntimeSources,
    pub cpu_allocation: String,
    pub cpu_allocation_reason: String,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiService {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub service_type: Option<String>,
    pub status: Option<String>,
    pub ingress: Option<String>,
    /// The address clients actually use: the floo edge hostname for the
    /// selected environment, or an active custom domain. The server resolves
    /// it (`compute_service_display_urls`), which never returns a raw Cloud
    /// Run host. `None` when the service has no public surface — internal
    /// ingress, a worker/cron type, or an environment with no live surface.
    #[serde(default)]
    pub url: Option<String>,
    pub port: Option<u64>,
    #[serde(default)]
    pub cpu: Option<String>,
    #[serde(default)]
    pub memory: Option<String>,
    #[serde(default)]
    pub max_instances: Option<u64>,
    #[serde(default)]
    pub min_instances: Option<u64>,
    #[serde(default)]
    pub instances: Option<u64>,
    #[serde(default)]
    pub max_request_body_mb: Option<u64>,
    #[serde(default)]
    pub request_timeout_seconds: Option<u64>,
    #[serde(default)]
    pub runtime_plan: Option<ApiRuntimePlan>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListServicesResponse {
    pub services: Vec<ApiService>,
}

// --- Managed services ---
// Mirrors api/app/schemas/managed_services.py. Keep these in lock-step.

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedRedisEnvironmentHealth {
    pub status: String,
    pub reason: String,
    pub observed_at: Option<String>,
    pub remediation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedServiceSummary {
    pub id: String,
    pub app_id: String,
    #[serde(rename = "type")]
    pub service_type: String,
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub env_var_keys: Vec<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    #[serde(default)]
    pub dev_health: Option<ManagedRedisEnvironmentHealth>,
    #[serde(default)]
    pub prod_health: Option<ManagedRedisEnvironmentHealth>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListManagedServicesResponse {
    pub managed_services: Vec<ManagedServiceSummary>,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct CreateManagedServiceRequest<'a> {
    #[serde(rename = "type")]
    pub service_type: &'a str,
    pub name: &'a str,
}

/// Detail response. Deliberately skips `credentials` — the CLI must never print
/// plaintext secrets. If future behavior needs them, add a separate
/// deserialization path rather than exposing them here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedServiceDetail {
    pub id: String,
    pub app_id: String,
    #[serde(rename = "type")]
    pub service_type: String,
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub env_var_keys: Vec<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    #[serde(default)]
    pub dev_health: Option<ManagedRedisEnvironmentHealth>,
    #[serde(default)]
    pub prod_health: Option<ManagedRedisEnvironmentHealth>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageObjectVersion {
    pub object_path: String,
    pub generation: String,
    pub is_live: bool,
    pub size_bytes: u64,
    pub size_human: String,
    pub updated_at: Option<String>,
    pub created_at: Option<String>,
    pub content_type: Option<String>,
    pub etag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageObjectVersionsResponse {
    pub bucket_name: String,
    pub object_path: String,
    pub versions: Vec<StorageObjectVersion>,
    pub total_returned: u32,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageObjectRestoreResponse {
    pub bucket_name: String,
    pub object_path: String,
    pub restored_generation: String,
    pub live_generation: String,
    pub size_bytes: u64,
    pub size_human: String,
    pub content_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageObject {
    pub name: String,
    pub size_bytes: u64,
    pub size_human: String,
    pub updated_at: Option<String>,
    pub content_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageObjectsResponse {
    pub env: String,
    pub bucket_name: String,
    pub prefix: String,
    pub objects: Vec<StorageObject>,
    pub total_returned: u32,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageUsageResponse {
    pub env: String,
    pub bucket_name: String,
    pub object_count: u64,
    pub total_size_bytes: u64,
}

// --- Preview database branches ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewDatabaseBranch {
    pub id: Option<String>,
    pub managed_service_id: Option<String>,
    pub name: String,
    pub source_env: String,
    pub preview_slug: String,
    pub resource_status: String,
    pub hydration_mode: String,
    pub schema_name: Option<String>,
    pub role_name: Option<String>,
    pub base_schema_name: Option<String>,
    pub base_role_name: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub expires_at: Option<String>,
    pub reset_eligible: bool,
    pub reset_blocked_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewManagedResourceBranch {
    pub id: String,
    pub managed_service_id: Option<String>,
    pub resource_type: String,
    pub name: String,
    pub resource_key: String,
    pub source_env: String,
    pub preview_slug: String,
    pub resource_status: String,
    pub hydration_mode: String,
    pub schema_name: Option<String>,
    pub role_name: Option<String>,
    pub base_schema_name: Option<String>,
    pub base_role_name: Option<String>,
    pub database_id: Option<String>,
    pub bucket_name: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub expires_at: Option<String>,
    pub reset_eligible: bool,
    pub reset_blocked_reason: Option<String>,
    #[serde(default)]
    pub dev_prod_untouched: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewManagedResourceBranchListResponse {
    pub resources: Vec<PreviewManagedResourceBranch>,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewResource {
    pub id: String,
    #[serde(rename = "type")]
    pub resource_type: String,
    pub name: String,
    pub status: String,
    pub external_resource_id: Option<String>,
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewEnvironment {
    pub id: String,
    pub app_id: String,
    pub slug: String,
    pub source_branch: Option<String>,
    pub pr_number: Option<u32>,
    pub url: Option<String>,
    pub latest_deploy_id: Option<String>,
    pub latest_deploy_status: Option<String>,
    pub latest_commit_sha: Option<String>,
    pub ttl_hours: Option<u32>,
    pub expires_at: Option<String>,
    #[serde(default)]
    pub resources: Vec<PreviewResource>,
    #[serde(default)]
    pub database_branches: Vec<PreviewDatabaseBranch>,
    #[serde(default)]
    pub managed_resource_branches: Vec<PreviewManagedResourceBranch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewEnvironmentListResponse {
    pub previews: Vec<PreviewEnvironment>,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct CreatePreviewDeployRequest<'a> {
    pub environment: &'a str,
    pub branch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<&'a str>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub ref_name: Option<&'a str>,
}

// --- Preflight ---
// Mirrors api/app/schemas/preflight.py. Keep these two in lock-step.

#[derive(Debug, Clone, Serialize)]
pub struct DeclaredManagedService {
    #[serde(rename = "type")]
    pub service_type: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeclaredRuntimeService {
    pub name: String,
    #[serde(rename = "type")]
    pub service_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env_managed: Option<Vec<String>>,
    pub cpu: Option<String>,
    pub memory: Option<String>,
    pub min_instances: Option<u32>,
    pub max_instances: Option<u32>,
    pub instances: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeclaredState {
    pub managed_services: Vec<DeclaredManagedService>,
    #[serde(rename = "env")]
    pub environment: String,
    pub services: Vec<DeclaredRuntimeService>,
}

impl Default for DeclaredState {
    fn default() -> Self {
        Self {
            managed_services: Vec::new(),
            environment: "dev".to_string(),
            services: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PreflightRuntimeService {
    pub name: String,
    pub runtime_plan: ApiRuntimePlan,
}

/// Risk reported by preflight and destructive-command previews.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RiskMetadata {
    pub destructive: bool,
    pub data_loss: bool,
    pub tier: u8,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ManagedServicePlanItem {
    #[serde(rename = "type")]
    pub service_type: String,
    pub name: String,
    pub tier: Option<String>,
    pub managed_service_id: Option<String>,
    pub data_impact: Option<String>,
    pub risk: RiskMetadata,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ManagedServicesPlan {
    #[serde(default)]
    pub to_provision: Vec<ManagedServicePlanItem>,
    #[serde(default)]
    pub to_retry: Vec<ManagedServicePlanItem>,
    #[serde(default)]
    pub to_retain: Vec<ManagedServicePlanItem>,
    #[serde(default)]
    pub to_orphan: Vec<ManagedServicePlanItem>,
    #[serde(default)]
    pub to_deprovision: Vec<ManagedServicePlanItem>,
    #[serde(default)]
    pub in_flight_deprovisioning: Vec<ManagedServicePlanItem>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct PlanSummary {
    #[serde(default)]
    pub action_count: u32,
    #[serde(default)]
    pub destructive_count: u32,
    pub estimated_duration_seconds: Option<u32>,
}

/// A pending teardown with independent dev and prod deadlines from the server.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ScheduledDeprovisionItem {
    #[serde(rename = "type")]
    pub service_type: String,
    pub name: String,
    pub managed_service_id: String,
    pub dev_deprovision_after: Option<String>,
    pub prod_deprovision_after: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct PreflightPlan {
    #[serde(default)]
    pub managed_services: ManagedServicesPlan,
    #[serde(default)]
    pub runtime_services: Vec<PreflightRuntimeService>,
    #[serde(default)]
    pub scheduled_deprovisions: Vec<ScheduledDeprovisionItem>,
    #[serde(default)]
    pub summary: PlanSummary,
    #[serde(default)]
    pub destructive: bool,
    #[serde(default)]
    pub data_loss: bool,
}

// --- Domain ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Domain {
    pub hostname: String,
    pub status: Option<String>,
    #[serde(default)]
    pub dns_records: Vec<DnsRecord>,
    pub blocker: Option<String>,
    pub status_reason: Option<String>,
    pub service_name: Option<String>,
    pub ssl_status: Option<String>,
    pub verified: Option<bool>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DnsRecord {
    pub r#type: String,
    pub name: String,
    pub value: String,
    pub purpose: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListDomainsResponse {
    pub domains: Vec<Domain>,
}

// --- Logs ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp: Option<String>,
    pub severity: Option<String>,
    pub message: Option<String>,
    pub deployment_id: Option<String>,
    pub request_id: Option<String>,
    pub labels: Option<serde_json::Value>,
    pub service_name: Option<String>,
    pub cron_job_name: Option<String>,
    pub deploy_context: Option<serde_json::Value>,
    pub severity_class: Option<String>,
    pub lifecycle_noise: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogsResponse {
    pub logs: Vec<LogEntry>,
    pub total: Option<i32>,
    pub app_name: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub next_cursor: Option<String>,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestLogEntry {
    pub timestamp: String,
    pub method: String,
    pub path: Option<String>,
    pub host: Option<String>,
    pub status_code: i32,
    pub latency_ms: i32,
    pub access_mode: String,
    pub user_identity: Option<String>,
    /// Why floo's gateway answered the request itself, e.g. `edge_policy`,
    /// `session_cookie_missing` (no session cookie sent) or `sign_in_required`
    /// (the cookie was refused). Absent when the app answered.
    pub rejection_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestLogsResponse {
    pub requests: Vec<RequestLogEntry>,
    pub total: i32,
    pub app_name: String,
    /// Pass back as `cursor` for the next, older page; absent on the last page.
    pub next_cursor: Option<String>,
}

// --- Release ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub release_number: Option<u64>,
    pub tag: Option<String>,
    pub commit_sha: Option<String>,
    pub promoted_by: Option<String>,
    pub created_at: Option<String>,
    pub deploy_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListReleasesResponse {
    pub releases: Vec<Release>,
    /// Every release the app has, across pages.
    #[serde(default)]
    pub total: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromoteResponse {
    pub tag: String,
    pub release_url: Option<String>,
}

// --- GitHub ---

// --- Dev Session ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DevSessionService {
    pub name: String,
    /// Omission retains server defaults; an empty list explicitly detaches all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed: Option<Vec<String>>,
    /// Port is required for `floo dev` (used for cross-service discovery vars).
    /// Omit (None) for `floo run` one-shot mode — the API skips discovery in that case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DevSessionResponse {
    pub session_id: String,
    pub services: HashMap<String, HashMap<String, String>>,
    pub postgres_authorized: bool,
    /// Keys withheld from the env maps because their rows are write-only
    /// (the API also injects FLOO_WITHHELD_SECRET_KEYS into affected maps).
    #[serde(default)]
    pub withheld_secret_keys: Vec<String>,
}

// --- Cron Jobs ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CronJobResponse {
    pub id: String,
    pub name: String,
    pub schedule: String,
    pub command: String,
    pub service_name: String,
    pub timeout: u32,
    pub enabled: bool,
    pub last_run_at: Option<String>,
    pub last_status: Option<String>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CronJobListResponse {
    pub cron_jobs: Vec<CronJobResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CronJobRunResponse {
    pub name: String,
    pub triggered: bool,
    pub message: Option<String>,
}

// --- Doctor (`floo doctor accounts`) ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountsDoctorRoute {
    pub host: String,
    pub path_prefix: String,
    pub backend_url: String,
    pub serving_access_mode: String,
    pub expected_access_mode: String,
    pub floo_endpoints_wired: bool,
    pub identity_headers_injected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountsDoctorRequested {
    pub access_mode: String,
    pub access_policy: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountsDoctorLatestDeploy {
    pub id: String,
    pub status: String,
    pub requested_app_access_mode: Option<String>,
    pub propagated: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountsDoctorDrift {
    /// Drift kind from the API. `String` (not enum) so a CLI built against
    /// an older schema doesn't refuse to render new drift kinds — the API
    /// owns the closed set; the CLI tolerates additions.
    pub kind: String,
    pub summary: String,
    pub likely_fix: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountsDoctorResponse {
    pub app_id: String,
    pub app_name: String,
    pub requested: AccountsDoctorRequested,
    pub serving: Vec<AccountsDoctorRoute>,
    pub latest_deploy: Option<AccountsDoctorLatestDeploy>,
    /// Single health verdict (#1156). `Option` + `#[serde(default)]` so a
    /// response from an API predating this field deserializes as `None` instead
    /// of erroring. The command does not trust the incoming value: it derives
    /// the verdict from `drift` (the evidence it renders) and canonicalizes it
    /// back onto this field, so the emitted body always carries a definitive
    /// bool that agrees with both the drift list and the exit code.
    #[serde(default)]
    pub drift_detected: Option<bool>,
    pub drift: Vec<AccountsDoctorDrift>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedServiceDoctorIssue {
    pub resource_id: String,
    pub resource_kind: String,
    #[serde(rename = "type")]
    pub service_type: String,
    pub name: String,
    pub env: String,
    pub status: String,
    pub reason: String,
    pub observed_at: Option<String>,
    pub remediation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedServicesDoctorResponse {
    pub app_id: String,
    pub app_name: String,
    pub checked_envs: usize,
    pub degraded_detected: bool,
    pub issues: Vec<ManagedServiceDoctorIssue>,
}

// --- Analytics ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsSummary {
    pub total_requests: i64,
    pub total_errors: i64,
    pub error_rate: f64,
    pub avg_latency_ms: Option<i64>,
    pub p95_latency_ms: Option<i64>,
    pub unique_users: Option<i64>,
    // Requests the gateway answered without proxying to the backend (rejections
    // + gateway-owned endpoints). Explains why latency is measured over fewer
    // requests than total. `#[serde(default)]` keeps the CLI working against an
    // API that predates the field (None = unknown).
    #[serde(default)]
    pub gateway_handled_requests: Option<i64>,
    pub status_code_breakdown: Option<HashMap<String, i64>>,
    // {rejection_reason: count} over gateway-rejected requests (#1358), e.g.
    // {"edge_policy": 42}. `default` keeps the CLI working against an API
    // that predates the field.
    #[serde(default)]
    pub rejection_breakdown: Option<HashMap<String, i64>>,
    pub total_apps_with_traffic: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppAnalyticsResponse {
    pub app_id: Option<String>,
    pub period: Option<String>,
    pub summary: AnalyticsSummary,
    #[serde(default)]
    pub time_series: Vec<TimeSeriesPoint>,
    #[serde(default)]
    pub top_users: Vec<TopUser>,
    // org-level response reuses this struct and supplies `apps`; for app-level
    // it stays an empty array. `#[serde(default)]` keeps it [] in JSON output
    // instead of null.
    #[serde(default)]
    pub apps: Vec<AppAnalyticsEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimeSeriesPoint {
    pub period_start: String,
    pub request_count: i64,
    #[serde(default)]
    pub error_count: i64,
    #[serde(default)]
    pub error_rate: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopUser {
    pub identity: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppAnalyticsEntry {
    pub app_id: Option<String>,
    pub app_name: String,
    pub total_requests: i64,
    pub total_errors: i64,
    pub error_rate: f64,
    pub avg_latency_ms: Option<i64>,
}

// --- Notification preferences ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationPreference {
    pub category: String,
    pub label: String,
    pub description: String,
    pub enabled: bool,
    // True while inheriting the system default; false once the user has chosen.
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationPreferencesResponse {
    pub preferences: Vec<NotificationPreference>,
}

#[cfg(test)]
mod managed_services_doctor_tests {
    use super::{ManagedServiceSummary, ManagedServicesDoctorResponse};

    #[test]
    fn response_deserializes_redacted_issue_contract() {
        let response: ManagedServicesDoctorResponse = serde_json::from_value(serde_json::json!({
            "app_id": "app-1",
            "app_name": "payments",
            "checked_envs": 2,
            "degraded_detected": true,
            "issues": [{
                "resource_id": "redis-1",
                "resource_kind": "managed_service",
                "type": "redis",
                "name": "default",
                "env": "prod",
                "status": "throttled",
                "reason": "throttle_daily_limit",
                "observed_at": "2026-07-24T17:00:00Z",
                "remediation": "Increase the Upstash daily request allowance."
            }]
        }))
        .expect("doctor response deserializes");

        assert!(response.degraded_detected);
        assert_eq!(response.issues[0].service_type, "redis");
        assert_eq!(response.issues[0].reason, "throttle_daily_limit");
    }

    #[test]
    fn services_response_deserializes_redis_environment_health() {
        let service: ManagedServiceSummary = serde_json::from_value(serde_json::json!({
            "id": "redis-1",
            "app_id": "app-1",
            "type": "redis",
            "name": "default",
            "status": "ready",
            "env_var_keys": ["REDIS_URL"],
            "created_at": "2026-07-24T17:00:00Z",
            "updated_at": "2026-07-24T17:00:00Z",
            "dev_health": {
                "status": "healthy",
                "reason": "healthy",
                "observed_at": "2026-07-24T17:00:00Z",
                "remediation": null
            },
            "prod_health": {
                "status": "throttled",
                "reason": "throttle_daily_limit",
                "observed_at": "2026-07-24T17:00:00Z",
                "remediation": "Contact floo support."
            }
        }))
        .expect("managed service response deserializes");

        assert_eq!(
            service.prod_health.expect("prod health").status,
            "throttled"
        );
    }
}

#[cfg(test)]
mod billing_tests {
    use super::{OrgResponse, PlanLimitsResponse};
    use crate::output;

    #[test]
    fn org_json_round_trips_future_policy() {
        output::set_json_mode(false);
        output::set_dry_run_mode(false);
        let org: OrgResponse = serde_json::from_value(serde_json::json!({
            "id": "org-1",
            "spend_cap_policy": "future_policy",
        }))
        .unwrap();
        let payload = serde_json::to_value(org).unwrap();
        assert_eq!(payload["spend_cap_policy"], "future_policy");
    }

    #[test]
    fn org_json_round_trips_alerts_only_policy() {
        output::set_json_mode(false);
        output::set_dry_run_mode(false);
        let org: OrgResponse = serde_json::from_value(serde_json::json!({
            "id": "org-1",
            "spend_cap_policy": "alerts_only",
        }))
        .unwrap();
        let payload = serde_json::to_value(org).unwrap();
        assert_eq!(payload["spend_cap_policy"], "alerts_only");
    }

    #[test]
    fn plan_limits_accepts_null_plan() {
        output::set_json_mode(false);
        output::set_dry_run_mode(false);
        let limits: PlanLimitsResponse = serde_json::from_value(serde_json::json!({
            "plan": null,
            "max_spend_cap_cents": null,
        }))
        .expect("null plan deserializes");

        assert_eq!(limits.plan, None);
    }

    #[test]
    fn org_accepts_null_plan() {
        output::set_json_mode(false);
        output::set_dry_run_mode(false);
        let org: OrgResponse = serde_json::from_value(serde_json::json!({
            "id": "org-1",
            "plan": null,
        }))
        .expect("null plan deserializes");

        assert_eq!(org.plan, None);
    }
}
