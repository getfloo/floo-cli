---
name: deploy-to-floo
description: Plan or deploy a web app or API to floo from a Git checkout and verify the URL for the requested commit.
---

# Deploy a commit to floo

1. Confirm the target org and app. Inspect the branch, commit and working tree.
   Uncommitted changes stay local. Exclude credentials from the commit.
2. In the directory with `floo.app.toml`, run `floo deploy --preflight --json`.
   Report the first blocker and stop if the plan targets the wrong app,
   repository or environment. The default branch targets dev. Other branches
   target previews.
3. Explain what will be pushed, including whether floo will host a copy.
   Confirm permission to push and incur [usage](https://getfloo.com/pricing)
   before running `floo deploy`. Keep prod releases separate.
4. Check that the live revision matches the requested commit. Return its URL
   and a safe check, such as opening the app and verifying the expected page.
   If a deploy fails, report the failing step and a redacted error.

[Quickstart](https://getfloo.com/docs/introduction) · [Deploy reference](https://getfloo.com/docs/cli/deploy)
