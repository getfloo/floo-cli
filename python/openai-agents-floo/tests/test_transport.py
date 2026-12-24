"""Exercise the installed sandbox SDK through its HTTP boundary."""
import os
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from floo_sandbox import carrier, wire

from openai_agents_floo import FlooSandboxClient


class TransportTests(unittest.IsolatedAsyncioTestCase):
    async def test_session_uses_supported_wire(self):
        with (
            TemporaryDirectory() as root,
            patch.dict(os.environ, {"FLOO_API_KEY": "fixture", "FLOO_API_URL": "http://127.0.0.1:1"}, clear=True),
            patch.object(carrier.Kept, "answer") as request,
        ):
            response = request.return_value.__enter__.return_value
            response.status = 200
            answers = {
                "app": carrier.packed({"app_id": "app-test"}),
                "create": carrier.packed({"sandbox_id": "sb-test"}),
                "session": carrier.packed({}),
                "terminate": carrier.packed({"exit_code": 0}),
                "direct": carrier.packed({}),
            }
            response.read.side_effect = lambda: answers[request.call_args.args[0].rsplit("/", 1)[-1]]
            client = FlooSandboxClient("tests", snapshot_dir=Path(root))
            session = await client.create()
            try:
                self.assertEqual(session.state.sandbox_id, "sb-test")
            finally:
                await client.delete(session)

        self.assertEqual(
            [call.args[0].split("/")[-1] for call in request.call_args_list],
            ["app", "create", "session", "direct", "terminate"],
        )
        self.assertEqual(wire.WIRE_HEADER.lower(), "floo-sandbox-wire")
        for call in request.call_args_list:
            version = call.args[2][wire.WIRE_HEADER]
            wire.served(version)
            self.assertGreaterEqual(int(version), 2)
