---
name: floo-postgres
description: Connect a floo app to Postgres, check a migration locally and verify a typed query. Includes a Drizzle example for TypeScript projects.
---

# Connect a floo app to Postgres

1. Inspect `floo.app.toml`, the app’s database driver, schema and migration
   history. Keep its ORM and reuse an existing database. Confirm the app,
   environment and [usage](https://getfloo.com/pricing) before provisioning.
2. For a new default database, propose the block below only if the name
   `default` is free. Preserve existing services. Use the injected
   `DATABASE_URL` for the default service or `DATABASE_URL_<NAME>` for a
   named service. Keep TLS enabled. Never print connection strings or the environment.

   ```toml
   [managed.default]
   type = "postgres"
   ```

3. Review generated SQL before running it. With permission, use a disposable
   local database and synthetic rows. Run the migration tool twice, verify
   the second run applies no new changes and read back a typed insert. For Drizzle, follow the
   [local migration example](https://getfloo.com/docs/guides/postgres-for-agents#test-a-drizzle-migration-locally).
   Stop on a permissions error or schema mismatch. Report the failing step
   without changing grants or resetting the database.
4. Check the service’s `migrate_command`. Floo supplies a direct
   `DATABASE_URL` during migration. The [runtime connection](https://getfloo.com/docs/guides/hybrid-postgres#the-pooler)
   can be pooled. Run `floo deploy --preflight --json` and require a successful
   exit, `success: true` and `data.deploy_plan.ok: true` before proposing a deploy.
5. Get separate approval for schema changes, imports, a dev deploy and a
   prod release. After an approved dev deploy, `SELECT 1` checks connectivity
   only. Verify the expected schema and a known read through the dev app.
   Report which checks passed locally and which passed on dev.
