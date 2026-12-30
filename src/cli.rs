use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use crate::commands;
use crate::constants::VERSION;
use crate::output;

#[derive(Parser)]
#[command(
    name = "floo",
    about = "Manage and observe web apps. Deploys are git-driven.",
    version = VERSION,
)]
pub struct Cli {
    /// Output JSON to stdout (for agents).
    #[arg(long, global = true)]
    pub json: bool,

    /// Emit secret-shaped values verbatim in `--json` output instead of
    /// `***REDACTED***`. The default redaction protects agents that pipe
    /// stdout into transcripts and logs. Use this only when you control
    /// where the JSON goes (e.g. a local script that pipes into a file
    /// outside any agent context). The top-level `contains_secrets`
    /// marker still fires either way so harnesses can refuse the
    /// payload.
    #[arg(long, global = true)]
    pub reveal_secrets: bool,

    /// Run this one command in another org you belong to (slug or ID).
    /// Unlike `floo orgs switch`, nothing is saved: other shells and later
    /// commands keep the saved org.
    #[arg(long, global = true, value_name = "SLUG_OR_ID")]
    pub org: Option<String>,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Args)]
pub struct PreflightArgs {
    /// Preview what the command would do without executing it.
    #[arg(long = "preflight", alias = "dry-run")]
    pub dry_run: bool,
}

#[derive(Subcommand)]
pub enum Commands {
    /// View traffic analytics for an app or org.
    Analytics {
        /// App name or ID (positional). Omit for org-level overview.
        app: Option<String>,

        /// App name or ID — `--app` form, consistent with `floo logs`. Takes
        /// precedence over the positional argument if both are given.
        #[arg(short = 'a', long = "app")]
        app_flag: Option<String>,

        /// Time period: 7d, 30d, or 90d.
        #[arg(short, long, default_value = "30d", value_parser = ["7d", "30d", "90d"])]
        period: String,
    },

    /// Initialize a new floo project (creates config files).
    #[command(after_help = "\
Examples:
  floo init my-app                         Scaffold config in current directory
  floo init my-app --path ./project        Scaffold config in ./project")]
    Init {
        /// App name (required in non-interactive/JSON mode).
        name: Option<String>,

        /// Project directory.
        #[arg(short, long, default_value = ".")]
        path: PathBuf,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// Run all services locally with managed-service credentials.
    ///
    /// `--json` redacts secret-shaped values (DATABASE_URL, REDIS_URL,
    /// SECRET_KEY_BASE, etc.) by default and stamps the payload with
    /// `contains_secrets: true` so agent harnesses can refuse it. Pass
    /// `--reveal-secrets` only when you control where the JSON goes
    /// (a local script piping into a file outside any agent context).
    #[command(after_help = "\
Examples:
  floo dev                                              Start all services defined in floo.app.toml
  floo dev --app my-app                                 Explicitly specify the app
  floo dev --fixture-user you@example.com               Front each accounts-mode service with a local
                                                        proxy that injects X-Floo-User-* identity
                                                        headers, mirroring what floo's gateway does
                                                        in production. Prints both the raw service
                                                        URL and the auth-proxied URL.")]
    Dev {
        /// App name or ID. Overrides the app name in floo.app.toml, but the
        /// file itself is still required for service definitions.
        #[arg(short, long)]
        app: Option<String>,

        /// Email of the fixture user to inject as X-Floo-User-Email on every
        /// request to an accounts-mode service. When set, `floo dev` starts a
        /// local proxy in front of each accounts-mode service that adds the
        /// four identity headers (Email/Id/Name/Role) so your app sees the
        /// same shape it sees in production behind the floo gateway.
        ///
        /// No effect on non-accounts-mode apps.
        #[arg(long, value_name = "EMAIL")]
        fixture_user: Option<String>,

        /// Fixture user id to inject as X-Floo-User-Id (default: dev-fixture-<email-localpart>).
        #[arg(long, value_name = "ID", requires = "fixture_user")]
        fixture_id: Option<String>,

        /// Fixture user display name to inject as X-Floo-User-Name (default: the email).
        #[arg(long, value_name = "NAME", requires = "fixture_user")]
        fixture_name: Option<String>,

        /// Fixture user role to inject as X-Floo-User-Role (default: "member").
        #[arg(long, value_name = "ROLE", requires = "fixture_user")]
        fixture_role: Option<String>,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// Run a one-shot command with a service's managed env vars injected.
    ///
    /// Creates a scoped dev session to fetch and inject the service's managed env
    /// vars (DATABASE_URL, REDIS_URL, and any custom vars set via `floo env`),
    /// runs the command in the service's directory, then tears down the session
    /// when the command exits.
    ///
    /// Exit code propagates exactly — a failing test suite returns non-zero.
    #[command(after_help = "\
Examples:
  floo run --service api -- pytest tests/unit/        Run tests with api env vars
  floo run --service worker -- python seed.py         Run a script with worker env vars
  floo run --service api --json -- pytest             Machine-readable exit code")]
    Run {
        /// Service name to inject env vars for (from floo.app.toml).
        #[arg(long = "service", visible_alias = "services", required = true)]
        service: String,

        /// App name or ID. Overrides the app name in floo.app.toml, but the
        /// file itself is still required for service definitions.
        #[arg(short, long)]
        app: Option<String>,

        /// The command to run (everything after --).
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },

    /// Deploy this repository to dev: from its GitHub repo, or a copy floo hosts.
    #[command(after_help = "\
Examples:
  floo deploy                              Deploy the repository in the current directory
  floo deploy ./my-app                     Deploy ./my-app
  floo deploy --github                     No remote yet: create a private GitHub repo with gh
  floo deploy --hosted                     Let floo host a copy even when the folder has a remote
  floo deploy --name shop-2                Use another app name (written to floo.app.toml)
  floo deploy --preflight --json           Check the config and show the plan; nothing is created or pushed
  floo deploy --rebuild --app my-app       Build the app's current commit again
  floo deploy --restart --app my-app       Apply env var changes without a build

floo asks the API where the code deploys from, then creates, connects or pushes.
A folder that pushes to github.com deploys from that repo; a folder with no remote
gets a copy floo hosts, unless --github. The default branch deploys dev; any other branch gets a preview
URL and leaves dev alone. Every stop creates nothing and names the fix. Commit
your changes first.

--rebuild and --restart act on an app that already has a dev deploy and push
nothing: --rebuild builds the connected branch's current commit again, and
--restart starts the running image again with the current env vars.")]
    #[command(group(clap::ArgGroup::new("redeploy").args(["rebuild", "restart"])))]
    Deploy {
        /// Repository root holding floo.app.toml.
        #[arg(default_value = ".")]
        path: PathBuf,

        /// With no git remote, create a private GitHub repo in your account (needs gh).
        #[arg(long, conflicts_with = "hosted")]
        github: bool,

        /// Let floo host a copy of the code instead of deploying from GitHub.
        #[arg(long)]
        hosted: bool,

        /// App name to deploy as; written to floo.app.toml and committed once accepted.
        #[arg(long)]
        name: Option<String>,

        /// With --preflight: the environment whose runtime values to resolve.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod", "preview"], requires = "dry_run")]
        env: String,

        /// Build the app's current commit again and deploy it to dev; pushes nothing.
        #[arg(long, conflicts_with_all = ["github", "hosted", "name"])]
        rebuild: bool,

        /// Restart dev with the current env vars, without a build; pushes nothing.
        #[arg(long, conflicts_with_all = ["github", "hosted", "name"])]
        restart: bool,

        /// With --rebuild or --restart: the app, when not the one in floo.app.toml.
        #[arg(short, long, requires = "redeploy")]
        app: Option<String>,

        /// With --rebuild or --restart: only these services (repeatable, or comma-separated).
        #[arg(
            short,
            long = "service",
            visible_alias = "services",
            value_delimiter = ',',
            requires = "redeploy"
        )]
        services: Vec<String>,

        /// With --rebuild: declare no migrations are pending and skip the MIGRATE step.
        ///
        /// The platform takes you at your word: if you're wrong, the new image
        /// boots against an unmigrated schema. The deploy records MIGRATE as
        /// SKIPPED (not SUCCESS) so the audit trail is unambiguous about whether
        /// migrations ran. A restart never migrates, because the image already did.
        #[arg(long, requires = "rebuild", conflicts_with = "restart")]
        skip_migrations: bool,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// Deploy an app from your GitHub repo; an app floo hosts moves there with its history.
    #[command(after_help = "\
Examples:
  floo connect acme/storefront                 The app in floo.app.toml deploys from acme/storefront
  floo connect acme/storefront --app shop      Another app
  floo connect acme/storefront --branch trunk  Deploy dev from trunk

For an app floo hosts, create an empty repo first (gh repo create acme/storefront
--private). floo pushes every branch and tag into it with your git credentials,
switches the app, archives the hosted repo and repoints this folder's remote.
URLs, env vars and databases stay. An app that doesn't exist yet is created on
the repo.")]
    Connect {
        /// GitHub repository, as owner/name.
        repo: String,

        /// App ID or name. Defaults to the app in floo.app.toml, then the repo's name.
        #[arg(short, long)]
        app: Option<String>,

        /// Branch that deploys dev. Defaults to the app's current branch, then main.
        #[arg(long)]
        branch: Option<String>,
    },

    /// Show whether this folder's commit is live on dev, and if not, why and what to do.
    #[command(after_help = "\
Examples:
  floo status                      This folder's HEAD
  floo status --commit 4f2a9c1     Another commit
  floo status --app my-app         The newest dev deploy of an app
  floo status --wait               Follow the deploy until it finishes
  floo status --preview feat-foo   A preview: its deploy, URL and resource branches")]
    Status {
        /// App ID or name. Defaults to the app in floo.app.toml and the folder's HEAD.
        #[arg(short, long)]
        app: Option<String>,

        /// Commit to ask about (a short SHA works inside the repository).
        #[arg(short, long)]
        commit: Option<String>,

        /// Follow the deploy (waiting up to 120s for it to appear) until it
        /// finishes, then report. Exits 1 when it fails.
        #[arg(long)]
        wait: bool,

        /// A preview instead of dev: its slug, source branch, preview URL, or
        /// unambiguous #PR. Shows its latest deploy, URL and resource branches.
        #[arg(long, conflicts_with_all = ["commit", "wait"])]
        preview: Option<String>,
    },

    /// Release the version live on dev to prod. Only apps that use a prod environment need this.
    #[command(after_help = "\
Examples:
  floo promote                     The app in floo.app.toml
  floo promote --app my-app --tag v1.2.0

An app floo hosts is promoted here. An app on your own GitHub repo ships to
prod when you cut a GitHub release; floo prints the `gh release create` command.")]
    Promote {
        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Release tag (auto-generated if omitted).
        #[arg(short, long)]
        tag: Option<String>,
    },

    /// Roll an app back to a previous deploy.
    ///
    /// Tier-2 destructive: interactive prompts `y/N`; non-interactive
    /// requires `--yes` to confirm.
    #[command(after_help = "\
Examples:
  floo rollback my-app abc123      Serve deploy abc123 again (find IDs with floo deploys)")]
    Rollback {
        /// App name or ID.
        app: String,

        /// Deploy ID to roll back to.
        deploy_id: String,

        /// Skip the y/N prompt. Required in non-interactive contexts.
        #[arg(long, alias = "force")]
        yes: bool,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// Clone the repository of an app floo hosts, with push access through floo.
    #[command(after_help = "\
Examples:
  floo clone client-portal         Clone into ./client-portal, then read AGENTS.md
  floo clone client-portal ./src   Clone into ./src

The clone uses a repo-local credential helper at the current floo binary's
absolute path. Git fetches one-hour push tokens through floo; tokens are never
cached. An app on your own GitHub repo clones from GitHub as usual.")]
    Clone {
        /// App name or ID.
        app: String,

        /// Destination directory (defaults to the app name).
        dir: Option<PathBuf>,
    },

    /// Credential helper used by git; stdout is the git protocol, even with --json.
    #[command(hide = true)]
    GitCredential {
        #[arg(value_parser = ["get", "store", "erase"])]
        operation: String,
    },

    /// Deploy history for an app, newest first (no build logs).
    #[command(
        name = "deploys",
        after_help = "\
Examples:
  floo deploys --app my-app                 Show deploy history
  floo deploys --app my-app --env dev --json
  floo logs build <id> --follow             Stream a deploy's build logs
  floo status --wait --app my-app           Follow a deploy until it finishes

A prod deploy shows the release it shipped. Push to the connected GitHub
branch to deploy; `floo deploy --rebuild` builds the current commit again."
    )]
    Deploys {
        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Only deploys of this environment.
        #[arg(long, value_parser = ["dev", "prod", "preview"])]
        env: Option<String>,

        /// Maximum deploy rows to return.
        #[arg(long, default_value_t = 20)]
        limit: u32,

        /// Continue from a previous next_cursor value.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// List and manage preview sandboxes. `floo deploy` on a branch other than the default one creates its preview.
    #[command(
        name = "previews",
        subcommand,
        after_help = "\
Examples:
  floo previews list --app my-app --json
  floo status --preview feat-foo-abcde --app my-app
  floo logs --preview feat-foo-abcde --app my-app
  floo previews reset feat-foo-abcde --app my-app --resource postgres:default --yes
  floo previews delete --app my-app feat-foo-abcde --yes

A preview deploys the branch's pushed commit; dirty local files are not
uploaded."
    )]
    Previews(PreviewsSubcommands),

    /// Authenticate and manage your account.
    #[command(subcommand)]
    Auth(AuthCommands),

    /// Manage your organization.
    #[command(subcommand)]
    Orgs(OrgsCommands),

    /// Old path of the git credential helper. Clones made before `floo clone`
    /// still name it in their git config.
    #[command(subcommand, hide = true)]
    Projects(ProjectsCommands),

    /// Manage billing and spend caps.
    #[command(subcommand)]
    Billing(BillingCommands),

    /// Manage your apps.
    #[command(
        subcommand,
        after_help = "\
Examples:
  floo apps list --json                    List all apps
  floo apps show my-app --json             App details and service info
  floo apps delete my-app                  Delete (typed-name confirmation)
  floo apps delete my-app --yes-i-know-this-destroys-data  Skip prompt (CI-only)"
    )]
    Apps(AppsCommands),

    /// Manage environment variables.
    #[command(
        subcommand,
        after_help = "\
Examples:
  floo env set API_KEY=secret --app my-app           Set an env var
  floo env set API_KEY=secret --app my-app --restart  Set and restart
  floo env list --app my-app --json                   List all env vars
  floo env import .env --app my-app                   Import from .env file"
    )]
    Env(EnvCommands),

    /// Send your apps' email from your own domain.
    #[command(
        subcommand,
        name = "email-domains",
        after_help = "\
Examples:
  floo email-domains add example.com       Add a domain and print its DNS records
  floo email-domains verify example.com    Check the records after you publish them
  floo email-domains list --json           Every domain and its status
  floo email-domains remove example.com    Go back to floo's sender

Then set `email_from = \"accounts@example.com\"` under [managed.<db>.users] in
floo.app.toml. Until the domain is verified, sign-in codes come from
noreply@auth.getfloo.app."
    )]
    EmailDomains(EmailDomainsCommands),

    /// Run your GitHub Actions jobs in floo sandboxes.
    #[command(
        subcommand,
        after_help = "\
Examples:
  floo runners connect          Install floo Runners on GitHub and connect it here
  floo runners list --json      Connected GitHub accounts and the labels to use

Then set `runs-on: floo-2vcpu-ubuntu-2404` on a job. Each job runs in a fresh
sandbox and bills as one (Pro and up)."
    )]
    Runners(RunnersCommands),

    /// View and tune which emails floo sends you.
    #[command(
        subcommand,
        after_help = "\
Examples:
  floo notifications list                     Show your email settings
  floo notifications list --json              Machine-readable for agents
  floo notifications set deploy_success on    Email me on every successful deploy
  floo notifications set billing off          Stop spend-cap warning emails

