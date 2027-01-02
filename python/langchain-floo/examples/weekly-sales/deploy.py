"""Deploy the sample dashboard with the same tools available to a LangChain agent."""
import argparse
import asyncio
import json
import os
from pathlib import Path
from uuid import uuid4

from langchain_floo import load_floo_tools


async def deploy(app_name):
    org = os.environ["FLOO_ORG_ID"]
    names = ["plan_deploy", "create_app", "list_files", "write_files", "get_app_status"]
    tools = {tool.name: tool for tool in await load_floo_tools(tool_names=names)}

    async def call(name, **arguments):
        result = await tools[name].ainvoke({
            "type": "tool_call", "name": name, "id": str(uuid4()),
            "args": {"org_id": org, **arguments},
        })
        if result.status != "success":
            raise SystemExit(f"{name} failed. Check the dashboard for {app_name} before retrying.")
        return json.loads(result.content[0]["text"])

    plan = await call("plan_deploy", body={"app": app_name, "source": "floo", "access_mode": "public"})
    if not plan.get("ok") or plan.get("decision") != "create_hosted":
        raise SystemExit(f"Stopped before creating an app. {plan['message']}")

    app = await call("create_app", body={"name": app_name, "access_mode": "public",
                                         "source": {"kind": "floo", "template": "starter"}})
    app_id = app["id"]
    print(f"Created {app_name} ({app_id})", flush=True)
    tree = await call("list_files", app_id=app_id)
    files = []
    directory = Path(__file__).parent / "app"
    for filename in ("Dockerfile", "floo.app.toml", "report.html", "report.py", "requirements.txt", "sales.csv"):
        path = directory / filename
        content = path.read_text(encoding="utf-8")
        if path.name == "floo.app.toml":
            content = content.replace('name = "langchain-sales-report"', f'name = "{app_name}"')
        files.append({"path": path.name, "content": content})
    commit = await call("write_files", app_id=app_id, body={
        "files": files, "message": "Deploy weekly sales dashboard", "base_sha": tree["commit_sha"],
    })
    sha = commit["commit_sha"]
    print(f"Waiting for {sha} on dev", flush=True)
    for _ in range(120):
        status = await call("get_app_status", app_id=app_id, commit=sha)
        if status["live"]:
            serving = (status.get("serving") or {}).get("commit_sha")
            if serving != sha:
                raise SystemExit(f"Expected {sha} on dev. Serving commit: {serving or 'unknown'}.")
            print(next(e["url"] for e in app["envs"] if e["name"] == "dev"))
            return
        if (status.get("deploy") or {}).get("status") in {"failed", "cancelled", "canceled"}:
            raise SystemExit(f"{status['summary']} {status.get('next_step') or ''}")
        await asyncio.sleep(5)
    raise SystemExit(f"Deploy still pending. Inspect {app_name} in the floo dashboard.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", help="An unused floo app name")
    asyncio.run(deploy(parser.parse_args().app))
