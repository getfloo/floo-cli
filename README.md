# `floo` CLI

[Deploy a Git checkout](https://getfloo.com/docs/introduction), check which commit is serving and inspect a failed deploy.

## Install

On macOS or Linux, install the signed binary and check the installed version.

```bash
curl -fsSL https://getfloo.com/install.sh | bash
FLOO_NO_UPDATE_CHECK=1 floo --version
```

Or download the binary for your platform from [Releases](https://github.com/getfloo/floo-cli/releases).
If `npx getfloo` reports no executable, use the installer above. The
[`skills` command](#agent-skills) installs instructions separately.

### Installer options

Choose a [release](https://github.com/getfloo/floo-cli/releases/tag/v2026.12.23)
with a binary, `.sha256` and `.sig` for your platform. To keep a build pinned,
set `FLOO_NO_UPDATE_CHECK=1` for every CLI invocation in that job.

```bash
# Install a specific release tag
curl -fsSL https://getfloo.com/install.sh | FLOO_INSTALL_VERSION=v2026.12.23 bash

# Install to a custom directory
curl -fsSL https://getfloo.com/install.sh | FLOO_INSTALL_DIR="$HOME/.local/bin" bash
```

### Supported platforms

| Platform | Architecture | Binary |
|----------|-------------|--------|
| macOS | Intel (x86_64) | `floo-x86_64-apple-darwin` |
| macOS | Apple Silicon (arm64) | `floo-aarch64-apple-darwin` |
| Linux | x86_64 | `floo-x86_64-unknown-linux-musl` |
| Linux | arm64 | `floo-aarch64-unknown-linux-musl` |
| Windows | x86_64 | `floo-x86_64-pc-windows-msvc.exe` |

**Windows:** Download `floo-x86_64-pc-windows-msvc.exe` from [Releases](https://github.com/getfloo/floo-cli/releases) and add it to your PATH.

## Updating

```bash
# Show the installed version without updating it
FLOO_NO_UPDATE_CHECK=1 floo --version

# Update to latest release
floo update

# Update to a specific release tag
floo update --version v2026.12.23
```

Updates retain bundled public CAs and also use native certificate trust.
`SSL_CERT_FILE` selects a PEM CA bundle instead of native store discovery.
If an older CLI cannot update behind your proxy, rerun the curl installer above
with your organization’s trusted CA configured for curl. The installer verifies
both the release checksum and signature.

## Quick start

From the project root, choose the command that matches your checkout.
Both checks work before sign-in and leave your files unchanged.

| Checkout | First command |
|---|---|
| No project config yet | `floo init my-app --preflight --json` previews the files and service. Replace `my-app` with your app name. |
| Existing `floo.app.toml` | `floo deploy --preflight --json` checks the config and reports the first deploy blocker. |

For a new config, review the preview before running `floo init my-app` with your chosen name.
For `CONFIG_EXISTS`, [find the app root](https://getfloo.com/docs/cli/init#behavior)
and keep the existing config. Review and commit only your intended changes.

After a change, run `floo deploy --preflight --json`. Even an exit code of
zero can mean a blocked plan. If the plan reports `NOT_AUTHENTICATED`,
run `floo auth login` and repeat the check. Require `data.deploy_plan.ok` to be
true. Confirm the org, app, branch, access mode and [usage](https://getfloo.com/pricing)
before running `floo deploy`. It pushes the commit and can create an app.
With no remote, `floo deploy` creates a private hosted copy of the repository.

For an existing app, [check the intended dev commit](https://getfloo.com/docs/cli/status)
before pushing again. A non-default branch can target a preview. Check the plan
before assuming the change will reach dev.

[Quickstart](https://getfloo.com/docs/introduction) · [Deploy without GitHub](https://getfloo.com/docs/deploy/without-github)

For the HTTP-only path, read the [agent guide](https://getfloo.com/agents.md).

## Find commands and documentation

```bash
floo commands --json          # command tree
floo <command> --help         # syntax for the installed CLI
floo docs --json              # documentation topics and URLs
floo docs golden-path --json  # quickstart URL
```

`floo docs` returns links to current web documentation. It does not bundle
articles or pin them to your CLI version. Command help is version-matched to
the installed binary.

For agent setup and the JSON output contract, read the
[agent guide](https://getfloo.com/docs/guides/agent-setup).

## Agent skills

List the tasks, then install the one you need in the current project.
These commands require Node.js. They install instructions for your agent.
Install the CLI separately to run floo commands.

```sh
npx skills add getfloo/floo-cli --list
npx skills add getfloo/floo-cli --skill deploy-to-floo
```

Ask the agent to start with a [read-only check](#quick-start).

> Check for `floo.app.toml` or other existing config. Preview setup for a
> new project or show the first blocker for an existing one. Stop before
> writing files, signing in or pushing.

Use [floo-sandbox](skills/floo-sandbox/SKILL.md) for an isolated command
or [floo-postgres](skills/floo-postgres/SKILL.md) to check a database
connection. [All task skills](skills/) · [Pricing](https://getfloo.com/pricing)

## Claude Code plugin

The floo plugin gives Claude Code the floo skill and the floo MCP server
(`https://api.getfloo.com/mcp`, signed in with OAuth) in one install. Run this
in Claude Code:

```
/plugin install floo --marketplace getfloo/floo-cli
```

On Claude Code older than 2.1.275, add the marketplace first:

```
/plugin marketplace add getfloo/floo-cli
/plugin install floo@floo
```

The plugin lives in [`plugin/`](plugin). [Privacy policy](https://getfloo.com/legal/privacy).

## Cursor and Grok Bot plugin

The same plugin works in Cursor and Grok Bot, which install plugins from the
Cursor Marketplace. Install **floo** from the
[Cursor Marketplace](https://cursor.com/marketplace), then connect the `floo`
MCP server and approve the sign-in in your browser. In Grok Bot, open
**Connect apps** in the sidebar.

To try it from a local checkout, copy `plugin/` to
`~/.cursor/plugins/local/floo` and run **Developer: Reload Window**. The
Cursor manifest is [`plugin/.cursor-plugin/plugin.json`](plugin/.cursor-plugin/plugin.json).

## Building from source

Use the current stable [Rust toolchain](https://rustup.rs/), matching CI.

```bash
git clone https://github.com/getfloo/floo-cli.git
cd floo-cli
cargo build --bin floo-local
# Binary at target/debug/floo-local
```

## Local development vs installed CLI

The package builds `floo`, `floo-local`, and `floo-dev`. Use `floo-local` for
local CLI development: it stores credentials in `~/.floo-local/`, separate from
installed `floo` (`~/.floo/`). Both default to the production API. `floo-dev`
uses the dev API and `~/.floo-dev/`.

```bash
cd floo-cli
cargo build --bin floo-local
./target/debug/floo-local --help
# Or symlink: ln -sf $(pwd)/target/debug/floo-local /usr/local/bin/floo-local
```

## Contributing

Contributions are welcome. Please:

1. Fork the repository
2. Install the git hooks once (a pre-push gate runs `./scripts/test` on Rust changes):
   ```bash
   ./scripts/install-hooks.sh
   ```
3. Create a feature branch (`git checkout -b feat/my-feature`)
4. Run tests and lint before committing:
   ```bash
   ./scripts/test
   ```
5. Use [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`, etc.)
6. Open a pull request

The pre-push hook blocks a push whose Rust changes fail `./scripts/test`; bypass an individual push with `git push --no-verify` when you're deferring to CI.

## Documentation

- Run `floo docs` for the web documentation index (`floo docs --json` for agents).
- [Getting Started](https://getfloo.com/docs/introduction)
- [CLI Reference](https://getfloo.com/docs/cli/overview)
- [Configuration Reference](https://getfloo.com/docs/reference/config-spec)

### Guides

- [Host an internal tool or admin dashboard built with AI](https://getfloo.com/docs/deploy/internal-tool)
- [Deploy a customer-facing app built with AI](https://getfloo.com/docs/deploy/customer-app)
- [Deploy an app without a GitHub repository](https://getfloo.com/docs/deploy/without-github)
- [Build an app from Claude or ChatGPT](https://getfloo.com/docs/guides/build-in-chat)
- [A safe backend for an app built with AI](https://getfloo.com/docs/guides/backend)
- [App sign-in](https://getfloo.com/docs/guides/app-auth)
- [Move from Vercel to floo](https://getfloo.com/docs/migrate/from-vercel)
- [Move from Heroku to floo](https://getfloo.com/docs/migrate/from-heroku)
- [Leave floo anytime](https://getfloo.com/docs/migrate/leave-floo)

### From the blog

- [The best platforms to host an internal tool built with Claude Code](https://getfloo.com/blog/best-platform-to-host-internal-tools-built-with-ai)
- [How to build and deploy an internal tool with AI, step by step](https://getfloo.com/blog/how-to-build-and-deploy-an-internal-tool-with-ai)
- [Where should I host an app I built with Claude Code?](https://getfloo.com/blog/where-to-host-an-app-built-with-claude-code)
- [How to add a backend to an app your agent built](https://getfloo.com/blog/how-to-add-a-backend-to-an-app-your-agent-built)
- [Your app is a container: take it anywhere](https://getfloo.com/blog/your-app-is-a-container-take-it-anywhere)

## License

MIT. See [LICENSE](LICENSE) for details.
