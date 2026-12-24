---
name: migrate-to-floo
description: Plan a migration from Vercel or Heroku to floo and test a parallel dev deployment before cutover.
---

# Plan a migration to floo

Inventory the build, start command, routes, persistent data, cron jobs and
environment variable names. Keep values private. Flag platform-specific
features that need replacements before changing files.

Map the runtime to a Dockerfile and services in `floo.app.toml`. Keep the
original app serving traffic. Disable outbound jobs and use synthetic data
in the proposed dev environment.

Review the diff, `floo deploy --preflight --json` and
[pricing](https://getfloo.com/pricing). With approval, deploy to dev and
compare representative requests against the existing app. Record a rollback
plan. Require explicit approval for copying real data, changing DNS or
retiring resources.

[From Vercel](https://getfloo.com/docs/migrate/from-vercel) · [From Heroku](https://getfloo.com/docs/migrate/from-heroku)
