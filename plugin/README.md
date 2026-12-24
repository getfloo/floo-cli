# floo

Deploy a web app to a dev URL, change a floo-hosted project or inspect a failed deploy. The plugin includes a skill and the hosted floo MCP connector.

## Install in Claude Code

Run each command in Claude Code.

```text
/plugin marketplace add getfloo/floo-cli
/plugin install floo@floo
```

Open `/mcp`, select `floo` and sign in through your browser. Review the account and permissions. The connector requests admin scope within your floo org role. Deploys can use credits.

## Try it

- “List my floo apps and show the latest dev deploy for each. Make no changes.”
- “In an empty project, plan a private request tracker with team sign-in. Ask before creating anything, then deploy only to dev and give me the URL once the latest commit is live.”
- “Find the first error in my latest failed floo deploy. Summarize it without changing anything.”

If no apps appear, check the connected account and org. If sign-in fails, reconnect from `/mcp`. To disconnect, revoke the matching MCP key in [floo settings](https://app.getfloo.com/settings).

## Data and support

The connector sends requests to `https://api.getfloo.com/mcp`. Depending on the operation, Claude can receive app files, deployment details and logs. Changes to a linked GitHub repository go through GitHub. Keep credentials out of prompts and source files.

[Guide](https://getfloo.com/docs/guides/build-in-chat) · [MCP reference](https://getfloo.com/docs/guides/mcp) · [Privacy](https://getfloo.com/legal/privacy) · [Support](mailto:team@getfloo.com)

License: MIT.
