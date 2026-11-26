import asyncio
import json
import os
import subprocess
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import AsyncMock, Mock, patch

from agents.sandbox import Manifest, SandboxRunConfig
from agents.sandbox.entries import Dir, LocalFile
from agents.sandbox.errors import WorkspaceStartError
from agents.sandbox.session import BaseSandboxClientOptions
from agents.sandbox.snapshot import LocalSnapshotSpec
from floo_sandbox import exception as floo_errors
from pydantic import ValidationError

from openai_agents_floo import FlooSandboxClient, FlooSandboxOptions


class ProviderTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.tmp = TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.enterContext(
            patch("openai_agents_floo.provider.given", return_value=object())
        )
        self.client = FlooSandboxClient("tests", snapshot_dir=self.root)
        lookup = self.enterContext(patch("openai_agents_floo.provider.App.lookup"))
        lookup.aio = AsyncMock()
        self.lookup = lookup.aio
        self.handle = Mock(object_id="sb-test")
        self.handle.terminate.aio = AsyncMock()
        create = self.enterContext(patch("openai_agents_floo.provider.Sandbox.create"))
        create.aio = AsyncMock(return_value=self.handle)
        self.create = create.aio

    def test_options(self):
        config = SandboxRunConfig(client=self.client, options={"lifetime_seconds": 45})
        self.assertEqual(config.options, FlooSandboxOptions(lifetime_seconds=45))
        for payload in (
            {"exposed_ports": [80]},
            {"lifetime_seconds": 0},
            {"lifetime_seconds": True},
        ):
            with self.subTest(payload=payload), self.assertRaises(ValidationError):
                BaseSandboxClientOptions.parse({"type": "floo", **payload})

    async def test_state_in_new_interpreter(self):
        session = await self.client.create(
            snapshot=LocalSnapshotSpec(base_path=self.root)
        )
        payload = self.client.serialize_session_state(session.state)
        script = """
import json,sys
from pathlib import Path
from openai_agents_floo import FlooSandboxClient, FlooSandboxOptions, FlooSandboxState
from agents.sandbox.session import BaseSandboxClientOptions, SandboxSessionState
p=json.load(sys.stdin)
client=FlooSandboxClient("tests",snapshot_dir=Path(p["snapshot"]["base_path"]))
assert isinstance(BaseSandboxClientOptions.parse(p["options"]), FlooSandboxOptions)
assert isinstance(SandboxSessionState.parse(p), FlooSandboxState)
assert client.serialize_session_state(client.deserialize_session_state(p)) == p
"""
        subprocess.run(
            [sys.executable, "-I", "-c", script],
            input=json.dumps(payload),
            text=True,
            env={**os.environ, "FLOO_API_KEY": "offline-test-key"},
            check=True,
            cwd=self.tmp.name,
        )
        await self.client.delete(session)

    async def test_malformed_state(self):
        session = await self.client.create(
            snapshot=LocalSnapshotSpec(base_path=self.root)
        )
        p = self.client.serialize_session_state(session.state)
        for delta in (
            {"type": "docker"},
            {"type": None},
            {"app_name": "other"},
            {"exposed_ports": [80]},
            {"snapshot": {**p["snapshot"], "base_path": "/"}},
            {"snapshot": {**p["snapshot"], "id": "other"}},
            {"options": {"type": "floo", "image": "other"}},
        ):
            with self.subTest(delta=delta), self.assertRaises((ValueError, TypeError)):
                self.client.deserialize_session_state({**p, **delta})

    async def test_unsupported_inputs_before_allocation(self):
        for manifest in (
            Manifest(root="/"),
            Manifest(users=[{"name": "reader"}]),
            Manifest(environment={"value": {"TEST": "value"}}),
            Manifest(
                entries={"d": Dir(children={"local": LocalFile(src=Path("host-file"))})}
            ),
        ):
            with self.assertRaises(ValueError):
                await self.client.create(manifest=manifest)
        with self.assertRaises(TypeError):
            await self.client.create(options={"image": "unsupported"})
        self.lookup.assert_not_awaited()
        self.create.assert_not_awaited()

    async def test_start_failure_and_repeated_cleanup(self):
        self.handle.filesystem.make_directory.aio = AsyncMock(
            side_effect=floo_errors.AuthError("sensitive-response")
        )
        session = await self.client.create()
        with self.assertRaises(WorkspaceStartError) as result:
            await session.start()
        self.assertNotIn("sensitive-response", str(result.exception))
        self.assertEqual(result.exception.context["provider_error"], "AuthError")
        await session.aclose()
        await self.client.delete(session)
        self.handle.terminate.aio.assert_awaited_once()

    async def test_cancel_allocation(self):
        entered, release = asyncio.Event(), asyncio.Event()

        async def allocate(**kwargs):
            entered.set()
            await release.wait()
            return self.handle

        self.create.side_effect = allocate
        task = asyncio.create_task(self.client.create())
        await entered.wait()
        task.cancel()
        release.set()
        with self.assertRaises(asyncio.CancelledError):
            await task
        self.handle.terminate.aio.assert_awaited_once()

    async def test_resume_does_not_replace_on_transport_failure(self):
        state = (await self.client.create()).state
        with patch("openai_agents_floo.provider.Sandbox.from_name") as lookup:
            lookup.aio = AsyncMock(
                side_effect=floo_errors.ConnectionError("sensitive-response")
            )
            with self.assertRaises(WorkspaceStartError):
                await self.client.resume(state)
        self.create.assert_awaited_once()

    async def test_missing_without_snapshot(self):
        state = (await self.client.create()).state
        with patch("openai_agents_floo.provider.Sandbox.from_name") as lookup:
            lookup.aio = AsyncMock(side_effect=floo_errors.NotFoundError())
            with self.assertRaisesRegex(
                WorkspaceStartError, "without a restorable snapshot"
            ):
                await self.client.resume(state)
        self.create.assert_awaited_once()


if __name__ == "__main__":
    unittest.main()
