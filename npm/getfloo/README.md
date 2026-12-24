# Floo npm launcher

This directory contains the [Floo](https://getfloo.com) npm launcher.
For the signed CLI, use the [install guide](https://getfloo.com/docs/guides/install).
The [getfloo 0.0.1 package](https://registry.npmjs.org/getfloo/0.0.1)
has no executable. Use the installed CLI to preview a new project:

```bash
floo init my-app --preflight --json
```

For an existing `floo.app.toml`, run `floo deploy --preflight --json`.

## How the launcher works

The launcher in this directory defines the `getfloo` and `floo` commands.
The first run downloads the signed Floo binary for your machine from the
[floo-cli releases](https://github.com/getfloo/floo-cli/releases), checks its
SHA-256 checksum and RSA signature, and keeps it at `~/.floo/bin/floo`. Later
runs start that binary directly. `floo update` moves it to the newest release.

Docs: https://getfloo.com/docs. Agents start at https://getfloo.com/agents.md.
