"""Run from an installed wheel with FLOO_API_KEY and FLOO_AGENTS_TEST_APP set."""

import asyncio
import io
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory

from agents.sandbox import Manifest
from agents.sandbox.entries import File
from agents.sandbox.errors import (
    ExecTimeoutError,
    InvalidManifestPathError,
    WorkspaceReadNotFoundError,
)
from agents.sandbox.snapshot import LocalSnapshotSpec
from floo_sandbox import Sandbox
from floo_sandbox.exception import NotFoundError

from openai_agents_floo import FlooSandboxClient


async def assert_terminated(sandbox_id):
    try:
        handle = await Sandbox.from_id.aio(sandbox_id)
        code = await handle.poll.aio()
        assert code is not None, sandbox_id
    except NotFoundError:
        code = "not_found"
    print(f"cleanup {sandbox_id} = {code}", flush=True)


async def main():
    app = os.environ["FLOO_AGENTS_TEST_APP"]
    with TemporaryDirectory() as tmp:
        client = FlooSandboxClient(app, snapshot_dir=Path(tmp))
        first = await client.create(
            snapshot=LocalSnapshotSpec(base_path=Path(tmp)),
            manifest=Manifest(
                entries={"scratch": File(content=b"initial", ephemeral=True)}
            ),
        )
        first_id = first.state.sandbox_id
        print(f"created {first_id}", flush=True)
        try:
            await first.start()
            await first.write(Path("input.txt"), io.BytesIO(b"floo sandbox\n"))
            r = await first.exec(
                "tr a-z A-Z < input.txt > result.txt && cat result.txt && printf diagnostic >&2"
            )
            assert (r.stdout, r.stderr, r.exit_code) == (
                b"FLOO SANDBOX\n",
                b"diagnostic",
                0,
            ), (r.stdout, r.stderr, r.exit_code)
            print("exec stdout=FLOO SANDBOX stderr=diagnostic exit=0", flush=True)
            assert (await first.exec("exit 17")).exit_code == 17
            try:
                await first.exec("sleep 5", timeout=0.5)
            except ExecTimeoutError:
                pass
            else:
                raise AssertionError("command did not time out")
            assert await first.read_bounded(Path("result.txt"), max_bytes=4) == b"FLOO"
            try:
                await first.read_bounded(Path("missing"), max_bytes=4)
            except WorkspaceReadNotFoundError:
                pass
            else:
                raise AssertionError("missing file was accepted")
            try:
                await first.read(Path("/etc/os-release"))
            except InvalidManifestPathError:
                pass
            else:
                raise AssertionError("SDK read accepted a path outside /workspace")
            print(
                "nonzero exit=17, timeout, bounded read, missing file and workspace scope verified",
                flush=True,
            )
            network = await first.exec(
                "python",
                "-c",
                """import socket
try:
    socket.create_connection(('1.1.1.1', 443), timeout=2).close()
except OSError:
    print('blocked')
""",
                shell=False,
            )
            assert network.ok() and network.stdout == b"blocked\n", network.stderr
            separate = await client.create()
            try:
                await separate.start()
                assert (await separate.exec("test ! -e result.txt")).ok()
                assert (await first.exec("test -f result.txt")).ok()
            finally:
                await client.delete(separate)
            await assert_terminated(separate.state.sandbox_id)
            print(
                "separate workspace and blocked guest TCP connection verified",
                flush=True,
            )
            saved = json.dumps(client.serialize_session_state(first.state))
            worker = FlooSandboxClient(app, snapshot_dir=Path(tmp))
            resumed = await worker.resume(
                worker.deserialize_session_state(json.loads(saved))
            )
            try:
                await resumed.start()
                assert resumed.state.sandbox_id == first_id
                assert (await resumed.read(Path("result.txt"))).read() == r.stdout
                print(
                    f"reattached {first_id}, read result.txt = FLOO SANDBOX", flush=True
                )
                await resumed.write(Path("scratch"), io.BytesIO(b"temporary change"))
                assert (await resumed.exec("chmod 750 result.txt")).ok()
                await resumed.aclose()
                saved = json.dumps(worker.serialize_session_state(resumed.state))
            finally:
                await worker.delete(resumed)
        finally:
            await client.delete(first)
        await assert_terminated(first_id)
        restored = await worker.resume(
            worker.deserialize_session_state(json.loads(saved))
        )
        try:
            await restored.start()
            assert restored.state.sandbox_id != first_id
            assert (await restored.read(Path("scratch"))).read() == b"initial"
            assert (
                await restored.exec("stat -c %a result.txt")
            ).stdout.strip() == b"750"
            assert (await restored.read(Path("result.txt"))).read() == b"FLOO SANDBOX\n"
            print(
                f"snapshot restored {restored.state.sandbox_id}, read result.txt = FLOO SANDBOX",
                flush=True,
            )
        finally:
            try:
                await restored.aclose()
            finally:
                await worker.delete(restored)
        await assert_terminated(restored.state.sandbox_id)


if __name__ == "__main__":
    asyncio.run(main())
