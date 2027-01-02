# FlooSandbox for LangChain Deep Agents

Use one Floo Agent Computer per coding task. The agent can edit small files with the VM off and run tests against those same files. If the next call lands on another worker, reconnect to the same workspace by ID.

Install [the Python backend](https://pypi.org/project/langchain-floo-sandbox/0.0.2/) with Python 3.11 or newer:

```sh
python -m pip install langchain-floo-sandbox==0.0.2
python -m pip check
```

[Check a report locally without a key](https://getfloo.com/docs/guides/langchain-floo-sandbox#check-the-adapter-without-a-floo-api-key) or try the hosted example below. If you're upgrading from 0.0.1, [check the SDK version](https://getfloo.com/docs/guides/troubleshooting#why-does-the-sandbox-sdk-say-it-is-too-old).

## How do I keep the workspace between calls?

Set `FLOO_API_KEY` and set `FLOO_APP_NAME` to an existing app. For a personal key, set `FLOO_ORG_ID` too. This example uses one billable Agent Computer for up to five minutes. It makes no model calls.

```python
import os

import floo_sandbox as floo
from langchain_floo_sandbox import FlooSandbox

app = floo.App.lookup(os.environ["FLOO_APP_NAME"])
sandbox = floo.Sandbox.create(app=app, timeout=300, block_network=True)
try:
    first = FlooSandbox(sandbox=sandbox)
    (upload,) = first.upload_files([("/work/input.txt", b"hello from Floo\n")])
    if upload.error:
        raise RuntimeError(upload.error)

    # A second worker needs only the authorized workspace ID and its own credentials.
    saved_id = first.id
    same = floo.Sandbox.from_id(saved_id)
    if same.poll() is not None:
        raise RuntimeError("Workspace ended")
    second = FlooSandbox(sandbox=same)
    result = second.execute("tr a-z A-Z < /work/input.txt", timeout=30)
    if result.exit_code != 0 or result.output.strip() != "HELLO FROM FLOO":
        raise RuntimeError(result.output)
    print(result.output.strip())
finally:
    sandbox.terminate(wait=True)
```

Pass the active backend to `create_deep_agent(model=model, backend=second)` before cleanup. Use `upload_files` for small edits. The built-in `write` tool uses a shell command to prepare the parent directory, which can start the VM.

For separate requests, save the ID against the authenticated owner and task in your app. Check access before looking it up. Keep conversation checkpoints separately. Terminate the Agent Computer when the task ends, not after each turn. [Save any files you need](https://getfloo.com/docs/guides/sandbox-files) before termination or expiry.

## Analyze a CSV in one workspace

In a run of [LangChain’s sales analysis example](https://github.com/langchain-ai/docs/blob/e6d5a65d465d976551e20d41309540810e2736a3/src/oss/deepagents/data-analysis.mdx), the agent read the five rows in `sales.csv`, revised its plan, and wrote `analysis.py` before starting a project VM. Calling `backend.execute("cd /project && python3 analysis.py")` attached a micro-VM to that same workspace. The agent then read `results.json` and wrote its report. The script found 33 units sold and 840 in revenue.

For the file steps, the agent used tools backed by `backend.download_files()` and `backend.upload_files()`. These methods handle small workspace files directly. Deep Agents’ built-in file tools can invoke shell commands, which attach a VM.

## Run the tests

From this directory, run:

```sh
uv sync --locked --group test
uv run --locked --group test pytest --disable-socket tests/unit_tests
uv run --locked --group test pytest --timeout 120 tests/integration_tests
```

The integration tests use your Floo credentials and create two short-lived sandboxes. Seven assertions in `langchain-tests==1.2.0` have strict expected failures. Deep Agents returns absolute file paths, excludes directories from glob results, and replaces existing files on write. The lifecycle test checks all three behaviors.
