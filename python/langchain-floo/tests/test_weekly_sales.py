"""Exercise the example without credentials or a network connection."""

import io
import json
import os
import runpy
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock, patch

from langchain_core.messages import ToolMessage


EXAMPLE = Path(__file__).parents[1] / "examples" / "weekly-sales" / "deploy.py"


class TestWeeklySales(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.sha = "b" * 40
        self.answers = {
            "plan_deploy": {"ok": True, "decision": "create_hosted", "message": "ok"},
            "create_app": {"id": "sample", "envs": [{"name": "dev", "url": "https://dev.invalid"}]},
            "list_files": {"commit_sha": "a" * 40},
            "write_files": {"commit_sha": self.sha},
            "get_app_status": {"live": True, "serving": {"commit_sha": self.sha}},
        }
        self.calls = {}
        self.output = io.StringIO()

    async def run_example(self, rejected=None):
        async def invoke(call):
            name = call["name"]
            self.calls[name] = call["args"]
            return ToolMessage(
                content=[{"type": "text", "text": json.dumps(self.answers[name])}],
                status="error" if name == rejected else "success",
                tool_call_id=call["id"],
            )

        tools = [SimpleNamespace(name=name, ainvoke=invoke) for name in self.answers]
        with (
            patch.dict(os.environ, {"FLOO_ORG_ID": "org"}, clear=True),
            patch("langchain_floo.load_floo_tools", AsyncMock(return_value=tools)),
            redirect_stdout(self.output),
        ):
            await runpy.run_path(str(EXAMPLE))["deploy"]("sales-sample")

    async def test_starts_from_a_template_and_checks_the_written_commit(self):
        await self.run_example()
        self.assertEqual(self.calls["create_app"]["body"]["source"],
                         {"kind": "floo", "template": "starter"})
        self.assertEqual(self.calls["write_files"]["body"]["base_sha"], "a" * 40)
        self.assertEqual(self.calls["get_app_status"]["commit"], self.sha)
        self.assertIn("https://dev.invalid", self.output.getvalue())

    async def test_refused_plan_stops_before_creation(self):
        self.answers["plan_deploy"]["ok"] = False
        with self.assertRaises(SystemExit):
            await self.run_example()
        self.assertEqual(list(self.calls), ["plan_deploy"])

    async def test_rejected_tool_stops_before_file_access(self):
        with self.assertRaisesRegex(SystemExit, "create_app failed"):
            await self.run_example(rejected="create_app")
        self.assertNotIn("list_files", self.calls)

    async def test_other_serving_commit_never_prints_a_success_url(self):
        self.answers["get_app_status"]["serving"]["commit_sha"] = "c" * 40
        with self.assertRaisesRegex(SystemExit, "Serving commit"):
            await self.run_example()
        self.assertNotIn("https://dev.invalid", self.output.getvalue())
