---
name: floo-scheduled-jobs
description: Configure a UTC cron schedule for an existing floo service and verify the job in dev.
---

# Schedule a floo job

Confirm the timezone, service, command and side effects. Make retries safe
by recording a unique run key before writing results. Test with sample data
and disable real notifications in dev.

For 09:00 UTC daily, adapt this example to an existing service and a script
present in its image. Check for another scheduler running the same job.

```toml
[cron.daily-report]
schedule = "0 9 * * *"
command = "python scripts/daily_report.py"
service = "web"
```

Add the section to `floo.app.toml` only after agreeing on the schedule.
A dev deploy activates dev jobs. Prod runs independently. After approval
and deploy, check `floo cron list --app "$APP"` with the app name in `APP`.
Verify the next scheduled run's result before requesting a prod release.

[Cron jobs](https://getfloo.com/docs/guides/cron-jobs) · [Pricing](https://getfloo.com/pricing)
