---
name: host-internal-tool
description: Prepare a private internal dashboard or request tracker on floo and test a complete team workflow in dev.
---

# Host an internal tool on floo

Pick one action and define who may perform it. For a request tracker, use
sample data to check that a member can file a request, a reviewer can
resolve it and a visitor cannot read it.

Check the existing app before adding infrastructure. For a private app,
review `access_mode = "accounts"` under `[app]` and enforce the reviewer
permission on the server. Add Postgres only if the tool needs durable state.

Run `floo deploy --preflight --json` from the configured checkout. Confirm the
target, [usage](https://getfloo.com/pricing) and permissions before deployment.
After an approved dev deploy, verify the workflow and reload to check
persistence. Keep invitations and prod changes separate.

[Internal tool example](https://getfloo.com/docs/deploy/internal-tool) · [App sign-in](https://getfloo.com/docs/guides/app-auth)
