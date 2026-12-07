"""Exercise runner-managed and application-managed floo sessions without a model key."""

import asyncio
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory

from agents import RunConfig, Runner, RunState, function_tool
from agents.sandbox import Manifest, SandboxAgent, SandboxRunConfig
from agents.sandbox.entries import File
from agents.sandbox.snapshot import LocalSnapshotSpec
from agents.testing import ScriptedModel, assistant_message, function_call
from live_session import assert_terminated

from openai_agents_floo import FlooSandboxClient


@function_tool(needs_approval=True)
def checkpoint() -> str:
    """Resume the test after a persisted approval."""
    return "approved"


def shell(command, call_id):
    return function_call("exec_command", {"cmd": command}, call_id=call_id)


class ObservedClient(FlooSandboxClient):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.deleted = []

    async def delete(self, session):
        result = await super().delete(session)
        self.deleted.append(session.state.sandbox_id)
        return result


async def main():
    app = os.environ["FLOO_AGENTS_TEST_APP"]
    with TemporaryDirectory() as tmp:
        client = ObservedClient(app, snapshot_dir=Path(tmp))
        model = ScriptedModel(
            [
                [shell("tr a-z A-Z < seed > reply", "make-reply")],
                [function_call("checkpoint", {}, call_id="pause")],
                [shell("cat reply", "read-reply")],
                [assistant_message("done")],
            ]
        )
        agent = SandboxAgent(name="floo test", model=model, tools=[checkpoint])
        config = RunConfig(
            tracing_disabled=True,
            sandbox=SandboxRunConfig(
                client=client,
                manifest=Manifest(entries={"seed": File(content=b"runner proof\n")}),
                snapshot=LocalSnapshotSpec(base_path=Path(tmp)),
            ),
        )
        paused = await Runner.run(agent, "Run the test", run_config=config)
        assert len(paused.interruptions) == 1
        assert len(client.deleted) == 1
        await assert_terminated(client.deleted[0])
        saved = json.loads(json.dumps(paused.to_state().to_json()))
        state = await RunState.from_json(agent, saved)
        state.approve(state.get_interruptions()[0])
        finished = await Runner.run(agent, state, run_config=config)
        assert finished.final_output == "done"
        outputs = [
            item.output
            for item in finished.new_items
            if item.type == "tool_call_output_item"
        ]
        assert any("RUNNER PROOF" in str(value) for value in outputs), outputs
        assert len(client.deleted) == 2 and client.deleted[0] != client.deleted[1]
        await assert_terminated(client.deleted[1])
        print("Runner approval round trip restored reply = RUNNER PROOF", flush=True)

        live = await client.create()
        try:
            await live.start()
            agent = SandboxAgent(
                name="live",
                model=ScriptedModel(
                    [
                        [shell("printf live > owned", "write-owned")],
                        [assistant_message("done")],
                    ]
                ),
            )
            await Runner.run(
                agent,
                "Write",
                run_config=RunConfig(
                    tracing_disabled=True,
                    sandbox=SandboxRunConfig(session=live),
                ),
            )
            assert await live.running()
            assert (await live.read(Path("owned"))).read() == b"live"
            print("Runner left application-owned session running", flush=True)
        finally:
            try:
                await live.aclose()
            finally:
                await client.delete(live)
        await assert_terminated(live.state.sandbox_id)

        entered = asyncio.Event()

        async def hold_model(_call):
            entered.set()
            await asyncio.Event().wait()

        from agents.testing import ModelStep

        interrupted = SandboxAgent(
            name="cancel", model=ScriptedModel([ModelStep.respond(hold_model)])
        )
        task = asyncio.create_task(Runner.run(interrupted, "Wait", run_config=config))
        try:
            await asyncio.wait_for(entered.wait(), timeout=90)
        finally:
            task.cancel()
            try:
                await task
            except asyncio.CancelledError:
                pass
        assert len(client.deleted) == 4
        await assert_terminated(client.deleted[-1])
        print("Runner cancelled after startup and terminated its sandbox", flush=True)


if __name__ == "__main__":
    asyncio.run(main())
