---
name: deploy-to-floo
description: Plan or deploy a web app or API to floo from a Git checkout and verify the URL for the requested commit.
---

# Deploy a commit to floo

1. Confirm the org, app, branch and intended commit. Review the working
   tree. Keep uncommitted changes and credentials out of the deploy.
   If no `floo.app.toml`, `floo.service.toml` or `floo.toml` exists,
   run `floo init my-app --preflight --json` with the proposed app name.
   Show the files and service. Stop for approval before writing or
   committing anything.
   On `CONFIG_EXISTS`, keep the config and locate the app root.
2. From the folder with `floo.app.toml`, run `floo deploy --preflight --json`.
   Stop on a nonzero exit or `success: false`. Even with a valid config,
   require `data.deploy_plan.ok: true`. If blocked, report
   `data.deploy_plan.code`. A missing plan also stops the deploy.
3. Check the source, access mode and environment. For dev, stop if the
   plan targets a preview. Confirm the push and [usage](https://getfloo.com/pricing)
   before running `floo deploy --json`. Keep prod releases separate.
4. For dev, run `floo status --json` in the same checkout. Require
   `data.live: true` and compare `data.serving.commit_sha` to the intended
   commit. If they differ, report both revisions. On failure, summarize
   the first error without credentials.
5. Verify a known read-only route on the matching revision. Check its
   status and expected content. If sign-in is required, ask the user to
   verify the private workflow. Report what remains unverified.

[Quickstart](https://getfloo.com/docs/introduction) · [Deploy reference](https://getfloo.com/docs/cli/deploy)