Run `floo notifications list` to see the available categories."
    )]
    Notifications(NotificationsCommands),

    /// Manage services for an app.
    #[command(subcommand)]
    Services(ServicesCommands),

    /// List, measure, remove, and recover objects in floo-managed storage.
    #[command(
        subcommand,
        after_help = "Examples:\n  floo storage ls assets/ --app my-app --env dev\n  floo storage usage --app my-app --env prod\n  floo storage rm assets/logo.png --app my-app --yes\n  floo storage versions assets/logo.png --app my-app\n  floo docs storage"
    )]
    Storage(StorageCommands),

    /// Inspect custom domains declared in floo.app.toml.
    #[command(
        subcommand,
        after_help = "Declare [domains.\"<host>\"] in floo.app.toml. A domain belongs to prod
by default; `environment = \"dev\"` attaches it to dev instead, and that
environment's deploy applies it. Publish the DNS records printed by the deploy
or `floo domains show <host>`, then run `floo domains watch <host>`. Remove the
block to retire the domain."
    )]
    Domains(DomainsCommands),

    /// Inspect edge routing and access policy for an app.
    #[command(
        subcommand,
        after_help = "\
Examples:
  floo edge routes list --app my-app
  floo edge routes list --app my-app --env prod --json"
    )]
    Edge(EdgeCommands),

    /// View runtime logs and build logs for an app.
    #[command(after_help = "\
Examples:
  floo logs query --app my-app --since 1h         Query stored runtime logs
  floo logs query --app my-app --deployment latest --json
  floo logs tail --app my-app --env prod          Stream runtime logs
  floo logs --app my-app --live                   Backwards-compatible tail
  floo logs --preview feat-foo --app my-app       Runtime logs of a preview
  floo logs build --app my-app --follow           Build logs of the latest deploy
  floo logs build --preview feat-foo --app my-app Build logs of a preview")]
    Logs {
        #[command(subcommand)]
        command: Option<Box<LogsSubcommands>>,

        #[command(flatten)]
        options: LogsOptions,
    },

    /// Install the floo documentation skill for coding assistants.
    #[command(subcommand)]
    Skills(SkillsCommands),

    /// Send feedback, report bugs, or request features.
    #[command(after_help = "\
Examples:
  floo feedback \"deploy logs are hard to read\"
  floo feedback --category bug \"deploys fail when Dockerfile is missing\"
  floo feedback --category feature_request \"add support for monorepos\"
  floo feedback --app my-app \"this app crashes on startup\"
  floo feedback --json \"friction with env var sync\" --category friction")]
    Feedback {
        /// Your feedback message.
        #[arg(allow_hyphen_values = true)]
        message: String,

        /// Category: bug, friction, feature_request, or general.
        #[arg(short, long, default_value = "general", value_parser = ["bug", "friction", "feature_request", "general"])]
        category: String,

        /// App name (attach feedback to a specific app).
        #[arg(short, long)]
        app: Option<String>,

        /// Extra context, up to 10,000 characters (error output, reproduction steps, etc.).
        #[arg(long)]
        context: Option<String>,
    },

    /// Find web documentation URLs. Run `floo docs` without a topic for the index.
    #[command(after_help = "\
Run `floo docs` for the web documentation index.
Run `floo docs --json` for topic URLs and metadata.
Read the returned URL for guidance; page content is not bundled or version-pinned.")]
    Docs {
        /// Documentation topic whose URL to print. Omit for the index.
        topic: Option<String>,
    },

    /// Query, inspect, export, and import an app's managed database.
    #[command(
        subcommand,
        after_help = "\
Examples:
  floo db query --app my-app \"SELECT * FROM users LIMIT 10\"
  floo db schema --app my-app
  floo db dump --app my-app --env prod -o my-app.sql
  floo db import app.sql --app my-app"
    )]
    Db(DbCommands),

    /// List and trigger scheduled cron jobs for an app.
    #[command(
        subcommand,
        long_about = "\
List and trigger scheduled cron jobs for an app.

Cron jobs are declared in floo.app.toml under [cron.<name>] sections — they
are not created with the CLI. This command surface is read-only (`list`, `show`)
plus manual trigger (`run`); jobs are reconciled from config on every deploy.

See `floo docs app-toml` (look for 'Cron Jobs') for the full [cron.<name>]
schema, or https://getfloo.com/docs/guides/cron-jobs for the long-form guide.",
        after_help = "\
Examples:
  floo cron list --app my-app              List all cron jobs and their last run status
  floo cron show daily-report --app my-app  Show details for a single cron job
  floo cron run daily-report --app my-app  Run a cron job now and wait for its result

Schedules are declared in floo.app.toml under [cron.<name>]. This CLI is
read-only + manual trigger; new jobs are added by editing config and deploying."
    )]
    Cron(CronCommands),

    /// Inspect agent events: failed deploys and repeating runtime errors.
    #[command(subcommand)]
    Events(EventsCommands),

    /// Create sandboxes, run commands and copy files in them, find them, and end them.
    #[command(
        subcommand,
        after_help = "\
Examples:
  floo sandboxes create --app agents            Prints the new sandbox's id
  floo sandboxes exec sb-abc123 -- python -c 'print(1 + 1)'
  floo sandboxes cp ./app.py sb-abc123:/work/app.py
  floo sandboxes cp sb-abc123:/work/out.json ./out.json
  floo sandboxes ls sb-abc123 /work
  floo sandboxes list --app agents --tag task=build
  floo sandboxes logs sb-abc123                 What its own command printed last
  floo sandboxes tag sb-abc123 task=build user=ada
  floo sandboxes terminate sb-abc123            End it (asks you to type its id)

Programs do the same with the floo-sandbox SDK (pip or npm)."
    )]
    Sandboxes(SandboxesCommands),

    /// Diagnose an app's posture in one round trip.
    #[command(
        subcommand,
        long_about = "\
Diagnose an app's posture in one round trip.

Read-only diagnostic surface — answers questions like 'why isn't accounts
mode active?' without requiring agents to curl the gateway, parse request
logs, and join four database tables by hand.

The endpoint is intentionally narrow: no env-var values, no secret
material, no runtime audit payloads. Those live on dedicated surfaces."
    )]
    Doctor(DoctorCommands),

    /// List all commands (structured for agents in --json mode).
    #[command(name = "commands")]
    Discover,

    /// Check for updates and print the installed CLI version.
    Version,

    /// Update the CLI binary in-place.
    ///
    /// Downloads the target release and overwrites the file at `floo`'s current path
    /// on disk. There is no automatic rollback — to revert, reinstall the desired
    /// version with the installer or download the binary directly. Use `--preflight` to
    /// preview the release without touching the binary.
    Update {
        /// Specific release tag to install (e.g. v0.2.0).
        #[arg(long)]
        version: Option<String>,

        #[command(flatten)]
        preflight: PreflightArgs,
    },
}

#[derive(Args, Clone)]
pub struct LogsOptions {
    /// App name or ID (overrides config file).
    #[arg(short, long)]
    app: Option<String>,

    /// Number of log lines to show (max 500; higher values are capped).
    #[arg(short, long, visible_alias = "limit", default_value = "100")]
    tail: u32,

    /// Show logs since a time (e.g., 1h, 30m, 2d, or ISO timestamp).
    #[arg(short, long)]
    since: Option<String>,

    /// With --requests: show requests before this ISO 8601 time, which must
    /// carry a timezone (e.g. 2026-12-09T20:00:00Z). Exclusive.
    #[arg(long)]
    until: Option<String>,

    /// Filter to errors only (shorthand for --severity ERROR).
    #[arg(short, long)]
    error: bool,

    /// Exact severity level (DEFAULT, DEBUG, INFO, WARNING, ERROR, CRITICAL).
    #[arg(long)]
    severity: Option<String>,

    /// Filter logs to specific services (repeatable, or comma-separated).
    #[arg(long = "service", visible_alias = "services", value_delimiter = ',')]
    services: Vec<String>,

    /// Filter logs to a specific cron job by name.
    #[arg(long, conflicts_with = "services")]
    cron: Option<String>,

    /// Filter log messages by text (case-insensitive).
    #[arg(long)]
    search: Option<String>,

    /// Filter by deployment ID, or 'latest' for the app's latest deploy.
    #[arg(long)]
    deployment: Option<String>,

    /// Continue a paginated log query from a previous next_cursor value.
    #[arg(long)]
    cursor: Option<String>,

    /// Stream logs in real-time (poll every 2s). Works with --requests too.
    #[arg(short = 'f', long, alias = "follow", conflicts_with = "output")]
    live: bool,

    /// Write logs to a file (JSON or plain text based on --json flag).
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Environment to query: dev or prod.
    #[arg(long, value_parser = ["dev", "prod"])]
    env: Option<String>,

    /// Show the logs of a preview's latest deploy: its slug, source branch,
    /// preview URL, or unambiguous #PR.
    #[arg(long, conflicts_with_all = ["env", "deployment", "requests"])]
    preview: Option<String>,

    /// Show HTTP requests captured by floo's gateway instead of app-level
    /// log output. Each line is one proxied request with the public URL,
    /// status, and latency.
    #[arg(long)]
    requests: bool,
}

impl LogsOptions {
    /// A subcommand's options, filled in by what came before the subcommand,
    /// so `floo logs --preview x query` reads the preview. The subcommand wins
    /// where both are set; `--live` and `--tail` stay the subcommand's own.
    fn over(self, parent: LogsOptions) -> LogsOptions {
        LogsOptions {
            app: self.app.or(parent.app),
            tail: self.tail,
            since: self.since.or(parent.since),
            until: self.until.or(parent.until),
            error: self.error || parent.error,
            severity: self.severity.or(parent.severity),
            services: if self.services.is_empty() {
                parent.services
            } else {
                self.services
            },
            cron: self.cron.or(parent.cron),
            search: self.search.or(parent.search),
            deployment: self.deployment.or(parent.deployment),
            cursor: self.cursor.or(parent.cursor),
            live: self.live,
            output: self.output.or(parent.output),
            env: self.env.or(parent.env),
            preview: self.preview.or(parent.preview),
            requests: self.requests || parent.requests,
        }
    }
}

#[derive(Subcommand, Clone)]
pub enum LogsSubcommands {
    /// Query stored runtime logs once.
    Query {
        #[command(flatten)]
        options: LogsOptions,
    },

    /// Tail runtime logs continuously.
    Tail {
        #[command(flatten)]
        options: LogsOptions,
    },

