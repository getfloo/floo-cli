"""The OpenAI Agents SDK client and persisted state for floo sandboxes."""

import asyncio
from pathlib import Path
from typing import cast
from uuid import uuid4

from agents.sandbox.errors import WorkspaceStartError
from agents.sandbox.manifest import Manifest
from agents.sandbox.session import (
    BaseSandboxClient,
    Instrumentation,
    SandboxSession,
    SandboxSessionState,
)
from agents.sandbox.snapshot import (
    LocalSnapshot,
    NoopSnapshot,
    SnapshotBase,
    SnapshotSpec,
    resolve_snapshot,
)
from agents.sandbox.snapshot_defaults import default_local_snapshot_base_dir
from floo_sandbox import App, Sandbox
from floo_sandbox import exception as floo_errors
from floo_sandbox.carrier import given

from .session import FlooSandboxSession, error_details
from .state import FlooSandboxOptions, FlooSandboxState, validate_manifest


class FlooSandboxClient(BaseSandboxClient[FlooSandboxOptions]):
    backend_id = "floo"
    supports_default_options = True

    def __init__(
        self,
        app_name: str,
        *,
        snapshot_dir: Path | None = None,
        instrumentation: Instrumentation | None = None,
    ) -> None:
        if not app_name:
            raise ValueError("supply an existing floo app name")
        self.app_name = app_name
        self.snapshot_dir = (
            snapshot_dir or default_local_snapshot_base_dir()
        ).resolve()
        self._instrumentation = instrumentation
        # Capture the authenticated transport once. A later environment change must
        # not move a resumed session or cleanup request into another org.
        self._connection = given(None)

    def _validate_state(self, state: FlooSandboxState) -> None:
        if state.app_name != self.app_name:
            raise ValueError("state belongs to a different floo app")
        state.assert_path_grants_rebound()
        self._validate_manifest_for_create(state.manifest)
        validate_manifest(state.manifest)
        if state.exposed_ports:
            raise ValueError(
                "floo does not support exposed ports in Agents SDK sessions"
            )
        if isinstance(state.snapshot, LocalSnapshot):
            if (
                state.snapshot.base_path.resolve() != self.snapshot_dir
                or state.snapshot.id != str(state.session_id)
            ):
                raise ValueError(
                    "local snapshot must use the client's snapshot directory and session ID"
                )
        elif not isinstance(state.snapshot, NoopSnapshot):
            raise ValueError("floo supports local and no-op SDK snapshots")

    async def create(
        self,
        *,
        snapshot: SnapshotSpec | SnapshotBase | None = None,
        manifest: Manifest | None = None,
        options: FlooSandboxOptions | None = None,
    ) -> SandboxSession:
        if options is not None and not isinstance(options, FlooSandboxOptions):
            raise TypeError("expected FlooSandboxOptions")
        session_id = uuid4()
        state = FlooSandboxState(
            app_name=self.app_name,
            session_id=session_id,
            manifest=manifest or Manifest(),
            options=options or FlooSandboxOptions(),
            snapshot=resolve_snapshot(snapshot, str(session_id)),
        )
        return await self._open(state, resume=False)

    async def resume(self, state: SandboxSessionState) -> SandboxSession:
        if not isinstance(state, FlooSandboxState):
            raise TypeError("expected FlooSandboxState")
        return await self._open(state.model_copy(deep=True), resume=True)

    async def _open(self, state: FlooSandboxState, *, resume: bool) -> SandboxSession:
        self._validate_state(state)
        name = f"agents-{state.session_id.hex}"
        sandbox = None
        preserved = False
        try:
            if resume and state.sandbox_id:
                try:
                    sandbox = await Sandbox.from_name.aio(
                        self.app_name, name, client=self._connection
                    )
                except floo_errors.NotFoundError:
                    pass
                if sandbox is not None and sandbox.object_id != state.sandbox_id:
                    raise ValueError("a different floo sandbox holds this session name")
                preserved = sandbox is not None
            if sandbox is None:
                if resume and not await state.snapshot.restorable():
                    raise WorkspaceStartError(
                        path=Path("/workspace"),
                        message="sandbox ended without a restorable snapshot",
                    )
                app = await App.lookup.aio(self.app_name, client=self._connection)
                # A cancelled await cannot cancel the in-flight remote allocation.
                # Recover its handle and terminate it before propagating cancellation.
                allocation = asyncio.create_task(
                    Sandbox.create.aio(
                        app=app,
                        name=name,
                        timeout=state.options.lifetime_seconds,
                        block_network=True,
                    )
                )
                try:
                    sandbox = await asyncio.shield(allocation)
                except asyncio.CancelledError:
                    sandbox = await allocation
                    await sandbox.terminate.aio()
                    raise
                state.sandbox_id = sandbox.object_id
                state.workspace_root_ready = False
        except (floo_errors.Error, OSError) as exc:
            raise WorkspaceStartError(
                path=Path("/workspace"), **error_details(exc)
            ) from None

        inner = FlooSandboxSession(state, sandbox, preserved)
        try:
            return self._wrap_session(inner, instrumentation=self._instrumentation)
        except BaseException:
            await inner.shutdown()
            raise

    async def delete(self, session: SandboxSession) -> SandboxSession:
        if not isinstance(session._inner, FlooSandboxSession):
            raise TypeError("expected a floo session")
        await session.shutdown()
        return session

    def deserialize_session_state(self, payload: dict[str, object]) -> FlooSandboxState:
        if payload.get("type") != self.backend_id:
            raise ValueError("expected floo sandbox state")
        state = cast(
            FlooSandboxState,
            self._deserialize_session_state_payload(dict(payload), FlooSandboxState),
        )
        self._validate_state(state)
        return state
