---
name: floo-postgres
description: Attach managed Postgres to a floo app, use its injected DATABASE_URL and check the dev database connection without exposing credentials.
---

# Connect a floo app to Postgres

Inspect the app's existing database settings and migration history. Reuse a
configured database when possible. Confirm the target environment and
[usage](https://getfloo.com/pricing) before provisioning anything.

For a new database, propose this addition to `floo.app.toml` if the name
`default` is free. Preserve any existing managed sections.

```toml
[managed.default]
type = "postgres"
```

Use the app's existing database driver and read `DATABASE_URL` from the
runtime environment. Keep TLS enabled. Never print the URL or dump the
environment. Check the planned change with `floo deploy --preflight --json`.

After an approved dev deploy, run `SELECT 1` through the app's dev connection.
Expect one row containing `1`. This checks connectivity only. Get separate
approval for schema changes, data imports or a prod release.

[Postgres](https://getfloo.com/docs/guides/postgres) · [Managed service lifecycle](https://getfloo.com/docs/guides/managed-services)