    /// Show build logs for a deploy (defaults to the latest deploy).
    Build {
        /// Deploy ID (defaults to the latest deploy if omitted).
        deploy_id: Option<String>,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Follow logs in real-time (stream active deploys).
        #[arg(short, long)]
        follow: bool,

        /// Show the build logs of a preview's latest deploy: its slug, source
        /// branch, preview URL, or unambiguous #PR.
        #[arg(long, conflicts_with = "deploy_id")]
        preview: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum AuthCommands {
    /// Authenticate with the floo API (opens browser).
    Login {
        /// Use an existing API key instead of browser auth.
        #[arg(long)]
        api_key: Option<String>,

        /// Skip existing key validation and force re-authentication.
        #[arg(long)]
        force: bool,
    },
    /// Sign out on this machine, and revoke the key that browser sign-in made.
    Logout,
    /// Show the currently authenticated user.
    Whoami,
    /// Print the current API key to stdout.
    Token,
    /// Update your display name.
    UpdateProfile {
        /// New display name.
        #[arg(long)]
        name: String,
    },
}

#[derive(Subcommand)]
pub enum BillingCommands {
    /// Read retained billing emails and submission outcomes; does not send mail.
    #[command(
        after_help = "Examples:\n  floo billing notifications\n  floo billing notifications --limit 20 --json\n\nUse next_before_id with --before-id to read older records.\nFor current spend authority: floo billing balance"
    )]
    Notifications {
        /// Maximum records to return (1–100).
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u8).range(1..=100))]
        limit: u8,
        /// Read records older than this ID from the previous page.
        #[arg(long)]
        before_id: Option<String>,
    },

    /// Show prepaid balance, spend headroom, and recorded billing recovery.
    #[command(
        after_help = "Examples:\n  floo billing balance\n  floo billing balance --json\n\nAdd funds or check recovery: floo billing upgrade\nCheck your usage limit: floo billing spend-cap get"
    )]
    Balance,

    /// Manage your org's compute spend cap.
    #[command(subcommand)]
    SpendCap(SpendCapCommands),

    /// Manage your org's prepaid auto top-up.
    #[command(
        subcommand,
        after_help = "Examples:\n  floo billing auto-top-up get\n  floo billing auto-top-up get --json\n  floo billing auto-top-up on\n  floo billing auto-top-up off"
    )]
    AutoTopUp(AutoTopUpCommands),

    /// Open billing to pick a plan, add prepaid funds, or check recovery.
    Upgrade,

    /// Show usage, spend cap, per-app totals, and recorded cost lines.
    Usage {
        /// Time period to show compute costs for.
        #[arg(short, long, default_value = "current_month", value_parser = ["current_month", "last_month", "last_7d"])]
        period: String,
    },

    /// Show an app's service and managed-resource costs with recorded cost lines.
    #[command(
        after_help = "Examples:\n  floo billing cost-breakdown --app my-app\n  floo billing cost-breakdown --app my-app --period last_month --json"
    )]
    CostBreakdown {
        /// App name or ID (defaults to app from floo.app.toml).
        #[arg(short, long)]
        app: Option<String>,
        /// Time period to show costs for.
        #[arg(short, long, default_value = "current_month", value_parser = ["current_billing_period", "current_month", "last_month", "last_7d"])]
        period: String,
    },

    /// Export what each sandbox billed, by sandbox ID, from the billing ledger.
    #[command(
        after_help = "Examples:\n  floo billing sandboxes\n  floo billing sandboxes --since 2026-12-07T10:00:00Z --until 2026-12-07T11:00:00Z --json\n  floo billing sandboxes --sandbox sb-abc --sandbox sb-def --json\n  floo billing sandboxes --app my-app\n\nFigures are provisional until about an hour after the window ends (settled_at).\nSandboxes line usage that names no sandbox is shown as unallocated."
    )]
    Sandboxes {
        /// Start of the window, ISO 8601 (default: start of the billing period).
        #[arg(long)]
        since: Option<String>,
        /// End of the window, ISO 8601 (default: now).
        #[arg(long)]
        until: Option<String>,
        /// Only this sandbox ID (repeatable).
        #[arg(long = "sandbox")]
        sandboxes: Vec<String>,
        /// Only this app's sandboxes (name or ID).
        #[arg(short, long)]
        app: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum SpendCapCommands {
    /// Show current spend cap and usage.
    Get,
    /// Set the monthly spend cap (in dollars). 0 = no cap.
    Set {
        /// Spend cap amount in dollars (e.g., 20.00). Use 0 for no cap.
        amount: f64,
    },
}

/// Read or request the org's prepaid auto top-up state.
#[derive(Subcommand)]
pub enum AutoTopUpCommands {
    /// Show auto top-up state, threshold, amount, and any off reason.
    Get,
    /// Turn on prepaid auto top-up.
    On,
    /// Turn off prepaid auto top-up.
    Off,
}

#[derive(Subcommand)]
pub enum ProjectsCommands {
    /// Credential helper used by git; stdout is the git protocol, even with --json.
    #[command(hide = true)]
    GitCredential {
        #[arg(value_parser = ["get", "store", "erase"])]
        operation: String,
    },
}

#[derive(Subcommand)]
pub enum OrgsCommands {
    /// List your organizations and mark the server-resolved current org.
    List,

    /// Manage org members.
    #[command(subcommand)]
    Members(MembersCommands),

    /// Invite a user to the current org with a role, in one step.
    ///
    /// Sends an invite email and returns a one-time invite link. The role is
    /// assigned on acceptance, with no separate `orgs members set-role` call.
    Invite {
        /// Email address to invite.
        email: String,

        /// Role to grant: admin, member, or viewer.
        #[arg(long, default_value = "member", value_parser = ["admin", "member", "viewer"])]
        role: String,
    },

    /// Switch the default org for subsequent commands.
    Switch {
        /// Org slug or ID.
        org_slug: String,
    },

    /// Inspect and manage Enterprise SSO for an organization.
    #[command(subcommand)]
    Sso(OrganizationSsoCommands),
}

#[derive(Subcommand)]
pub enum OrganizationSsoCommands {
    /// Show the live SSO connection and enforcement state.
    Status,

    /// Open a short-lived provider setup portal.
    Portal {
        /// Print the portal URL without opening a browser.
        #[arg(long)]
        no_browser: bool,
    },

    /// Open a short-lived portal to connect or manage the SCIM directory.
    Directory {
        /// Print the portal URL without opening a browser.
        #[arg(long)]
        no_browser: bool,
    },

    /// Verify with SSO in the dashboard and enable enforcement.
    Enforce {
        /// Print the dashboard handoff URL without opening a browser.
        #[arg(long)]
        no_browser: bool,
    },

    /// Manage the SSO enforcement policy.
    #[command(subcommand)]
    Enforcement(OrganizationSsoEnforcementCommands),

    /// Diagnose provider reachability and current credential compatibility.
    Doctor,
}

#[derive(Subcommand)]
pub enum OrganizationSsoEnforcementCommands {
    /// Verify with SSO in the dashboard and make SSO optional.
    Disable {
        /// Print the dashboard handoff URL without opening a browser.
        #[arg(long)]
        no_browser: bool,
    },
}

#[derive(Subcommand)]
pub enum MembersCommands {
    /// List members of the current org.
    List,
    /// Change a member's role.
    SetRole {
        /// User ID of the member.
        user_id: String,
        /// New role (admin, member, or viewer).
        role: String,
    },
}

#[derive(Subcommand)]
pub enum AppsCommands {
    /// List all your apps.
    List {
        /// Page number.
        #[arg(long, default_value = "1")]
        page: u32,

        /// Results per page.
        #[arg(long, default_value = "50")]
        per_page: u32,
    },

    /// Show details for an app.
    ///
    /// Accepts either a positional name or `--app` for parity with the rest
    /// of the CLI's flag-based API. Pass exactly one.
    Show {
        /// App name or ID (positional form). Mutually exclusive with `--app`.
        app_name: Option<String>,

        /// App name or ID. Mutually exclusive with the positional form.
        #[arg(short, long, conflicts_with = "app_name")]
        app: Option<String>,
    },

    /// Permanently delete an app, its data, and its floo-managed GitHub repository.
    ///
    /// Connected customer-owned GitHub repositories are retained.
    ///
    /// Tier-3 destructive: interactive mode requires typing the app name
    /// to confirm; non-interactive requires --yes-i-know-this-destroys-data.
    /// Never a plain --yes or --force — destroying user data must be an
    /// explicit, acknowledged decision.
    Delete {
        /// App name or ID.
        app_name: String,

        /// Skip interactive confirmation. Required in non-interactive contexts
        /// (JSON mode, CI, pipes). This flag is deliberately verbose; a script
        /// using it must have user authorization for this specific app.
        #[arg(long = "yes-i-know-this-destroys-data", alias = "force")]
        confirmed: bool,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// Manage app API key consumers.
    #[command(subcommand)]
    Consumers(ConsumerCommands),

    /// Manage app API keys.
    #[command(subcommand)]
    Keys(AppKeyCommands),

    /// Invite a floo identity to an app.
    Invite {
        /// Email address to invite.
        email: String,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// App role to grant after acceptance.
        #[arg(long, default_value = "member", value_parser = ["member", "admin"])]
        role: String,
    },

    /// List app invitations.
    Invites {
        #[arg(short, long)]
        app: Option<String>,

        /// Continue from a previous response's next_cursor.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// Rotate and resend a pending app invitation.
    InviteResend {
        invite_id: String,
        #[arg(short, long)]
        app: Option<String>,
    },

    /// Revoke a pending app invitation.
    InviteRevoke {
        invite_id: String,
        #[arg(short, long)]
        app: Option<String>,
    },

    /// List explicit app members.
    Members {
        #[arg(short, long)]
        app: Option<String>,

        /// Continue from a previous response's next_cursor.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// Change an app member's tenant role and revoke their active sessions.
    MemberRole {
        membership_id: String,
        #[arg(value_parser = ["member", "admin"])]
        role: String,
        #[arg(short, long)]
        app: Option<String>,
    },

    /// Remove an app member and revoke their app sessions and user API keys.
    MemberRemove {
        membership_id: String,
        #[arg(short, long)]
        app: Option<String>,
    },
}

/// Manage consumers within the selected app.
#[derive(Subcommand)]
pub enum ConsumerCommands {
    /// List the app's API key consumers.
    List {
        /// App name or ID (uses config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },
    /// Create a consumer for app API keys.
    Create {
        /// Consumer name.
        name: String,
        /// App name or ID (uses config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },
    /// Delete a consumer and revoke all its active keys.
    Delete {
        /// Consumer name (case-insensitive) or ID.
        consumer: String,
        /// App name or ID (uses config if omitted).
        #[arg(short, long)]
        app: Option<String>,
        /// Skip typed-name confirmation; required in JSON mode, CI, and pipes.
        #[arg(long = "yes-i-know-this-destroys-data", alias = "force")]
        confirmed: bool,
    },
}

/// Manage keys within the selected app.
#[derive(Subcommand)]
pub enum AppKeyCommands {
    /// List a consumer's active app API keys.
    List {
        /// Consumer name (case-insensitive) or ID.
        #[arg(long)]
        consumer: String,
        /// App name or ID (uses config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },
    /// Create a one-time app API key. Human stdout contains only the raw key.
    /// JSON redacts raw_key unless --reveal-secrets is set.
    Create {
        /// Key name.
        name: String,
        /// Consumer name (case-insensitive) or ID.
        #[arg(long)]
        consumer: String,
        /// Create the consumer first if the app has none with that name.
        #[arg(long)]
        create_consumer: bool,
        /// Scope grant; repeat for multiple scopes. Use '*' explicitly for all scopes.
        #[arg(long = "scope", required = true)]
        scopes: Vec<String>,
        /// Requests per minute (server default: 600).
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=100_000))]
        rate_limit_rpm: Option<u32>,
        /// Key prefix, e.g. 'perceptron': the key reads perceptron-<random>-<checksum>
        /// instead of floo_consumer.<random>.
        #[arg(long)]
        prefix: Option<String>,
        /// App name or ID (uses config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },
    /// Revoke an app API key by ID (idempotent).
    Revoke {
        /// Key ID.
        key_id: String,
        /// App name or ID (uses config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum EnvCommands {
    /// Set an environment variable on an app.
    ///
    /// Pass `KEY=VALUE` inline, or `KEY` alone with `--stdin` / `--value-file`
    /// to keep a secret value out of argv, shell history, and `ps`.
    Set {
        /// KEY=VALUE pair to set. With --stdin or --value-file, pass the KEY only.
        key_value: String,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Target specific services (repeatable, or comma-separated).
        #[arg(long = "service", visible_alias = "services", value_delimiter = ',')]
        services: Vec<String>,

        /// Restart dev after setting the env var, so it runs with the new value.
        #[arg(long)]
        restart: bool,

        /// Environment: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,

        /// Read the value from stdin instead of the command line, keeping the
        /// secret out of argv / shell history / `ps`. At a terminal, paste the
        /// value (hidden) and press Enter. Piped input is read to the end, with
        /// a single trailing newline stripped (so `echo "$SECRET" | floo env
        /// set KEY --stdin` works); pipe multi-line values or use --value-file.
        #[arg(long, conflicts_with = "value_file")]
        stdin: bool,

        /// Read the value from a file. A single trailing newline is stripped.
        #[arg(long, value_name = "PATH", conflicts_with = "stdin")]
        value_file: Option<PathBuf>,

        /// Store the variable as a secret: floo never returns its value, and
        /// deploys still receive it. A new key is a secret unless you pass
        /// `--config`; use this flag to turn an existing config key into a
        /// secret.
        #[arg(long, conflicts_with = "config")]
        secret: bool,

        /// Store the variable as readable config, which `floo env get`
        /// returns. A secret cannot become config; unset it first.
        #[arg(long)]
        config: bool,

        /// A host a sandbox may send this secret to, such as api.openai.com
        /// or *.stripe.com (repeatable, or comma-separated). A sandbox's
        /// `Secret.from_name` needs at least one. Deployed apps receive the
        /// value either way.
        #[arg(
            long = "allowed-host",
            value_name = "HOST",
            value_delimiter = ',',
            conflicts_with = "config"
        )]
        allowed_hosts: Vec<String>,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// List environment variables for an app.
    ///
    /// Values are shown masked (`********`); the value itself is never echoed
    /// here. With no `--service`, lists every service's vars plus app-level in
    /// one pass — with a `Service` column labelling each row's scope whenever the
    /// app has services (a service-less app keeps the plain Key/Value table).
    List {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Target specific services (repeatable, or comma-separated).
        #[arg(long = "service", visible_alias = "services", value_delimiter = ',')]
        services: Vec<String>,

        /// Environment: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,
    },

    /// Remove (unset) an environment variable from an app.
    Unset {
        /// Environment variable key to remove.
        key: String,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Target specific services (repeatable, or comma-separated).
        #[arg(long = "service", visible_alias = "services", value_delimiter = ',')]
        services: Vec<String>,

        /// Environment: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// Get a config variable's plaintext value.
    ///
    /// Secrets are write-only and cannot be read back; overwrite them with
    /// `floo env set` instead. Human output refuses secret-shaped values unless you pass
    /// `--reveal-secrets`. JSON output redacts them by default and stamps the
    /// envelope with `contains_secrets: true`; reveal only when you control the
    /// destination. Plain, non-secret values print without the flag.
    Get {
        /// Environment variable key.
        key: String,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Target a specific service.
        #[arg(long = "service", visible_alias = "services")]
        service: Option<String>,

        /// Environment: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,
    },

    /// Import environment variables from a .env file.
    Import {
        /// Path to .env file (defaults to env_file from config or .env).
        #[arg(conflicts_with = "all")]
        file: Option<PathBuf>,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Target specific services (repeatable, or comma-separated).
        #[arg(
            long = "service",
            visible_alias = "services",
            value_delimiter = ',',
            conflicts_with = "all"
        )]
        services: Vec<String>,

        /// Import env vars for all services using their configured env_file paths.
        #[arg(long)]
        all: bool,

        /// Store every imported variable as a secret (the default for new
        /// keys): floo never returns their values. Deploys still receive them.
        #[arg(long, conflicts_with = "config")]
        secret: bool,

        /// Store every imported variable as readable config.
        #[arg(long)]
        config: bool,

        /// Environment: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,

        #[command(flatten)]
        preflight: PreflightArgs,
    },
}

#[derive(Subcommand)]
pub enum RunnersCommands {
    /// Open the link that installs floo Runners on a GitHub account and connects it to this org.
    Connect {
        /// The app runner sandboxes are made on (default: github-runners).
        #[arg(long)]
        app: Option<String>,
    },

    /// List the connected GitHub accounts and the labels a job may ask for.
    List,
}

#[derive(Subcommand)]
pub enum EmailDomainsCommands {
    /// Add a domain your apps may send email from, and print the DNS records it needs.
    Add {
        /// The domain, e.g. example.com.
        domain: String,
    },

    /// List the org's email domains and their status.
    List,

    /// Check the domain's DNS records now.
    Verify {
        /// The domain to check.
        domain: String,
    },

    /// Remove a domain; apps that send from it go back to floo's sender.
    Remove {
        /// The domain to remove.
        domain: String,

        /// Skip the confirmation prompt.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum NotificationsCommands {
    /// Show which emails floo sends you, and whether each is on or off.
    List,

    /// Turn one category of email on or off.
    Set {
        /// Category to change (run `floo notifications list` to see them).
        category: String,

        /// Whether to receive this category.
        #[arg(value_parser = ["on", "off"])]
        value: String,
    },
}

#[derive(Subcommand)]
pub enum EdgeCommands {
    /// Inspect effective edge routes.
    #[command(subcommand)]
    Routes(EdgeRoutesCommands),

    /// Manage the app's IP/CIDR firewall (edge policy).
    #[command(subcommand)]
    Policy(EdgePolicyCommands),

    /// Show which paths floo's edge caches, per environment.
    #[command(after_help = "Examples:
  floo edge cache
  floo edge cache --app my-app --json

Shows the [[edge.cache]] rules the last deploy applied to dev and prod: each
path, its ttl and its stale-while-revalidate window, in seconds. A matching
response is served from the edge until its ttl passes, and every deploy clears
the environment's cached pages.

Rules are configured in floo.app.toml under [[edge.cache]] and applied on
deploy; this command is read-only. See 'floo docs edge-cache'.")]
    Cache {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum EdgePolicyCommands {
    /// Show the edge policy for an environment.
    #[command(after_help = "Examples:
  floo edge policy get --env prod
  floo edge policy get --app my-app --env dev --json

Shows the ordered allow/deny rules, the default action, and whether the
policy is enabled. Previews inherit the dev policy automatically.

The edge policy is configured in floo.app.toml under [edge] and applied on
deploy — this command (and 'check') are read-only. See 'floo docs edge'.")]
    Get {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Environment: dev or prod. Previews inherit dev.
        #[arg(long, value_parser = ["dev", "prod"])]
        env: String,
    },

    /// Check whether an IP would be admitted by the edge policy.
    #[command(after_help = "Examples:
  floo edge policy check 203.0.113.7 --env prod
  floo edge policy check 2001:db8::1 --env dev --json

Evaluates the IP against the live policy (first-match rules, then the default
action) and prints admitted/denied plus the matching rule. Read-only — the
gateway is the authoritative enforcer; this mirrors its logic for debugging.
To CHANGE the policy, edit floo.app.toml [edge] and deploy.")]
    Check {
        /// The client IP to test (IPv4 or IPv6).
        ip: String,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Environment: dev or prod. Previews inherit dev.
        #[arg(long, value_parser = ["dev", "prod"])]
        env: String,
    },
}

#[derive(Subcommand)]
pub enum EdgeRoutesCommands {
    /// List the effective route table for an app.
    #[command(after_help = "\
Examples:
  floo edge routes list --app my-app
  floo edge routes list --app my-app --env prod --json

Shows the customer-safe route table served by floo's edge: host, path,
environment, target service, access policy, source, and freshness marker.")]
    List {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Environment filter: dev, prod, or preview. Omit to list all routes.
        #[arg(long, value_parser = ["dev", "prod", "preview"])]
        env: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ServicesCommands {
    /// List all services for an app.
    List {
        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Environment to query: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,
    },

    /// Show details for a service (managed or user-managed).
    ///
    /// Accepts the service name as a positional or via `--service` for parity
    /// with the rest of the CLI's flag-based API. Pass exactly one.
    /// `--services` is accepted as a plural alias to match the multi-service
    /// flag used by `floo logs` / `floo deploy --rebuild`.
    Show {
        /// Service name (positional form). Mutually exclusive with `--service`.
        service_name: Option<String>,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Service name. Mutually exclusive with the positional form.
        #[arg(
            long = "service",
            visible_alias = "services",
            conflicts_with = "service_name"
        )]
        service: Option<String>,

        /// Environment to inspect: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,
    },

    /// Provision a managed service (postgres, redis, or storage).
    Add {
        /// Service type: postgres, redis, or storage.
        #[arg(value_parser = ["postgres", "redis", "storage"])]
        service_type: String,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Service row name (lowercase, alphanumeric + underscores).
        #[arg(long, default_value = "default")]
        name: String,
    },

    /// Permanently destroy a managed service and its data.
    ///
    /// Tier-3 destructive: requires typing the resource name to confirm,
    /// or --yes-i-know-this-destroys-data in automation. Never a plain --yes.
    Remove {
        /// Service type: postgres, redis, or storage.
        #[arg(value_parser = ["postgres", "redis", "storage"])]
        service_type: String,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Service row name (defaults to the one matching the type).
        #[arg(long, default_value = "default")]
        name: String,

        /// Skip interactive confirmation. Required in non-interactive contexts.
        /// This is deliberately verbose — destroying user data must be
        /// an explicit, acknowledged decision.
        #[arg(long = "yes-i-know-this-destroys-data")]
        confirmed: bool,
    },
}

#[derive(Subcommand)]
pub enum StorageCommands {
    /// List live objects in managed storage.
    Ls {
        /// Optional path prefix to filter objects.
        prefix: Option<String>,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Managed storage service name.
        #[arg(long, default_value = "default")]
        name: String,

        /// Environment to inspect: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,

        /// Maximum number of objects to return (1-75).
        #[arg(long, default_value_t = 75, value_parser = clap::value_parser!(u8).range(1..=75))]
        limit: u8,
    },

    /// Show object count and bytes used in managed storage.
    Usage {
        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Managed storage service name.
        #[arg(long, default_value = "default")]
        name: String,

        /// Environment to inspect: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,
    },

    /// Remove one live object; its previous version is restorable for 30 days.
    Rm {
        /// Exact object path inside the bucket.
        #[arg(value_parser = clap::builder::NonEmptyStringValueParser::new())]
        object_path: String,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Managed storage service name.
        #[arg(long, default_value = "default")]
        name: String,

        /// Environment to remove from: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,

        /// Skip interactive confirmation; required in JSON mode and scripts.
        #[arg(long)]
        yes: bool,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// List restorable versions for a managed storage object.
    Versions {
        /// Object path inside the bucket.
        object_path: String,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Managed storage service name.
        #[arg(long, default_value = "default")]
        name: String,

        /// Environment to inspect: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,
    },

    /// Restore a managed storage object generation over the live object.
    Restore {
        /// Object path inside the bucket.
        object_path: String,

        /// GCS generation id to restore.
        #[arg(long)]
        generation: String,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Managed storage service name.
        #[arg(long, default_value = "default")]
        name: String,

        /// Environment to restore into: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,
    },
}

#[derive(Subcommand)]
pub enum DomainsCommands {
    /// List custom domains for an app.
    ///
    /// Custom domains are app/ingress-level, so this lists every domain on the
    /// app regardless of which service each routes to — no service target.
    List {
        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },

    /// Show domain status and the exact DNS records to publish.
    ///
    /// Pending means waiting on DNS. Removed domains retain their certificate
    /// for 7 days; re-declare the block in floo.app.toml to restore.
    Show {
        /// Domain hostname.
        hostname: String,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },

    /// Read domain status until active, failed, removed, or timed out.
    ///
    /// Publish the records from `floo domains show <host>` first. The platform
    /// automatically activates the domain when DNS and its certificate are ready.
    Watch {
        /// Domain hostname to watch.
        hostname: String,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Maximum seconds to wait (default: 300).
        #[arg(long, default_value_t = 300)]
        timeout: u64,
    },
}

#[derive(Subcommand)]
pub enum PreviewsSubcommands {
    /// List active preview sandboxes for an app.
    List {
        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },

    /// Delete a preview sandbox and its preview-owned resources.
    Delete {
        /// Preview slug, source branch, preview URL, or unambiguous #PR.
        preview: String,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Skip the y/N prompt. Required in non-interactive contexts.
        #[arg(long, alias = "force")]
        yes: bool,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// Reset one of a preview's Postgres, Redis or Storage branches. `floo status --preview` lists them.
    #[command(after_help = "\
Examples:
  floo previews reset feat-db-abcde --app my-app --resource postgres:default --yes
  floo previews reset feat-db-abcde --app my-app --resource redis:cache --preflight --json

Reset is preview-scoped. Dev and prod resources are not touched. Providers that
do not yet support reset fail closed with the API's named reset blocker.")]
    Reset {
        /// Preview slug, source branch, preview URL, or unambiguous #PR.
        preview: String,

        /// App name or ID (uses config file if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Resource key, shaped type:name, e.g. postgres:default or storage:uploads.
        #[arg(long)]
        resource: String,

        /// Skip the y/N prompt. Required in non-interactive contexts.
        #[arg(long, alias = "force")]
        yes: bool,

        #[command(flatten)]
        preflight: PreflightArgs,
    },
}

#[derive(Subcommand)]
pub enum SkillsCommands {
    /// Install the floo agent skill file to a directory.
    Install {
        /// Directory to write SKILL.md into (e.g. .claude/skills/floo/).
        #[arg(long)]
        path: Option<PathBuf>,

        /// Print skill content to stdout instead of writing a file.
        #[arg(long)]
        print: bool,
    },
}

#[derive(Subcommand)]
pub enum DbCommands {
    /// Run a SQL query against the app's managed database.
    ///
    /// Tables live in the standard `public` Postgres schema. Catalog queries
    /// against `pg_*` and `information_schema` work. `floo db schema` reports
    /// `public`.
    #[command(after_help = "\
Examples:
  floo db query --app my-app \"SELECT id, email FROM users LIMIT 5\"
  floo db query --app my-app \"SELECT COUNT(*) FROM orders\" --env prod
  floo db query --app my-app \"SELECT * FROM logs\" --limit 50
  floo db query --app my-app \"SELECT * FROM orders WHERE id = 42\" --copy <copy-id>")]
    Query {
        /// SQL query to execute.
        sql: String,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Environment to query: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,

        /// Maximum number of rows to return.
        #[arg(long, default_value = "1000")]
        limit: u32,

        /// Query a running copy of the database (`floo db branch`,
        /// `floo db restore --new`, `floo db copies list`) instead of the
        /// environment's database.
        #[arg(long, value_name = "COPY_ID", conflicts_with = "env")]
        copy: Option<String>,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// Show the database schema for an app.
    Schema {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },

    /// Export the app's whole managed database to a local file with pg_dump.
    ///
    /// Runs your local `pg_dump` (PostgreSQL 19 or newer) against the
    /// environment's `DATABASE_URL`, so the data goes straight from the
    /// database to your machine. Reading `DATABASE_URL` needs a write-scoped
    /// key. The dump leaves out owners and grants, so it restores into any
    /// Postgres.
    #[command(after_help = "\
Examples:
  floo db dump --app my-app -o my-app.sql
  floo db dump --app my-app --env prod -o my-app.sql
  floo db dump --app my-app --env prod --format custom -o my-app.dump

Restore elsewhere:
  psql \"$NEW_DATABASE_URL\" -f my-app.sql
  pg_restore --no-owner -d \"$NEW_DATABASE_URL\" my-app.dump")]
    Dump {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Environment to dump: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,

        /// File to write the dump to.
        #[arg(short, long)]
        output: PathBuf,

        /// pg_dump format: plain SQL (restore with psql) or custom (restore
        /// with pg_restore).
        #[arg(long, default_value = "plain", value_parser = ["plain", "custom"])]
        format: String,
    },

    /// Load a pg_dump file into the app's managed database.
    ///
    /// Migrate SQLite data to Postgres and export it with pg_dump first.
    ///
    /// Runs your local `psql` (plain SQL) or `pg_restore` (custom, tar or
    /// directory dumps, PostgreSQL 19 or newer) against the environment's
    /// `DATABASE_URL`, in one transaction that stops at the first error. A
    /// failed load rolls back its rows and tables, but Postgres keeps any
    /// change it made to a sequence that already existed, so check those
    /// before you retry. Owner and grant statements are skipped.
    /// Afterwards each sequence is moved past its column's highest value, so
    /// the next insert gets a new id. Reading `DATABASE_URL` needs a
    /// write-scoped key.
    #[command(after_help = "\
Examples:
  floo db import app.sql --app my-app
  floo db import app.dump --app my-app --env prod --yes

Make the dump on the old host:
  pg_dump --no-owner --no-privileges -f app.sql \"$OLD_DATABASE_URL\"
  pg_dump --data-only -f data.sql \"$OLD_DATABASE_URL\"   (tables made by your migrations)")]
    Import {
        /// The dump file (plain SQL, or a pg_dump archive).
        file: PathBuf,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Environment to import into: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,

        /// Skip the confirmation prompt.
        #[arg(long)]
        yes: bool,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// Restore the app's database to an earlier time: into a new database
    /// (--new), or in place.
    ///
    /// With --new (floo Postgres), the database as it was at that time is
    /// restored into a new database beside it, and its connection string is
    /// printed once. The original keeps taking writes and is not changed. The
    /// copy ends after 7 days, or sooner with `floo db copies delete`.
    ///
    /// Without --new, both floo Postgres and Neon-backed Postgres restore in
    /// place. Every later write is replaced. The connection string stays the
    /// same and open connections drop. Check the available restore window
    /// before choosing a time. Use --preflight to check the command locally.
    #[command(after_help = "\
Examples:
  floo db restore --app my-app --env prod --to 30m --new
  floo db restore --app my-app --env prod --to 2026-11-18T02:00:00Z --new
  floo db restore --app my-app --env prod --to 2h --preflight   (preview in-place restore)")]
    Restore {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Environment to restore: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,

        /// When to restore to: a time (2026-11-18T02:00:00Z) or how long ago (30m, 2h, 1d).
        #[arg(long)]
        to: String,

        /// Postgres database name, when the app has more than one.
        #[arg(long)]
        name: Option<String>,

        /// Restore into a new database beside the original, which keeps running.
        #[arg(long)]
        new: bool,

        /// Skip the confirmation prompt.
        #[arg(long)]
        yes: bool,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// Copy the app's database as it is now into a new database, in seconds.
    ///
    /// The copy (a branch, floo Postgres only) starts from the database's own
    /// disk, so it takes seconds however large the database is (where it
    /// cannot, it is restored to a few seconds ago, which takes minutes), and
    /// its connection string is printed once. The original keeps taking writes
    /// and is not changed. Write to the copy freely: an agent's experiment,
    /// a migration rehearsal, a dev branch's own data. It ends after 7 days,
    /// or sooner with `floo db copies delete`.
    #[command(after_help = "\
Examples:
  floo db branch --app my-app
  floo db branch --app my-app --env prod
  floo db query \"select count(*) from orders\" --app my-app --copy <id>")]
    Branch {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Environment to copy: dev or prod.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,

        /// Postgres database name, when the app has more than one.
        #[arg(long)]
        name: Option<String>,

        #[command(flatten)]
        preflight: PreflightArgs,
    },

    /// List or delete copies made with `floo db branch` or `floo db restore --new`.
    #[command(subcommand)]
    Copies(DbCopiesCommands),
}

#[derive(Subcommand)]
pub enum DbCopiesCommands {
    /// List the database's running copies.
    #[command(after_help = "Examples:\n  floo db copies list --app my-app")]
    List {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Postgres database name, when the app has more than one.
        #[arg(long)]
        name: Option<String>,
    },

    /// End a copy and delete its data. The original database is not touched.
    #[command(
        after_help = "Examples:\n  floo db copies delete 6f1c2e3a-0000-4000-8000-000000000000 --app my-app --yes"
    )]
    Delete {
        /// The copy's ID, from `floo db copies list`.
        id: String,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Postgres database name, when the app has more than one.
        #[arg(long)]
        name: Option<String>,

        /// Skip the confirmation prompt.
        #[arg(long)]
        yes: bool,
    },
}

/// What `floo sandboxes create` asks for.
#[derive(Args)]
pub struct CreateSandboxArgs {
    /// The app it belongs to, by name. Made if the org has none by that name.
    /// Default: the org's own app for sandboxes.
    #[arg(short, long)]
    pub app: Option<String>,

    /// A Dockerfile to build its image from. Default: Debian with Python
    /// 3.13, pip, uv, a compiler, git, matplotlib, numpy, pandas, soundfile
    /// and soxr.
    #[arg(long, value_name = "FILE", conflicts_with = "preset")]
    pub image_file: Option<String>,

    /// An image floo keeps ready, instead of --image-file: audio (the default
    /// plus ffmpeg, and torch, torchaudio and torchcodec for CPUs), browser (the
    /// default plus Playwright and Chromium), coding-agent (the default plus Claude
    /// Code, Codex and Node) or docker (the default plus Docker: run `dockerd` to
    /// start it). All but audio need --size medium or larger, and get medium
    /// when no size is given.
    #[arg(long, value_parser = ["audio", "browser", "coding-agent", "docker"])]
    pub preset: Option<String>,

    /// small (1 vCPU, 512 MiB), medium (2 vCPUs, 2 GiB), large (4 vCPUs, 4 GiB)
    /// or xlarge (8 vCPUs, 16 GiB; Pro and up).
    /// Default: small.
    #[arg(long, value_parser = ["small", "medium", "large", "xlarge"])]
    pub size: Option<String>,

    /// vCPUs, instead of --size: it gets the smallest size with these and --memory.
    #[arg(long, value_name = "VCPUS", conflicts_with = "size")]
    pub cpu: Option<u32>,

    /// MiB of memory, instead of --size: it gets the smallest size with it and --cpu.
    #[arg(long, value_name = "MIB", conflicts_with = "size")]
    pub memory: Option<u32>,

    /// What its machine does once unused: sleep (stop, and keep the files; the
    /// default), pause (keep memory and processes too, and run on at the next
    /// command) or on (keep running, billed, until the end). It still ends at
    /// --timeout.
    #[arg(long, value_parser = ["sleep", "pause", "on"])]
    pub idle: Option<String>,

    /// Seconds it lives before it ends, up to 86400.
    #[arg(long, default_value_t = 600)]
    pub timeout: u64,

    /// A variable every command in it runs with, as NAME=VALUE. Repeatable.
    #[arg(long = "env", value_name = "NAME=VALUE")]
    pub env: Vec<String>,

    /// A secret floo keeps for the app, by name: each command gets a stand-in for
    /// it, and floo puts the real value in on its way to the hosts it allows.
    /// Repeatable.
    #[arg(long = "secret", value_name = "NAME")]
    pub secrets: Vec<String>,

    /// The app's environment --secret reads from. Default: dev.
    #[arg(long, value_name = "ENV", requires = "secrets")]
    pub secrets_env: Option<String>,

    /// A port to serve on a public HTTPS URL, which is printed. Repeatable, up
    /// to 8.
    #[arg(long = "port", value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    pub ports: Vec<u16>,

    /// A port to serve on an HTTPS URL that asks for a token. A link that
    /// carries it is printed: whoever has the link can open it. With --json,
    /// add --reveal-secrets to see the token. Repeatable.
    #[arg(long = "private-port", value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    pub private_ports: Vec<u16>,

    /// A volume to mount, as NAME:/path. Made if the org has none by that name.
    /// Its files outlive the sandbox. Repeatable.
    #[arg(long = "volume", value_name = "NAME:/PATH")]
    pub volumes: Vec<String>,

    /// A name unique among the app's running sandboxes.
    #[arg(long)]
    pub name: Option<String>,

    /// Seconds its machine stays attached after the last command, 0 to 86400,
    /// so the next command skips a boot. They bill as a running machine.
    /// Default: floo's, 5.
    #[arg(long, value_name = "SECONDS", value_parser = keep_warm_seconds)]
    pub keep_warm: Option<f64>,

    /// A tag to list it by, as name=value. Repeatable.
    #[arg(long = "tag", value_name = "NAME=VALUE")]
    pub tags: Vec<String>,

    #[command(flatten)]
    pub network: SandboxNetworkArgs,
}

/// What a sandbox may reach: with none of these, the public internet.
#[derive(clap::Args)]
pub struct SandboxNetworkArgs {
    /// Reach no network at all. Not with --allow-cidr or --allow-domain.
    #[arg(long, conflicts_with_all = ["allow_cidr", "allow_domain"])]
    pub block_network: bool,

    /// Reach only these IP ranges (and any --allow-domain), as a CIDR such
    /// as 203.0.113.0/24. Repeatable.
    #[arg(long = "allow-cidr", value_name = "CIDR")]
    pub allow_cidr: Vec<String>,

    /// Reach only these hosts (and any --allow-cidr): example.com,
    /// *.example.com for it and every name under it, or *. Repeatable.
    #[arg(long = "allow-domain", value_name = "DOMAIN")]
    pub allow_domain: Vec<String>,
}

#[derive(Subcommand)]
pub enum SandboxesCommands {
    /// Create a sandbox and print its ID.
    ///
    /// It is only files until a command runs: a machine attaches for each
    /// command and lets go soon after, so an idle sandbox bills no compute.
    Create(Box<CreateSandboxArgs>),

    /// Open a terminal in a sandbox. Ends with `exit` or Ctrl-D.
    ///
    /// It opens a login shell, or the command after `--`, such as `claude`. Its
    /// machine stays attached, and billed, until the terminal ends.
    Shell {
        /// The sandbox's ID, from `floo sandboxes create` or `list`.
        sandbox_id: String,

        /// The directory it opens in.
        #[arg(short, long)]
        workdir: Option<String>,

        /// Seconds it may stay open before it is ended, up to 86400.
        #[arg(long, default_value_t = 3600)]
        timeout: u64,

        /// The program and its arguments. Default: a login shell.
        #[arg(last = true, value_name = "COMMAND")]
        command: Vec<String>,
    },

    /// Run a command in a sandbox, print its output, and exit with its exit code.
    ///
    /// Put the command after `--`. It runs as given, with no shell: use
    /// `sh -c '...'` for pipes and `&&`.
    Exec {
        /// The sandbox's ID, from `floo sandboxes create` or `list`.
        sandbox_id: String,

        /// The directory it runs in.
        #[arg(short, long)]
        workdir: Option<String>,

        /// A variable it runs with, as NAME=VALUE. Repeatable.
        #[arg(long = "env", value_name = "NAME=VALUE")]
        env: Vec<String>,

        /// Seconds it may run before it is ended, up to 1500.
        #[arg(long, default_value_t = 300)]
        timeout: u64,

        /// The program and its arguments.
        #[arg(last = true, required = true, value_name = "COMMAND")]
        command: Vec<String>,
    },

    /// Copy a file into or out of a sandbox.
    ///
    /// Write the sandbox side as ID:/path. The local side may be `-` for
    /// stdin or stdout. Missing directories in the sandbox are made.
    Cp {
        /// Where to copy from: a local path, `-`, or ID:/path.
        source: String,

        /// Where to copy to: a local path, `-`, or ID:/path.
        destination: String,
    },

    /// List what a directory in a sandbox holds.
    Ls {
        /// The sandbox's ID, from `floo sandboxes create` or `list`.
        sandbox_id: String,

        /// The directory, as an absolute path.
        #[arg(default_value = "/")]
        path: String,
    },

    /// List the org's sandboxes that have not finished, newest first.
    List {
        /// Only this app's sandboxes (name or ID).
        #[arg(short, long)]
        app: Option<String>,

        /// Only sandboxes with this tag, as name=value. Repeat for each tag.
        #[arg(long = "tag", value_name = "NAME=VALUE")]
        tags: Vec<String>,
    },

    /// Print what a sandbox's own command printed last.
    ///
    /// Up to 64 KiB, stdout and stderr as it wrote them, kept while the command
    /// runs and a few minutes after. Only a sandbox created with a command has logs.
    Logs {
        /// The sandbox's ID, from `floo sandboxes list`.
        sandbox_id: String,
    },

    /// Replace a sandbox's tags.
    ///
    /// `floo sandboxes list --tag` and the SDK's `Sandbox.list` find it by them.
    Tag {
        /// The sandbox's ID, from `floo sandboxes list`.
        sandbox_id: String,

        /// Its tags, each as name=value. They replace every tag it had.
        #[arg(value_name = "NAME=VALUE", required_unless_present = "clear")]
        tags: Vec<String>,

        /// Remove every tag.
        #[arg(long, conflicts_with = "tags")]
        clear: bool,
    },

    /// Change what a sandbox may reach while it runs.
    ///
    /// The flags replace all it was given before. What it has open to a host no
    /// longer allowed is cut. A paused sandbox stays paused.
    #[command(group = clap::ArgGroup::new("reach").required(true).multiple(true)
        .args(["open", "block_network", "allow_cidr", "allow_domain"]))]
    Network {
        /// The sandbox's ID, from `floo sandboxes create` or `list`.
        sandbox_id: String,

        /// Reach the public internet, as a sandbox does by default.
        #[arg(long, conflicts_with_all = ["block_network", "allow_cidr", "allow_domain"])]
        open: bool,

        #[command(flatten)]
        network: SandboxNetworkArgs,
    },

    /// End a sandbox now: its commands stop and its files are deleted.
    ///
    /// Type its ID to confirm; non-interactive requires
    /// --yes-i-know-this-destroys-data.
    Terminate {
        /// The sandbox's ID, from `floo sandboxes list`.
        sandbox_id: String,

        /// Skip interactive confirmation. Required in non-interactive contexts
        /// (JSON mode, CI, pipes). A script using it must have user
        /// authorization for this specific sandbox.
        #[arg(long = "yes-i-know-this-destroys-data")]
        confirmed: bool,

        #[command(flatten)]
        preflight: PreflightArgs,
    },
}

