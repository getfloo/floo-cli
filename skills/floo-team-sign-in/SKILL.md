---
name: floo-team-sign-in
description: Configure App sign-in on a floo app and verify access for invited and signed-out visitors.
---

# Restrict access to a floo app

1. Confirm the intended audience and current access rules, including any
   first-login enrollment policy. Preserve existing app-level role checks.
2. Propose `access_mode = "accounts"` in the existing `[app]` section of
   `floo.app.toml`. Review the access change before deploying to dev.
3. Use `X-Floo-User-Email` only on requests through the authenticated floo
   gateway. Never trust a client-supplied identity on a direct route.
4. Verify that a signed-out visitor cannot read protected content and that
   an existing invited member can sign in. Check an unauthorized role too.
   Obtain approval before inviting people or changing prod access.

[App sign-in and identity headers](https://getfloo.com/docs/guides/app-auth)
