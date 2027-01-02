# floo

Run tests in an isolated sandbox. Return to the same [Agent Computer](https://getfloo.com/docs/guides/coding-agent-sandbox-setup) to inspect files, apply a patch or collect results. The plugin includes a skill and the hosted floo MCP connector.

## Install in Claude Code

Run each command in Claude Code.

```text
/plugin marketplace add getfloo/floo-cli
/plugin install floo@floo
```

Open `/mcp`, select `floo` and sign in through your browser. Review the account and permissions. The connector requests admin scope within your floo org role. Sandbox runs and deploys can use credits.

## Test a fix in an isolated sandbox

> Plan a run of this failing Python test in a new floo sandbox on my existing dev app. Block network access and limit the sandbox to two minutes. Show me the files and command before you start. After approval, run the test, apply my patch, rerun the same test and show both exit codes. Delete only that sandbox when done. Do not deploy.

Check the [sandbox tools](https://getfloo.com/docs/guides/mcp#which-mcp-tools-can-edit-files-and-run-sandbox-tests) in your client. For an example with no model calls, [replay five Python fixes](https://github.com/getfloo/sandbox-agent-examples/tree/774b638834872595347031077d3af8388bc6687e/benchmarks/repair-replay) and compare a sleeping test VM with one kept running.

## Return to a workspace or shut it down

- “List the Agent Computers for my selected app. Show their IDs, states and sizes. Don’t start or stop anything.”
- “In the workspace I selected, show the files under /work and read the test report. Don’t change files or deploy.”
- “Save my patch, then confirm the workspace ID with me before terminating it. Check that it no longer appears in the list.”

[Sleep](https://getfloo.com/docs/guides/sandbox-lifetime#choose-what-happens-when-idle) keeps files until the workspace ends. Expiry and termination delete them. Reading a file can wake the VM.

## Deploy or check an app

- “List my floo apps and show the latest dev deploy for each. Make no changes.”
- “Plan a private request tracker with sign-in and Postgres. Ask before creating anything. Deploy only to dev.”
- “Find the first error in my latest failed floo deploy. Summarize it without changing anything.”

If no apps appear, check the connected account and org. If sign-in fails, reconnect from `/mcp`. To disconnect, revoke the matching MCP key in [floo settings](https://app.getfloo.com/settings).

## Data and support

The connector sends requests to `https://api.getfloo.com/mcp`. Depending on the operation, Claude can receive app files, sandbox inputs, command output, deployment details and logs. Changes to a linked GitHub repository go through GitHub. Keep credentials out of prompts and source files.

[Guide](https://getfloo.com/docs/guides/build-in-chat) · [MCP reference](https://getfloo.com/docs/guides/mcp) · [Privacy](https://getfloo.com/legal/privacy) · [Support](mailto:team@getfloo.com)

License: MIT.