#[derive(Subcommand)]
pub enum EventsCommands {
    /// List agent events for an app.
    List {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Filter by event status (e.g. triggered, resolved, skipped).
        #[arg(long)]
        status: Option<String>,
    },
    /// Start an agent run for one event: a coding agent works on the failing
    /// deploy's code, and floo opens a draft pull request with its fix (repair
    /// mode) or records the fix for you to apply (recommend mode).
    #[command(after_help = "\
Needs repair or recommend mode on for the app, set in the dashboard's Alerts tab.
An event gets at most one run, and an app at most three in progress.
Nothing is merged or deployed: you review the fix with `floo events diff`.")]
    Repair {
        /// The event's ID, from `floo events list`.
        event_id: String,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },
    /// Show the changes a fix proposes, the agent's diagnosis and reproduction, and
    /// the commit to approve (none for a recommendation, which floo did not apply).
    Diff {
        /// The event's ID, from `floo events list`.
        event_id: String,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },
    /// Approve a repair's preview at the commit you reviewed with `floo events diff`.
    #[command(after_help = "\
floo deploys that commit to a preview, replays the error's requests against it,
and marks the fix verified if the error is gone. A commit pushed after your
review is refused: review it again first.")]
    Approve {
        /// The event's ID, from `floo events list`.
        event_id: String,

        /// The commit you reviewed, as printed by `floo events diff`.
        #[arg(long)]
        commit: String,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },
    /// Merge a verified fix. Merging deploys it like any push to the default branch.
    Merge {
        /// The event's ID, from `floo events list`.
        event_id: String,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum DoctorCommands {
    /// Check managed-service data-plane health.
    #[command(after_help = "\
Examples:
  floo doctor managed-services                Use the app from floo.app.toml
  floo doctor managed-services --app foo      Diagnose a specific app
  floo doctor managed-services --json         Machine-readable output for agents

Exit code is non-zero when a managed-service issue is detected.")]
    ManagedServices {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },

    /// Diagnose an app's accounts-mode posture (feedback 64268e05).
    #[command(after_help = "\
Examples:
  floo doctor accounts                Use the app from floo.app.toml
  floo doctor accounts --app foo      Diagnose a specific app
  floo doctor accounts --json         Machine-readable output for agents

Exit code is non-zero when drift is detected, so scripts can branch on
`floo doctor accounts --json && deploy_things` without parsing the body.")]
    Accounts {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum CronCommands {
    /// List all cron jobs for an app and their last run status.
    List {
        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Environment the cron job runs in.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,
    },

    /// Show details for a single cron job (schedule, status, last run).
    ///
    /// Accepts the job name positionally or as `--name` for parity with
    /// the rest of the CLI's flag-based API. Pass exactly one.
    Show {
        /// Cron job name (positional form). Mutually exclusive with `--name`.
        name: Option<String>,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Cron job name. Mutually exclusive with the positional form.
        #[arg(long = "name", conflicts_with = "name")]
        name_flag: Option<String>,

        /// Environment the cron job runs in.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,
    },

    /// Run a cron job now and wait for its result (exits 1 if it fails).
    ///
    /// Accepts the job name positionally (legacy form) or as `--name` for
    /// parity with the rest of the CLI's flag-based API. Pass exactly one.
    Run {
        /// Cron job name as defined in floo.app.toml [cron] section
        /// (positional form). Mutually exclusive with `--name`.
        name: Option<String>,

        /// App name or ID (reads from config if omitted).
        #[arg(short, long)]
        app: Option<String>,

        /// Cron job name. Mutually exclusive with the positional form.
        #[arg(long = "name", conflicts_with = "name")]
        name_flag: Option<String>,

        /// Environment the cron job runs in.
        #[arg(long, default_value = "dev", value_parser = ["dev", "prod"])]
        env: String,

        /// Return once the run is queued instead of waiting for its result.
        #[arg(long)]
        no_wait: bool,

        #[command(flatten)]
        preflight: PreflightArgs,
    },
}

/// Agents and `--json` runs update too: they never run `floo update` on their
/// own, so a gate on an interactive terminal left them on old releases. Update
/// notices go to stderr, so stdout and `--json` output stay clean.
/// `--keep-warm`: seconds, 0 to a day, as the API takes them.
fn keep_warm_seconds(given: &str) -> Result<f64, String> {
    match given.parse::<f64>() {
        Ok(seconds) if (0.0..=86400.0).contains(&seconds) => Ok(seconds),
        _ => Err(format!(
            "must be a number of seconds, 0 to 86400, got: {given}"
        )),
    }
}

fn should_check_version(cli: &Cli) -> bool {
    if crate::config::is_local_binary() || crate::config::is_dev_binary() {
        return false;
    }
    if std::env::var_os("FLOO_NO_UPDATE_CHECK").is_some() {
        return false;
    }
    // Commands that drive their own update flow synchronously — skip the
    // background check to avoid a redundant download racing the foreground one.
    !matches!(cli.command, Commands::Update { .. } | Commands::Version)
}

/// Rewrites `floo --version` / `floo -V` to `floo version`.
///
/// Clap's built-in `version = VERSION` handler short-circuits inside `parse()`
/// before `run()` executes, so `--version` would otherwise never trigger the
/// updater path. We intercept argv before clap sees it so the subcommand runs.
///
/// The rewrite **appends** `version` to the end of the non-version args. This
/// is safe today because `Commands::Version` takes no positional arguments;
/// do NOT add positionals to `Commands::Version` without revisiting this.
///
/// Non-UTF-8 `OsString` args are conservatively treated as flag-like for
/// subcommand detection — all floo subcommand names are ASCII, so a non-UTF-8
/// positional can't be a valid subcommand and clap will reject it downstream
/// with its own error.
fn rewrite_bare_version_flag(args: Vec<OsString>) -> Vec<OsString> {
    if args.len() < 2 {
        return args;
    }

    // If any UTF-8 non-flag token follows the binary name, a subcommand
    // is present. See doc comment above re: non-UTF-8 handling.
    let has_subcommand = args.iter().skip(1).any(|arg| {
        arg.to_str()
            .is_some_and(|s| !s.starts_with('-') && !s.is_empty())
    });
    if has_subcommand {
        return args;
    }

    // No subcommand — look for --version/-V and rewrite.
    let mut has_version = false;
    let mut rewritten: Vec<OsString> = Vec::with_capacity(args.len() + 1);
    for (idx, arg) in args.into_iter().enumerate() {
        if idx == 0 {
            rewritten.push(arg);
            continue;
        }
        match arg.to_str() {
            Some("--version" | "-V") => has_version = true,
            _ => rewritten.push(arg),
        }
    }
    if has_version {
        rewritten.push(OsString::from("version"));
    }
    rewritten
}

/// Move preview flags to the selected leaf command before clap parses argv.
///
/// `--preflight` used to be global, so existing scripts may place it before
/// the subcommand (`floo --preflight env set ...`). Leaf commands now own the
/// argument so help visibility and acceptance cannot drift. Normalizing the
/// old position preserves compatible invocations while still letting clap
/// reject the flag when the selected leaf does not implement preview mode.
fn rewrite_preflight_flag_position(args: Vec<OsString>) -> Vec<OsString> {
    let mut rewritten = Vec::with_capacity(args.len());
    let mut preview_flags = Vec::new();
    let mut passthrough = false;

    for (idx, arg) in args.into_iter().enumerate() {
        if idx == 0 {
            rewritten.push(arg);
            continue;
        }

        if !passthrough {
            match arg.to_str() {
                Some("--preflight" | "--dry-run") => {
                    preview_flags.push(arg);
                    continue;
                }
                Some("--") => {
                    rewritten.append(&mut preview_flags);
                    passthrough = true;
                }
                _ => {}
            }
        }

        rewritten.push(arg);
    }

    rewritten.append(&mut preview_flags);
    rewritten
}

/// Scan raw argv for the global `--json` flag, stopping at the `--`
/// end-of-options separator so passthrough args (`floo run -- cmd --json`)
/// don't count as an output-mode request. Runs before clap parsing so a parse
/// failure under `--json` can still honor the JSON output contract (#1156).
fn json_flag_in_argv(args: &[OsString]) -> bool {
    for arg in args.iter().skip(1) {
        match arg.to_str() {
            Some("--") => return false,
            Some("--json") => return true,
            _ => {}
        }
    }
    false
}

/// Detect the leaf-command preview flag before consuming the parsed command.
/// Clap remains the authority for where the flag is accepted; this scan only
/// enables the shared preview output mode after parsing succeeds. Passthrough
/// arguments after `--` must not switch the CLI into preview mode.
fn preflight_flag_in_argv(args: &[OsString]) -> bool {
    for arg in args.iter().skip(1) {
        match arg.to_str() {
            Some("--") => return false,
            Some("--preflight" | "--dry-run") => return true,
            _ => {}
        }
    }
    false
}

/// The first paragraph of a clap parse error, minus clap's `error:` prefix.
/// clap renders multi-line output (`error: …\n\nUsage: …`); the usage block is
/// a human affordance dropped from the JSON message. The paragraph's indented
/// lines stay: for a missing argument they are the only place clap names it
/// (`… were not provided:\n  --app <APP>`). Bracketed hints such as
/// `[subcommands: …]` are dropped. Pure so it can be tested without spawning a
/// process.
fn clap_error_message(err: &clap::Error) -> String {
    let rendered = err.to_string();
    let mut paragraph = rendered
        .lines()
        .map(str::trim)
        .skip_while(|line| line.is_empty())
        .take_while(|line| !line.is_empty());
    let first_line = paragraph.next().unwrap_or("invalid arguments");
    let first_line = first_line
        .strip_prefix("error:")
        .unwrap_or(first_line)
        .trim();
    let details: Vec<&str> = paragraph.filter(|line| !line.starts_with('[')).collect();
    if details.is_empty() {
        first_line.to_string()
    } else {
        format!("{first_line} {}", details.join(", "))
    }
}

/// Render a clap parse failure as a JSON error and exit, so agents that always
/// pass `--json` get `{"success":false,"error":{...}}` instead of clap's
/// plain-text usage dump (#1156). Exit code matches clap's usage-error
/// convention (`err.exit_code()`, normally 2); only the rendering changes.
fn exit_with_clap_error_json(err: &clap::Error) -> ! {
    output::error(
        &clap_error_message(err),
        &crate::errors::ErrorCode::InvalidArguments,
        Some("Run the command with --help for usage."),
    );
    std::process::exit(err.exit_code());
}

/// Request logs have no severity, service, text or deployment to filter on;
/// refuse those flags rather than return an unfiltered page that looks filtered.
fn reject_runtime_only_flags(options: &LogsOptions) {
    let runtime_only = [
        ("--error", options.error),
        ("--severity", options.severity.is_some()),
        ("--service", !options.services.is_empty()),
        ("--cron", options.cron.is_some()),
        ("--search", options.search.is_some()),
        ("--deployment", options.deployment.is_some()),
        ("--env", options.env.is_some()),
        ("--output", options.output.is_some()),
    ];
    let mut conflicts: Vec<&str> = runtime_only
        .iter()
        .filter(|(_, set)| *set)
        .map(|(flag, _)| *flag)
        .collect();
    // Live polling anchors on the newest request it has seen; a fixed page cannot.
    if options.live && (options.cursor.is_some() || options.until.is_some()) {
        conflicts.push("--live with --cursor or --until");
    }
    if conflicts.is_empty() {
        return;
    }
    output::error(
        &format!("--requests does not support {}.", conflicts.join(", ")),
        &crate::errors::ErrorCode::InvalidArguments,
        Some("Request logs filter by --since, --until and --cursor; drop the other flags."),
    );
    std::process::exit(2);
}

/// Runtime logs, or the gateway's request logs with `--requests`.
fn runtime_logs(options: LogsOptions) {
    // Clap rejects these together on one level; options merged from before and
    // after a subcommand can still meet here.
    if options.preview.is_some()
        && (options.env.is_some() || options.deployment.is_some() || options.requests)
    {
        output::error(
            "--preview picks the deployment and environment itself.",
            &crate::errors::ErrorCode::InvalidArguments,
            Some("Drop --env, --deployment and --requests, or drop --preview."),
        );
        std::process::exit(2);
    }
    if options.requests {
        reject_runtime_only_flags(&options);
        commands::logs::request_logs(commands::logs::RequestLogsArgs {
            app_flag: options.app,
            tail: options.tail,
            since: options.since,
            until: options.until,
            cursor: options.cursor,
            live: options.live,
        });
    } else {
        if options.until.is_some() {
            output::error(
                "--until applies only to --requests.",
                &crate::errors::ErrorCode::InvalidArguments,
                Some("Add --requests, or drop --until and page with --cursor."),
            );
            std::process::exit(2);
        }
        let severity = if options.error {
            Some("ERROR".to_string())
        } else {
            options.severity
        };
        commands::logs::logs(commands::logs::LogsArgs {
            app_flag: options.app,
            tail: options.tail,
            since: options.since,
            severity,
            services: options.services,
            cron: options.cron,
            search: options.search,
            deployment: options.deployment,
            cursor: options.cursor,
            live: options.live,
            output_path: options.output,
            env: options.env,
            preview: options.preview,
        });
    }
}

pub fn run() {
    let args = rewrite_bare_version_flag(std::env::args_os().collect());
    let args = rewrite_preflight_flag_position(args);

    // Detect `--json` from raw argv BEFORE clap parses. A parse failure makes
    // clap exit with plain-text usage on stderr (exit 2) *before* the parsed
    // `--json` flag is ever visible, so an agent that always passes `--json`
    // would get non-JSON on any malformed invocation — e.g. `floo doctor
    // --json` (missing subcommand) (#1156). This fixes the whole class, not
    // just `doctor`.
    let json_requested = json_flag_in_argv(&args);
    let preflight_requested = preflight_flag_in_argv(&args);
    let cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(err) => {
            if err.use_stderr() {
                if json_requested {
                    output::set_json_mode(true);
                }
                commands::removed::exit_if_removed(&args);
            }
            // `use_stderr()` is false only for `--help`/`--version` displays —
            // explicit requests for human text that we leave to clap even
            // under `--json`. Every real parse error becomes a JSON error so
            // the `--json` contract holds.
            if json_requested && err.use_stderr() {
                // Parsing failed before the normal `set_json_mode` below ran,
                // so enable it here from the raw-argv detection — otherwise
                // `output::error` would fall back to human text on stderr.
                output::set_json_mode(true);
                exit_with_clap_error_json(&err);
            }
            err.exit();
        }
    };

    if cli.json {
        output::set_json_mode(true);
    }
    if preflight_requested {
        output::set_dry_run_mode(true);
    }
    if cli.reveal_secrets {
        crate::redact::set_reveal_secrets(true);
    }

    // Git's protocol must stay quiet and never stage/apply updates or emit JSON.
    // Fallthrough and store/erase also work without authentication.
    if let Commands::GitCredential { operation }
    | Commands::Projects(ProjectsCommands::GitCredential { operation }) = &cli.command
    {
        output::set_json_mode(false);
        commands::projects::git_credential(operation);
        return;
    }

    if let Some(org) = &cli.org {
        commands::orgs::use_for_this_command(org);
    }

    let do_version_check = should_check_version(&cli);
    if do_version_check {
        crate::version_check::apply_staged_update(VERSION);
    }

    // Spawn the background check + download under the same gate.
    let version_handle = if do_version_check {
        crate::version_check::spawn_check(VERSION)
    } else {
        None
    };

    match cli.command {
        Commands::Analytics {
            app,
            app_flag,
            period,
        } => commands::analytics::analytics(app_flag.or(app), &period),

        Commands::Init {
            name,
            path,
            preflight: _,
        } => commands::init::init(name, path),

        Commands::Dev {
            app,
            fixture_user,
            fixture_id,
            fixture_name,
            fixture_role,
            preflight: _,
        } => commands::dev::dev(commands::dev::DevArgs {
            app,
            fixture_user,
            fixture_id,
            fixture_name,
            fixture_role,
        }),

        Commands::Run {
            service,
            app,
            command,
        } => commands::run::run(&service, app, command),

        Commands::Deploy {
            path,
            github,
            hosted,
            name,
            env,
            rebuild,
            restart,
            app,
            services,
            skip_migrations,
            preflight: _,
        } => {
            if rebuild || restart {
                commands::deploy::redeploy(&path, app, services, rebuild, skip_migrations)
            } else {
                commands::ship::deploy(commands::ship::DeployArgs {
                    path,
                    github,
                    hosted,
                    name,
                    env,
                })
            }
        }

        Commands::Connect { repo, app, branch } => {
            commands::connect::connect(commands::connect::ConnectArgs { repo, app, branch })
        }

        Commands::Status {
            app,
            commit,
            wait,
            preview,
        } => match preview {
            Some(preview) => commands::previews::status(app.as_deref(), &preview),
            None => commands::status::status(app.as_deref(), commit.as_deref(), wait),
        },

        Commands::Promote { app, tag } => {
            commands::releases::promote(app.as_deref(), tag.as_deref())
        }

        Commands::Rollback {
            app,
            deploy_id,
            yes,
            preflight: _,
        } => commands::rollbacks::rollback(&app, &deploy_id, yes),

        Commands::Clone { app, dir } => commands::projects::clone(&app, dir.as_deref()),

        Commands::GitCredential { operation } => commands::projects::git_credential(&operation),

        Commands::Deploys {
            app,
            env,
            limit,
            cursor,
        } => commands::deploys::list(app.as_deref(), env.as_deref(), limit, cursor.as_deref()),
        Commands::Previews(sub) => match sub {
            PreviewsSubcommands::List { app } => commands::previews::list(app.as_deref()),
            PreviewsSubcommands::Delete {
                preview,
                app,
                yes,
                preflight: _,
            } => commands::previews::delete(app.as_deref(), &preview, yes),
            PreviewsSubcommands::Reset {
                preview,
                app,
                resource,
                yes,
                preflight: _,
            } => commands::previews::reset(app.as_deref(), &preview, &resource, yes),
        },
        Commands::Auth(sub) => match sub {
            AuthCommands::Login { api_key, force } => {
                commands::auth::login(api_key.as_deref(), force)
            }
            AuthCommands::Logout => commands::auth::logout(),
            AuthCommands::Whoami => commands::auth::whoami(),
            AuthCommands::Token => commands::auth::token(),
            AuthCommands::UpdateProfile { name } => commands::auth::update_profile(&name),
        },

        Commands::Billing(sub) => match sub {
            BillingCommands::SpendCap(cap_sub) => match cap_sub {
                SpendCapCommands::Get => commands::billing::spend_cap_get(),
                SpendCapCommands::Set { amount } => commands::billing::spend_cap_set(amount),
            },
            BillingCommands::AutoTopUp(sub) => match sub {
                AutoTopUpCommands::Get => commands::billing::auto_top_up_get(),
                AutoTopUpCommands::On => commands::billing::auto_top_up_set(true),
                AutoTopUpCommands::Off => commands::billing::auto_top_up_set(false),
            },
            BillingCommands::Balance => commands::billing::balance(),
            BillingCommands::Notifications { limit, before_id } => {
                commands::billing::notifications(limit, before_id.as_deref())
            }
            BillingCommands::Upgrade => commands::billing::upgrade(),
            BillingCommands::Usage { period } => commands::billing::usage(&period),
            BillingCommands::CostBreakdown { app, period } => {
                commands::billing::cost_breakdown(app.as_deref(), &period)
            }
            BillingCommands::Sandboxes {
                since,
                until,
                sandboxes,
                app,
            } => commands::billing::sandboxes(
                since.as_deref(),
                until.as_deref(),
                &sandboxes,
                app.as_deref(),
            ),
        },

        Commands::Projects(sub) => match sub {
            ProjectsCommands::GitCredential { operation } => {
                commands::projects::git_credential(&operation)
            }
        },

        Commands::Orgs(sub) => match sub {
            OrgsCommands::List => commands::orgs::list(),
            OrgsCommands::Members(members_sub) => match members_sub {
                MembersCommands::List => commands::orgs::list_members(),
                MembersCommands::SetRole { user_id, role } => {
                    commands::orgs::set_role(&user_id, &role)
                }
            },
            OrgsCommands::Invite { email, role } => commands::orgs::invite(&email, &role),
            OrgsCommands::Switch { org_slug } => commands::orgs::switch(&org_slug),
            OrgsCommands::Sso(sso_sub) => match sso_sub {
                OrganizationSsoCommands::Status => commands::organization_sso::status(),
                OrganizationSsoCommands::Portal { no_browser } => {
                    commands::organization_sso::portal(no_browser, false)
                }
                OrganizationSsoCommands::Directory { no_browser } => {
                    commands::organization_sso::portal(no_browser, true)
                }
                OrganizationSsoCommands::Enforce { no_browser } => {
                    commands::organization_sso::enforce(no_browser)
                }
                OrganizationSsoCommands::Enforcement(enforcement_sub) => match enforcement_sub {
                    OrganizationSsoEnforcementCommands::Disable { no_browser } => {
                        commands::organization_sso::disable_enforcement(no_browser)
                    }
                },
                OrganizationSsoCommands::Doctor => commands::organization_sso::doctor(),
            },
        },

        Commands::Apps(sub) => match sub {
            AppsCommands::List { page, per_page } => commands::apps::list(page, per_page),
            AppsCommands::Show { app_name, app } => {
                commands::apps::status(app_name.as_deref().or(app.as_deref()))
            }
            AppsCommands::Delete {
                app_name,
                confirmed,
                preflight: _,
            } => commands::apps::delete(&app_name, confirmed),
            AppsCommands::Consumers(sub) => match sub {
                ConsumerCommands::List { app } => commands::apps::consumers(app.as_deref()),
                ConsumerCommands::Create { name, app } => {
                    commands::apps::create_consumer(&name, app.as_deref())
                }
                ConsumerCommands::Delete {
                    consumer,
                    app,
                    confirmed,
                } => commands::apps::delete_consumer(&consumer, app.as_deref(), confirmed),
            },
            AppsCommands::Keys(sub) => match sub {
                AppKeyCommands::List { consumer, app } => {
                    commands::apps::keys(&consumer, app.as_deref())
                }
                AppKeyCommands::Create {
                    name,
                    consumer,
                    create_consumer,
                    scopes,
                    rate_limit_rpm,
                    prefix,
                    app,
                } => commands::apps::create_key(
                    &name,
                    &consumer,
                    create_consumer,
                    &scopes,
                    rate_limit_rpm,
                    prefix.as_deref(),
                    app.as_deref(),
                ),
                AppKeyCommands::Revoke { key_id, app } => {
                    commands::apps::revoke_key(&key_id, app.as_deref())
                }
            },
            AppsCommands::Invite { email, app, role } => {
                commands::apps::invite(&email, &role, app.as_deref())
            }
            AppsCommands::Invites { app, cursor } => {
                commands::apps::invites(app.as_deref(), cursor.as_deref())
            }
            AppsCommands::InviteResend { invite_id, app } => {
                commands::apps::resend_invite(&invite_id, app.as_deref())
            }
            AppsCommands::InviteRevoke { invite_id, app } => {
                commands::apps::revoke_invite(&invite_id, app.as_deref())
            }
            AppsCommands::Members { app, cursor } => {
                commands::apps::members(app.as_deref(), cursor.as_deref())
            }
            AppsCommands::MemberRole {
                membership_id,
                role,
                app,
            } => commands::apps::set_member_role(&membership_id, &role, app.as_deref()),
            AppsCommands::MemberRemove { membership_id, app } => {
                commands::apps::remove_member(&membership_id, app.as_deref())
            }
        },

        Commands::Env(sub) => match sub {
            EnvCommands::Set {
                key_value,
                app,
                services,
                restart,
                env,
                stdin,
                value_file,
                secret,
                config,
                allowed_hosts,
                preflight: _,
            } => {
                let value_source = if stdin {
                    commands::env::ValueSource::Stdin
                } else if let Some(ref path) = value_file {
                    commands::env::ValueSource::File(path)
                } else {
                    commands::env::ValueSource::Inline
                };
                commands::env::set(
                    &key_value,
                    app.as_deref(),
                    &services,
                    restart,
                    &env,
                    &value_source,
                    &crate::api_client::EnvVarStorage {
                        is_secret: commands::env::requested_is_secret(secret, config),
                        allowed_hosts: &allowed_hosts,
                    },
                )
            }
            EnvCommands::List { app, services, env } => {
                commands::env::list(app.as_deref(), &services, &env)
            }
            EnvCommands::Unset {
                key,
                app,
                services,
                env,
                preflight: _,
            } => commands::env::remove(&key, app.as_deref(), &services, &env),
            EnvCommands::Get {
                key,
                app,
                service,
                env,
            } => commands::env::get(&key, app.as_deref(), service.as_deref(), &env),
            EnvCommands::Import {
                file,
                app,
                services,
                all,
                secret,
                config,
                env,
                preflight: _,
            } => {
                let secret = commands::env::requested_is_secret(secret, config);
                if all {
                    commands::env::import_all_services(app.as_deref(), &env, secret);
                } else {
                    commands::env::import_vars(
                        file.as_deref(),
                        app.as_deref(),
                        &services,
                        &env,
                        secret,
                    );
                }
            }
        },

        Commands::Runners(sub) => match sub {
            RunnersCommands::Connect { app } => commands::runners::connect(app.as_deref()),
            RunnersCommands::List => commands::runners::list(),
        },

        Commands::EmailDomains(sub) => match sub {
            EmailDomainsCommands::Add { domain } => commands::email_domains::add(&domain),
            EmailDomainsCommands::List => commands::email_domains::list(),
            EmailDomainsCommands::Verify { domain } => commands::email_domains::verify(&domain),
            EmailDomainsCommands::Remove { domain, yes } => {
                commands::email_domains::remove(&domain, yes)
            }
        },

        Commands::Notifications(sub) => match sub {
            NotificationsCommands::List => commands::notifications::list(),
            NotificationsCommands::Set { category, value } => {
                commands::notifications::set(&category, &value)
            }
        },

        Commands::Services(sub) => match sub {
            ServicesCommands::List { app, env } => commands::services::list(app.as_deref(), &env),
            ServicesCommands::Show {
                service_name,
                app,
                service,
                env,
            } => {
                let resolved = service_name.or(service).unwrap_or_else(|| {
                    output::error(
                        "Service name required.",
                        &crate::errors::ErrorCode::InvalidFormat,
                        Some("Pass --service <name> or supply the name positionally."),
                    );
                    std::process::exit(1);
                });
                commands::services::info(&resolved, app.as_deref(), &env)
            }
            ServicesCommands::Add {
                service_type,
                app,
                name,
            } => commands::services::add(&service_type, app.as_deref(), &name),
            ServicesCommands::Remove {
                service_type,
                app,
                name,
                confirmed,
            } => commands::services::remove(&service_type, app.as_deref(), &name, confirmed),
        },

        Commands::Edge(sub) => match sub {
            EdgeCommands::Routes(routes_sub) => match routes_sub {
                EdgeRoutesCommands::List { app, env } => {
                    commands::edge::list_routes(app.as_deref(), env.as_deref())
                }
            },
            EdgeCommands::Policy(policy_sub) => match policy_sub {
                EdgePolicyCommands::Get { app, env } => {
                    commands::edge::policy_get(app.as_deref(), &env)
                }
                EdgePolicyCommands::Check { ip, app, env } => {
                    commands::edge::policy_check(&ip, app.as_deref(), &env)
                }
            },
            EdgeCommands::Cache { app } => commands::edge::cache(app.as_deref()),
        },

        Commands::Storage(sub) => match sub {
            StorageCommands::Ls {
                prefix,
                app,
                name,
                env,
                limit,
            } => commands::storage::ls(app.as_deref(), &name, &env, prefix.as_deref(), limit),
            StorageCommands::Usage { app, name, env } => {
                commands::storage::usage(app.as_deref(), &name, &env)
            }
            StorageCommands::Rm {
                object_path,
                app,
                name,
                env,
                yes,
                preflight: _,
            } => commands::storage::rm(app.as_deref(), &name, &env, &object_path, yes),
            StorageCommands::Versions {
                object_path,
                app,
                name,
                env,
            } => commands::storage::versions(app.as_deref(), &name, &env, &object_path),
            StorageCommands::Restore {
                object_path,
                generation,
                app,
                name,
                env,
            } => commands::storage::restore(app.as_deref(), &name, &env, &object_path, &generation),
        },

        Commands::Domains(sub) => match sub {
            DomainsCommands::List { app } => commands::domains::list(app.as_deref()),
            DomainsCommands::Show { hostname, app } => {
                commands::domains::status(&hostname, app.as_deref())
            }
            DomainsCommands::Watch {
                hostname,
                app,
                timeout,
            } => commands::domains::watch(&hostname, app.as_deref(), timeout),
        },

        Commands::Skills(sub) => match sub {
            SkillsCommands::Install { path, print } => commands::skills::install(path, print),
        },

        Commands::Db(sub) => match sub {
            DbCommands::Query {
                sql,
                app,
                env,
                limit,
                copy,
                preflight: _,
            } => commands::db::query(app.as_deref(), &sql, &env, limit, copy.as_deref()),
            DbCommands::Schema { app } => commands::db::schema(app.as_deref()),
            DbCommands::Dump {
                app,
                env,
                output,
                format,
            } => commands::db::dump(app.as_deref(), &env, &output, &format),
            DbCommands::Import {
                file,
                app,
                env,
                yes,
                preflight: _,
            } => commands::db_import::import(app.as_deref(), &env, &file, yes),
            DbCommands::Restore {
                app,
                env,
                to,
                name,
                new: true,
                yes: _,
                preflight: _,
            } => commands::db_copies::restore_new(app.as_deref(), name.as_deref(), &env, &to),
            DbCommands::Restore {
                app,
                env,
                to,
                name,
                new: false,
                yes,
                preflight: _,
            } => commands::db::restore(app.as_deref(), name.as_deref(), &env, &to, yes),
            DbCommands::Branch {
                app,
                env,
                name,
                preflight: _,
            } => commands::db_copies::branch(app.as_deref(), name.as_deref(), &env),
            DbCommands::Copies(DbCopiesCommands::List { app, name }) => {
                commands::db_copies::list(app.as_deref(), name.as_deref())
            }
            DbCommands::Copies(DbCopiesCommands::Delete { id, app, name, yes }) => {
                commands::db_copies::delete(app.as_deref(), name.as_deref(), &id, yes)
            }
        },

        Commands::Cron(sub) => match sub {
            CronCommands::List { app, env } => commands::cron::list(app.as_deref(), &env),
            CronCommands::Show {
                name,
                app,
                name_flag,
                env,
            } => {
                let resolved = name.or(name_flag).unwrap_or_else(|| {
                    output::error(
                        "Cron job name required.",
                        &crate::errors::ErrorCode::InvalidFormat,
                        Some("Pass --name <job> or supply the name positionally."),
                    );
                    std::process::exit(1);
                });
                commands::cron::show(app.as_deref(), &resolved, &env)
            }
            CronCommands::Run {
                name,
                app,
                name_flag,
                env,
                no_wait,
                preflight: _,
            } => {
                let resolved = name.or(name_flag).unwrap_or_else(|| {
                    output::error(
                        "Cron job name required.",
                        &crate::errors::ErrorCode::InvalidFormat,
                        Some("Pass --name <job> or supply the name positionally."),
                    );
                    std::process::exit(1);
                });
                commands::cron::run(app.as_deref(), &resolved, &env, !no_wait)
            }
        },

        Commands::Sandboxes(sub) => match sub {
            SandboxesCommands::Create(args) => commands::sandboxes::create(&args),
            SandboxesCommands::Shell {
                sandbox_id,
                workdir,
                timeout,
                command,
            } => commands::sandbox_shell::shell(&sandbox_id, &command, workdir.as_deref(), timeout),
            SandboxesCommands::Exec {
                sandbox_id,
                workdir,
                env,
                timeout,
                command,
            } => {
                commands::sandboxes::exec(&sandbox_id, &command, workdir.as_deref(), &env, timeout)
            }
            SandboxesCommands::Cp {
                source,
                destination,
            } => commands::sandboxes::cp(&source, &destination),
            SandboxesCommands::Ls { sandbox_id, path } => {
                commands::sandboxes::ls(&sandbox_id, &path)
            }
            SandboxesCommands::List { app, tags } => {
                commands::sandboxes::list(app.as_deref(), &tags)
            }
            SandboxesCommands::Logs { sandbox_id } => commands::sandboxes::logs(&sandbox_id),
            SandboxesCommands::Tag {
                sandbox_id,
                tags,
                clear,
            } => commands::sandboxes::tag(&sandbox_id, &tags, clear),
            SandboxesCommands::Network {
                sandbox_id,
                open: _, // what the others say when none is given
                network,
            } => commands::sandboxes::network(&sandbox_id, &network),
            SandboxesCommands::Terminate {
                sandbox_id,
                confirmed,
                preflight: _,
            } => commands::sandboxes::terminate(&sandbox_id, confirmed),
        },

        Commands::Events(sub) => match sub {
            EventsCommands::List { app, status } => {
                commands::events::list(app.as_deref(), status.as_deref())
            }
            EventsCommands::Repair { event_id, app } => {
                commands::events::start_repair(app.as_deref(), &event_id)
            }
            EventsCommands::Diff { event_id, app } => {
                commands::events::diff(app.as_deref(), &event_id)
            }
            EventsCommands::Approve {
                event_id,
                commit,
                app,
            } => commands::events::approve(app.as_deref(), &event_id, &commit),
            EventsCommands::Merge { event_id, app } => {
                commands::events::merge(app.as_deref(), &event_id)
            }
        },

        Commands::Doctor(sub) => match sub {
            DoctorCommands::Accounts { app } => commands::doctor::accounts(app.as_deref()),
            DoctorCommands::ManagedServices { app } => {
                commands::doctor::managed_services(app.as_deref())
            }
        },

        Commands::Feedback {
            message,
            category,
            app,
            context,
        } => commands::feedback::feedback(&message, &category, app.as_deref(), context.as_deref()),

        Commands::Docs { topic } => commands::docs::docs(topic.as_deref()),

        Commands::Discover => commands::command_tree::commands(),

        Commands::Logs { command, options } => match command.map(|boxed| *boxed) {
            Some(LogsSubcommands::Build {
                deploy_id,
                app,
                follow,
                preview,
            }) => commands::deploys::logs(
                deploy_id.as_deref(),
                app.or(options.app).as_deref(),
                follow,
                // `floo logs --preview x build` names the preview before `build`.
                preview.or(options.preview).as_deref(),
            ),
            Some(LogsSubcommands::Query { options: sub }) => runtime_logs(sub.over(options)),
            Some(LogsSubcommands::Tail { options: sub }) => {
                let options = sub.over(options);
                if options.output.is_some() {
                    output::error(
                        "`floo logs tail` cannot write to --output.",
                        &crate::errors::ErrorCode::InvalidFormat,
                        Some("Use `floo logs query --output <path>` for a finite log snapshot."),
                    );
                    std::process::exit(1);
                }
                runtime_logs(LogsOptions {
                    live: true,
                    ..options
                })
            }
            None => runtime_logs(options),
        },
        Commands::Version => commands::update::version(),
        Commands::Update {
            version,
            preflight: _,
        } => commands::update::update(version.as_deref()),
    }

    // Post-command: apply any update that was downloaded during this run
    if let Some(handle) = version_handle {
        handle.apply_and_notify(VERSION);
    }
}

#[cfg(test)]
#[path = "cli/guidance_tests.rs"]
mod guidance_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn argv(parts: &[&str]) -> Vec<OsString> {
        parts.iter().map(OsString::from).collect()
    }

    /// Help routes callers to the generated topic index instead of duplicating
    /// a static list that can drift from the registry.
    #[test]
    fn docs_help_routes_to_generated_topic_index() {
        let mut cmd = Cli::command();
        let docs = cmd
            .find_subcommand_mut("docs")
            .expect("docs subcommand exists");
        let help = docs.render_long_help().to_string();
        assert!(help.contains("floo docs"));
        assert!(help.contains("floo docs --json"));
        assert!(!help.contains("golden-path, quickstart"));
    }

    fn strs(args: &[OsString]) -> Vec<&str> {
        args.iter().map(|a| a.to_str().unwrap()).collect()
    }

    #[test]
    fn removed_commands_and_service_tier_are_rejected() {
        output::set_json_mode(false);
        output::set_dry_run_mode(false);
        for args in [
            vec!["floo", "apps", "stop", "my-app"],
            vec!["floo", "apps", "resume", "my-app"],
            vec!["floo", "apps", "status", "my-app"],
            vec![
                "floo", "releases", "rollback", "--app", "my-app", "--to", "deploy-1",
            ],
            vec!["floo", "db", "branches", "list", "feat-db-abcde"],
            vec!["floo", "db", "branches", "show", "feat-db-abcde"],
            vec!["floo", "db", "branches", "reset", "feat-db-abcde"],
            vec!["floo", "preview", "list"],
            vec!["floo", "services", "add", "postgres", "--tier", "basic"],
        ] {
            assert!(Cli::try_parse_from(&args).is_err(), "accepted {args:?}");
        }
    }

    #[test]
    fn deprecated_dry_run_flag_is_a_hidden_compatibility_alias() {
        let cli = Cli::try_parse_from([
            "floo",
            "deploy",
            "--dry-run",
            "--rebuild",
            "--app",
            "my-app",
        ])
        .unwrap_or_else(|error| panic!("deprecated --dry-run alias must parse: {error}"));
        let Commands::Deploy { preflight, .. } = cli.command else {
            panic!("expected deploy command");
        };
        assert!(preflight.dry_run);

        let mut root = Cli::command();
        let deploy = root.find_subcommand_mut("deploy").expect("deploy command");
        let preflight = deploy
            .get_arguments()
            .find(|argument| argument.get_id() == "dry_run")
            .expect("deploy preflight argument");
        assert_eq!(preflight.get_long(), Some("preflight"));
        assert!(
            preflight
                .get_all_aliases()
                .is_some_and(|aliases| aliases.contains(&"dry-run")),
            "deprecated --dry-run spelling must remain parseable"
        );
        assert!(
            preflight
                .get_visible_aliases()
                .is_none_or(|aliases| !aliases.contains(&"dry-run")),
            "deprecated --dry-run spelling must stay out of first-party help"
        );
    }

    #[test]
    fn rewrite_version_long_flag() {
        let out = rewrite_bare_version_flag(argv(&["floo", "--version"]));
        assert_eq!(strs(&out), vec!["floo", "version"]);
    }

    #[test]
    fn rewrite_version_short_flag() {
        let out = rewrite_bare_version_flag(argv(&["floo", "-V"]));
        assert_eq!(strs(&out), vec!["floo", "version"]);
    }

    #[test]
    fn rewrite_version_with_json_flag() {
        // Non-version flags keep their relative order; `version` is appended
        // at the end regardless of where --version was in the original args.
        let out = rewrite_bare_version_flag(argv(&["floo", "--json", "--version"]));
        assert_eq!(strs(&out), vec!["floo", "--json", "version"]);

        let out = rewrite_bare_version_flag(argv(&["floo", "--version", "--json"]));
        assert_eq!(strs(&out), vec!["floo", "--json", "version"]);
    }

    #[test]
    fn rewrite_leaves_subcommand_unchanged() {
        // If a subcommand is already present, don't touch --version — let clap
        // handle any flag validation at the subcommand level.
        let out = rewrite_bare_version_flag(argv(&["floo", "status", "--app", "my-app"]));
        assert_eq!(strs(&out), vec!["floo", "status", "--app", "my-app"]);
    }

    #[test]
    fn rewrite_leaves_version_subcommand_unchanged() {
        let out = rewrite_bare_version_flag(argv(&["floo", "version"]));
        assert_eq!(strs(&out), vec!["floo", "version"]);
    }

    #[test]
    fn rewrite_leaves_bare_invocation_unchanged() {
        // `floo` alone should still hit clap's "missing subcommand" help path.
        let out = rewrite_bare_version_flag(argv(&["floo"]));
        assert_eq!(strs(&out), vec!["floo"]);
    }

    #[test]
    fn rewrite_leaves_help_flag_alone() {
        // --help has its own clap short-circuit and we don't need to network for it.
        let out = rewrite_bare_version_flag(argv(&["floo", "--help"]));
        assert_eq!(strs(&out), vec!["floo", "--help"]);
    }

    #[test]
    fn rewrite_moves_legacy_global_preflight_to_the_leaf() {
        let out = rewrite_preflight_flag_position(argv(&[
            "floo",
            "--json",
            "--dry-run",
            "env",
            "set",
            "K=V",
        ]));
        assert_eq!(
            strs(&out),
            vec!["floo", "--json", "env", "set", "K=V", "--dry-run"]
        );
        Cli::try_parse_from(out).expect("normalized supported invocation must parse");
    }

    #[test]
    fn rewrite_keeps_passthrough_preflight_with_the_child_process() {
        let out = rewrite_preflight_flag_position(argv(&[
            "floo",
            "run",
            "--service",
            "api",
            "--",
            "echo",
            "--preflight",
        ]));
        assert_eq!(
            strs(&out),
            vec![
                "floo",
                "run",
                "--service",
                "api",
                "--",
                "echo",
                "--preflight"
            ]
        );
    }

    #[test]
    fn preflight_supported_commands_accept_the_flag() {
        let invocations: &[(&str, &[&str])] = &[
            ("init", &["floo", "init", "--preflight"]),
            ("deploy", &["floo", "deploy", "--preflight"]),
            ("dev", &["floo", "dev", "--preflight"]),
            ("update", &["floo", "update", "--preflight"]),
            ("env set", &["floo", "env", "set", "K=V", "--preflight"]),
            ("env unset", &["floo", "env", "unset", "K", "--preflight"]),
            (
                "env import",
                &["floo", "env", "import", ".env", "--preflight"],
            ),
            (
                "apps delete",
                &["floo", "apps", "delete", "myapp", "--preflight"],
            ),
            ("cron run", &["floo", "cron", "run", "myjob", "--preflight"]),
            (
                "rollback",
                &["floo", "rollback", "myapp", "abc", "--preflight"],
            ),
            (
                "db query",
                &[
                    "floo",
                    "db",
                    "query",
                    "SELECT 1",
                    "--app",
                    "myapp",
                    "--preflight",
                ],
            ),
            (
                "previews delete",
                &["floo", "previews", "delete", "feat-example", "--preflight"],
            ),
            (
                "previews reset",
                &[
                    "floo",
                    "previews",
                    "reset",
                    "feat-db-abcde",
                    "--app",
                    "myapp",
                    "--resource",
                    "postgres:default",
                    "--preflight",
                ],
            ),
        ];

        for (label, args) in invocations {
            Cli::try_parse_from(args.iter().copied())
                .unwrap_or_else(|e| panic!("clap rejected '{label}' invocation {args:?}: {e}"));
        }
    }

    #[test]
    fn unsupported_commands_neither_advertise_nor_accept_preflight() {
        let mut root = Cli::command();
        let feedback_help = root
            .find_subcommand_mut("feedback")
            .expect("feedback command")
            .render_long_help()
            .to_string();
        assert!(!feedback_help.contains("--preflight"));

        let mut root = Cli::command();
        let connect_help = root
            .find_subcommand_mut("connect")
            .expect("connect command")
            .render_long_help()
            .to_string();
        assert!(!connect_help.contains("--preflight"));

        assert!(Cli::try_parse_from(["floo", "feedback", "message", "--preflight"]).is_err());
        assert!(Cli::try_parse_from(["floo", "connect", "owner/repo", "--preflight"]).is_err());
    }

    #[test]
    fn feedback_accepts_flag_shaped_messages_with_trailing_options() {
        let cli = Cli::try_parse_from([
            "floo",
            "feedback",
            "--no-deploy",
            "--category",
            "bug",
            "--context",
            "deploy unexpectedly ran",
        ])
        .expect("flag-shaped feedback message must parse");

        let Commands::Feedback {
            message,
            category,
            context,
            ..
        } = cli.command
        else {
            panic!("expected feedback command");
        };
        assert_eq!(message, "--no-deploy");
        assert_eq!(category, "bug");
        assert_eq!(context.as_deref(), Some("deploy unexpectedly ran"));
    }

    #[test]
    fn passthrough_preflight_flag_does_not_enable_preview_mode() {
        assert!(!preflight_flag_in_argv(&argv(&[
            "floo",
            "run",
            "--service",
            "api",
            "--",
            "echo",
            "--preflight",
        ])));
    }

    #[test]
    fn analytics_accepts_app_flag_and_positional() {
        // --app flag form, consistent with `floo logs`
        let cli = Cli::try_parse_from(["floo", "analytics", "--app", "myapp"]).unwrap();
        let Commands::Analytics { app, app_flag, .. } = cli.command else {
            panic!("expected Analytics");
        };
        assert_eq!(app_flag.or(app), Some("myapp".to_string()));

        // positional form still works (back-compat)
        let cli = Cli::try_parse_from(["floo", "analytics", "myapp"]).unwrap();
        let Commands::Analytics { app, app_flag, .. } = cli.command else {
            panic!("expected Analytics");
        };
        assert_eq!(app_flag.or(app), Some("myapp".to_string()));
    }

    #[test]
    fn analytics_app_flag_takes_precedence_over_positional() {
        let cli = Cli::try_parse_from(["floo", "analytics", "pos", "--app", "flag"]).unwrap();
        let Commands::Analytics { app, app_flag, .. } = cli.command else {
            panic!("expected Analytics");
        };
        assert_eq!(app_flag.or(app), Some("flag".to_string()));
    }

    #[test]
    fn analytics_omitted_app_is_org_level() {
        let cli = Cli::try_parse_from(["floo", "analytics"]).unwrap();
        let Commands::Analytics { app, app_flag, .. } = cli.command else {
            panic!("expected Analytics");
        };
        assert_eq!(app_flag.or(app), None);
    }

    // --- #1161: `--service` canonical, `--services` alias, CLI-wide ---
    //
    // Every service-targeting flag accepts both spellings so agents never have
    // to special-case singular vs plural per subcommand. Canonical is
    // `--service`; `--services` is a visible alias (same arg id), so existing
    // scripts keep working and `--service` is the one true name in help.

    #[test]
    fn logs_preview_replaces_env_and_deployment() {
        for flag in ["--env", "--deployment", "--requests"] {
            let mut argv = vec!["floo", "logs", "--preview", "feat-x", flag];
            if flag != "--requests" {
                argv.push("dev");
            }
            assert!(
                Cli::try_parse_from(argv).is_err(),
                "`logs --preview` must reject {flag}"
            );
        }
        let cli = Cli::try_parse_from(["floo", "logs", "tail", "--preview", "feat-x"]).unwrap();
        let Commands::Logs { command, .. } = cli.command else {
            panic!("expected Logs");
        };
        let Some(LogsSubcommands::Tail { options }) = command.map(|boxed| *boxed) else {
            panic!("expected logs tail");
        };
        assert_eq!(options.preview.as_deref(), Some("feat-x"));
    }

    #[test]
    fn logs_options_before_a_subcommand_fill_its_gaps() {
        let cli = Cli::try_parse_from([
            "floo",
            "logs",
            "--preview",
            "feat-x",
            "--since",
            "1h",
            "query",
            "--since",
            "5m",
        ])
        .unwrap();
        let Commands::Logs { command, options } = cli.command else {
            panic!("expected Logs");
        };
        let Some(LogsSubcommands::Query { options: sub }) = command.map(|boxed| *boxed) else {
            panic!("expected logs query");
        };
        let merged = sub.over(options);
        assert_eq!(merged.preview.as_deref(), Some("feat-x"));
        assert_eq!(merged.since.as_deref(), Some("5m"), "the subcommand wins");
        assert!(!merged.live, "--live stays the subcommand's own");
    }

    #[test]
    fn status_preview_stands_alone() {
        assert!(Cli::try_parse_from(["floo", "status", "--preview", "feat-x"]).is_ok());
        for flag in ["--wait", "--commit"] {
            let mut argv = vec!["floo", "status", "--preview", "feat-x", flag];
            if flag == "--commit" {
                argv.push("abc1234");
            }
            assert!(
                Cli::try_parse_from(argv).is_err(),
                "`status --preview` follows no dev deploy, so it rejects {flag}"
            );
        }
    }

    #[test]
    fn logs_build_takes_a_deploy_or_a_preview() {
        let cli = Cli::try_parse_from(["floo", "logs", "build", "abc123", "-f"]).unwrap();
        let Commands::Logs { command, .. } = cli.command else {
            panic!("expected Logs");
        };
        let Some(LogsSubcommands::Build {
            deploy_id, follow, ..
        }) = command.map(|boxed| *boxed)
        else {
            panic!("expected logs build");
        };
        assert_eq!(deploy_id.as_deref(), Some("abc123"));
        assert!(follow);
        assert!(
            Cli::try_parse_from(["floo", "logs", "build", "abc123", "--preview", "feat-x"])
                .is_err(),
            "a deploy ID and --preview name two deploys"
        );
    }

    #[test]
    fn run_accepts_both_service_spellings() {
        for flag in ["--service", "--services"] {
            let cli = Cli::try_parse_from(["floo", "run", flag, "api", "--", "echo", "hi"])
                .unwrap_or_else(|e| panic!("clap rejected `run {flag}`: {e}"));
            let Commands::Run { service, .. } = cli.command else {
                panic!("expected Run");
            };
            assert_eq!(service, "api", "run {flag}");
        }
    }

    #[test]
    fn env_get_accepts_both_service_spellings() {
        for flag in ["--service", "--services"] {
            let cli = Cli::try_parse_from(["floo", "env", "get", "KEY", flag, "api"])
                .unwrap_or_else(|e| panic!("clap rejected `env get {flag}`: {e}"));
            let Commands::Env(EnvCommands::Get { service, .. }) = cli.command else {
                panic!("expected Env::Get");
            };
            assert_eq!(service.as_deref(), Some("api"), "env get {flag}");
        }
    }

    #[test]
    fn logs_accepts_both_service_spellings_and_repeats() {
        for flag in ["--service", "--services"] {
            let cli = Cli::try_parse_from(["floo", "logs", flag, "api", flag, "web"])
                .unwrap_or_else(|e| panic!("clap rejected `logs {flag}`: {e}"));
            let Commands::Logs { options, .. } = cli.command else {
                panic!("expected Logs");
            };
            assert_eq!(options.services, vec!["api", "web"], "logs {flag}");
        }
    }

    #[test]
    fn env_set_accepts_both_service_spellings_and_repeats() {
        for flag in ["--service", "--services"] {
            let cli = Cli::try_parse_from(["floo", "env", "set", "K=V", flag, "api", flag, "web"])
                .unwrap_or_else(|e| panic!("clap rejected `env set {flag}`: {e}"));
            let Commands::Env(EnvCommands::Set { services, .. }) = cli.command else {
                panic!("expected Env::Set");
            };
            assert_eq!(services, vec!["api", "web"], "env set {flag}");
        }
    }

    #[test]
    fn deploy_rebuild_accepts_both_service_spellings_and_short() {
        for flag in ["--service", "--services", "-s"] {
            let cli = Cli::try_parse_from(["floo", "deploy", "--rebuild", flag, "api"])
                .unwrap_or_else(|e| panic!("clap rejected `deploy --rebuild {flag}`: {e}"));
            let Commands::Deploy { services, .. } = cli.command else {
                panic!("expected Deploy");
            };
            assert_eq!(services, vec!["api"], "deploy --rebuild {flag}");
        }
    }

    #[test]
    fn rebuild_and_restart_flags_only_go_with_each_other() {
        for args in [
            &["floo", "deploy", "--app", "shop"][..],
            &["floo", "deploy", "--service", "api"],
            &["floo", "deploy", "--restart", "--skip-migrations"],
            &["floo", "deploy", "--rebuild", "--restart"],
            &["floo", "deploy", "--rebuild", "--hosted"],
            &["floo", "deploy", "--restart", "--name", "shop-2"],
        ] {
            assert!(Cli::try_parse_from(args).is_err(), "accepted {args:?}");
        }
        for args in [
            &[
                "floo",
                "deploy",
                "--rebuild",
                "--app",
                "shop",
                "--skip-migrations",
            ][..],
            &[
                "floo",
                "deploy",
                "--restart",
                "--app",
                "shop",
                "--service",
                "api",
            ],
        ] {
            assert!(Cli::try_parse_from(args).is_ok(), "rejected {args:?}");
        }
    }

    #[test]
    fn mixed_service_spellings_address_one_arg() {
        // Both spellings target the same arg id, so on a repeatable flag they
        // accumulate in order rather than colliding as two distinct args.
        let cli =
            Cli::try_parse_from(["floo", "logs", "--service", "api", "--services", "web"]).unwrap();
        let Commands::Logs { options, .. } = cli.command else {
            panic!("expected Logs");
        };
        assert_eq!(options.services, vec!["api", "web"]);
    }

    // --- #192: comma-separated lists on multi-value service flags ---

    #[test]
    fn multi_value_service_flag_splits_on_comma() {
        // The repeatable Vec service flags accept comma-separated lists, and
        // the comma form composes with repetition.
        let cli = Cli::try_parse_from(["floo", "logs", "--service", "api,web"]).unwrap();
        let Commands::Logs { options, .. } = cli.command else {
            panic!("expected Logs");
        };
        assert_eq!(options.services, vec!["api", "web"]);

        // Comma and repetition accumulate together.
        let cli = Cli::try_parse_from([
            "floo",
            "logs",
            "--service",
            "api,web",
            "--services",
            "worker",
        ])
        .unwrap();
        let Commands::Logs { options, .. } = cli.command else {
            panic!("expected Logs");
        };
        assert_eq!(options.services, vec!["api", "web", "worker"]);

        // `env set` is the same shape.
        let cli =
            Cli::try_parse_from(["floo", "env", "set", "K=V", "--service", "api,worker"]).unwrap();
        let Commands::Env(EnvCommands::Set { services, .. }) = cli.command else {
            panic!("expected Env::Set");
        };
        assert_eq!(services, vec!["api", "worker"]);
    }

    #[test]
    fn single_value_service_flag_does_not_split_on_comma() {
        // The delimiter is scoped to the repeatable Vec flags; single-target
        // flags keep the value intact (a bogus name here, but unsplit).
        let cli =
            Cli::try_parse_from(["floo", "env", "get", "KEY", "--service", "api,web"]).unwrap();
        let Commands::Env(EnvCommands::Get { service, .. }) = cli.command else {
            panic!("expected Env::Get");
        };
        assert_eq!(service.as_deref(), Some("api,web"));
    }

    #[test]
    fn domains_list_rejects_service_flag() {
        // #1161: custom domains are app/ingress-level, so `list` no
        // longer accept a service target (it was required-but-ignored before).
        // clap must reject the removed flag in either spelling.
        let invocations: &[&[&str]] = &[
            &["floo", "domains", "list", "--service", "api"],
            &["floo", "domains", "list", "--services", "api"],
        ];
        for args in invocations {
            let err = parse_err(args);
            assert_eq!(
                err.kind(),
                clap::error::ErrorKind::UnknownArgument,
                "expected UnknownArgument for {args:?}",
            );
        }
    }

    #[test]
    fn orgs_invite_role_flag_parses_defaults_and_validates() {
        // #1161: `orgs invite --role` captures the role in one step; the
        // default is member; clap rejects anything outside admin/member/viewer.
        let cli =
            Cli::try_parse_from(["floo", "orgs", "invite", "a@x.com", "--role", "admin"]).unwrap();
        let Commands::Orgs(OrgsCommands::Invite { email, role }) = cli.command else {
            panic!("expected Orgs::Invite");
        };
        assert_eq!(email, "a@x.com");
        assert_eq!(role, "admin");

        let cli = Cli::try_parse_from(["floo", "orgs", "invite", "a@x.com"]).unwrap();
        let Commands::Orgs(OrgsCommands::Invite { role, .. }) = cli.command else {
            panic!("expected Orgs::Invite");
        };
        assert_eq!(role, "member", "default role");

        let err = parse_err(&["floo", "orgs", "invite", "a@x.com", "--role", "owner"]);
        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
    }

    // --- `--json` arg-error contract (#1156) ---

    /// Parse `args` expecting failure, returning the clap error. Avoids
    /// `unwrap_err()`, which would require `Cli: Debug` (not derived).
    fn parse_err(args: &[&str]) -> clap::Error {
        match Cli::try_parse_from(args.iter().copied()) {
            Ok(_) => panic!("expected a clap parse error for {args:?}"),
            Err(e) => e,
        }
    }

    #[test]
    fn json_flag_detected_anywhere_before_separator() {
        assert!(json_flag_in_argv(&argv(&["floo", "--json", "doctor"])));
        assert!(json_flag_in_argv(&argv(&["floo", "doctor", "--json"])));
        assert!(!json_flag_in_argv(&argv(&["floo", "doctor"])));
        assert!(!json_flag_in_argv(&argv(&["floo"])));
    }

    #[test]
    fn json_flag_after_double_dash_does_not_count() {
        // `--json` in passthrough args is the wrapped command's flag, not a
        // request for the CLI's JSON output mode.
        assert!(!json_flag_in_argv(&argv(&[
            "floo",
            "run",
            "--service",
            "api",
            "--",
            "mycmd",
            "--json",
        ])));
        // …but a real `--json` before the separator still counts.
        assert!(json_flag_in_argv(&argv(&[
            "floo",
            "run",
            "--json",
            "--service",
            "api",
            "--",
            "mycmd",
            "--json",
        ])));
    }

    #[test]
    fn clap_error_message_strips_prefix_and_usage() {
        // The #1156 case: `floo doctor --json` (missing subcommand) yields a
        // `MissingSubcommand` error rendered as
        //   error: 'floo doctor' requires a subcommand but one was not provided
        //     [subcommands: ...]
        //   Usage: ...
        // The JSON message keeps only the first actionable line, with clap's
        // `error:` prefix and the usage/hint block dropped.
        let err = parse_err(&["floo", "doctor", "--json"]);
        let msg = clap_error_message(&err);
        assert!(
            msg.contains("requires a subcommand but one was not provided"),
            "unexpected message: {msg}",
        );
        assert!(!msg.starts_with("error:"));
        assert!(!msg.contains("Usage:"));
        assert!(!msg.contains("[subcommands:"));
    }

    #[test]
    fn clap_error_message_names_the_missing_arguments() {
        // `floo sandboxes exec --json` with nothing to run: clap names what is
        // missing only on the indented lines under the first, so a message cut to
        // the first line told an agent nothing it could act on.
        output::set_json_mode(false);
        output::set_dry_run_mode(false);
        let err = parse_err(&["floo", "sandboxes", "exec", "sb-1", "--json"]);
        let msg = clap_error_message(&err);
        assert_eq!(
            msg,
            "the following required arguments were not provided: <COMMAND>..."
        );
    }

    #[test]
    fn clap_missing_subcommand_is_a_real_error_not_a_help_display() {
        // The discriminator the run() error path relies on: a missing
        // subcommand under `--json` is `use_stderr() == true`, so it converts
        // to JSON, whereas `--help`/`--version` are stdout displays that don't.
        assert!(parse_err(&["floo", "doctor", "--json"]).use_stderr());
        assert!(!parse_err(&["floo", "--help"]).use_stderr());
    }

    #[test]
    fn doctor_managed_services_parses_app_and_json_flags() {
        let cli = Cli::try_parse_from([
            "floo",
            "doctor",
            "managed-services",
            "--app",
            "payments",
            "--json",
        ])
        .expect("managed-services doctor command parses");
        assert!(cli.json);
        let Commands::Doctor(DoctorCommands::ManagedServices { app }) = cli.command else {
            panic!("expected Doctor::ManagedServices");
        };
        assert_eq!(app.as_deref(), Some("payments"));
    }

    #[test]
    fn storage_commands_require_exact_remove_path_and_bounded_limit() {
        let ls = Cli::try_parse_from([
            "floo", "storage", "ls", "assets/", "--env", "prod", "--limit", "50",
        ])
        .expect("storage ls parses");
        let Commands::Storage(StorageCommands::Ls {
            prefix, env, limit, ..
        }) = ls.command
        else {
            panic!("expected storage ls");
        };
        assert_eq!(prefix.as_deref(), Some("assets/"));
        assert_eq!(env, "prod");
        assert_eq!(limit, 50);
        assert!(Cli::try_parse_from(["floo", "storage", "ls", "--limit", "76"]).is_err());
        assert!(Cli::try_parse_from(["floo", "storage", "rm"]).is_err());
        assert!(Cli::try_parse_from(["floo", "storage", "rm", ""]).is_err());
    }
}
