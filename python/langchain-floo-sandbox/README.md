# floo sandbox backend for Deep Agents

`FlooSandbox` runs a Deep Agents agent's shell commands and file operations in an existing floo sandbox. Install from this directory with Python 3.11 or later. Version 0.0.2 requires `floo-sandbox>=0.5.5,<0.6`. The older 0.0.1 release caps the SDK below 0.3 and can fail before the first command.

```sh
python -m pip install .
python -m pip check
```

Set `FLOO_API_KEY`. For a personal key, also set `FLOO_ORG_ID` to the org that owns the sandbox.

```python
import floo_sandbox as floo
from langchain_floo_sandbox import FlooSandbox

app = floo.App.lookup("deepagents", create_if_missing=True)
sandbox = floo.Sandbox.create(app=app, image=floo.Image.debian_slim(), timeout=300)
try:
    backend = FlooSandbox(sandbox=sandbox)
    # Pass backend to create_deep_agent(..., backend=backend).
    result = backend.write("/app/input.txt", "hello from floo\n")
    assert result.error is None, result.error
    command = backend.execute("tr a-z A-Z < /app/input.txt > /app/output.txt")
    assert command.exit_code == 0, command.output
    output, = backend.download_files(["/app/output.txt"])
    assert output.content == b"HELLO FROM FLOO\n"
finally:
    sandbox.terminate(wait=True)
```

Pass the backend to `create_deep_agent(model=model, backend=backend)` while the sandbox is open. The caller chooses the model and closes the sandbox.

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

The integration tests use your floo credentials and create two short-lived sandboxes. Seven assertions in `langchain-tests==1.2.0` have strict expected failures. Deep Agents returns absolute file paths, excludes directories from glob results, and replaces existing files on write. The lifecycle test checks all three behaviors.
