import asyncio
import io
import math
from pathlib import Path
from typing import Any

from agents.sandbox.errors import (
    ExecTimeoutError,
    ExecTransportError,
    WorkspaceArchiveReadError,
    WorkspaceArchiveWriteError,
    WorkspaceReadNotFoundError,
    WorkspaceStartError,
    WorkspaceStopError,
    WorkspaceWriteTypeError,
)
from agents.sandbox.manifest import Manifest
from agents.sandbox.materialization import MaterializationResult
from agents.sandbox.session import BaseSandboxSession
from agents.sandbox.types import ExecResult, User
from agents.sandbox.util.tar_utils import validate_tar_bytes
from floo_sandbox import Sandbox
from floo_sandbox import exception as floo_errors

from .state import FlooSandboxState, validate_manifest

ROOT = Path("/workspace")


def error_details(exc: Exception) -> dict[str, Any]:
    # Provider errors can include the request body or output. Only carry the class
    # and whether the provider explicitly says that the operation can be retried.
    retryable = True if isinstance(exc, floo_errors.ResourceExhaustedError) else None
    return {"context": {"provider_error": type(exc).__name__}, "retryable": retryable}


def default_user(user: User | str | None) -> None:
    if user is not None:
        raise ValueError("floo supports only the sandbox's default user")


class FlooSandboxSession(BaseSandboxSession):
    def __init__(self, state: FlooSandboxState, sandbox: Sandbox, preserved: bool):
        self.state = state
        self._sandbox = sandbox
        self._closed = False
        self._set_start_state_preserved(preserved)

    async def _prepare_backend_workspace(self) -> None:
        try:
            await self._sandbox.filesystem.make_directory.aio(ROOT.as_posix())
        except (floo_errors.Error, OSError) as exc:
            raise WorkspaceStartError(path=ROOT, **error_details(exc)) from None

    async def start(self) -> None:
        try:
            validate_manifest(self.state.manifest)
            await super().start()
            self._set_start_state_preserved(True)
        except BaseException:
            await self.shutdown()
            raise

    async def _validate_manifest_application(
        self,
        *,
        only_ephemeral: bool = False,
        manifest: Manifest | None = None,
        session_running: bool | None = None,
    ) -> None:
        await super()._validate_manifest_application(
            only_ephemeral=only_ephemeral,
            manifest=manifest,
            session_running=session_running,
        )
        validate_manifest(manifest or self.state.manifest)

    async def apply_manifest(
        self, *, only_ephemeral: bool = False
    ) -> MaterializationResult:
        validate_manifest(self.state.manifest)
        return await super().apply_manifest(only_ephemeral=only_ephemeral)

    async def _validate_path_access(
        self, path: Path | str, *, for_write: bool = False
    ) -> Path:
        return await self._validate_remote_path_access(path, for_write=for_write)

    def _prepare_exec_command(
        self, *command: str | Path, shell: bool | list[str], user: str | User | None
    ) -> list[str]:
        default_user(user)
        return super()._prepare_exec_command(*command, shell=shell, user=user)

    async def _exec_internal(
        self, *command: str | Path, timeout: float | None = None
    ) -> ExecResult:
        return await self._run([str(arg) for arg in command], timeout=timeout)

    async def _run(
        self, argv: list[str], *, timeout: float | None = None, stdin: bytes = b""
    ) -> ExecResult:
        if self._closed:
            raise ExecTransportError(command=(), context={"reason": "session_closed"})
        try:
            async with asyncio.timeout(timeout):
                proc = await self._sandbox.exec.aio(
                    *argv,
                    text=False,
                    workdir=ROOT.as_posix(),
                    timeout=math.ceil(timeout) if timeout is not None else None,
                )
                if stdin:
                    proc.stdin.write(stdin)
                proc.stdin.write_eof()
                await proc.stdin.drain.aio()
                stdout, stderr, code = await asyncio.gather(
                    proc.stdout.read.aio(),
                    proc.stderr.read.aio(),
                    proc.wait.aio(),
                )
        except (TimeoutError, floo_errors.TimeoutError):
            raise ExecTimeoutError(command=(), timeout_s=timeout) from None
        except (floo_errors.Error, OSError) as exc:
            raise ExecTransportError(command=(), **error_details(exc)) from None
        if code == -1:
            raise ExecTimeoutError(command=(), timeout_s=timeout)
        return ExecResult(stdout=stdout, stderr=stderr, exit_code=code)

    async def read(self, path: Path, *, user: User | str | None = None) -> io.BytesIO:
        default_user(user)
        path = await self._validate_path_access(path)
        try:
            return io.BytesIO(
                await self._sandbox.filesystem.read_bytes.aio(path.as_posix())
            )
        except floo_errors.SandboxFilesystemNotFoundError:
            raise WorkspaceReadNotFoundError(path=path) from None
        except (floo_errors.Error, OSError) as exc:
            raise WorkspaceArchiveReadError(path=path, **error_details(exc)) from None

    async def _read_bounded(self, path: Path, *, max_bytes: int) -> bytes:
        path = await self._validate_path_access(path)
        command = ["head", "-c", str(max_bytes), "--", path.as_posix()]
        result = await self._run(command)
        if not result.ok():
            await self._raise_read_error_from_exec(
                path=path, workspace_path=path, command=command, result=result
            )
        return result.stdout

    async def write(
        self, path: Path, data: io.IOBase, *, user: User | str | None = None
    ) -> None:
        default_user(user)
        path = await self._validate_path_access(path, for_write=True)
        payload = data.read()
        if isinstance(payload, str):
            payload = payload.encode()
        if not isinstance(payload, (bytes, bytearray)):
            raise WorkspaceWriteTypeError(path=path, actual_type=type(payload).__name__)
        try:
            await self._sandbox.filesystem.write_bytes.aio(payload, path.as_posix())
        except (floo_errors.Error, OSError) as exc:
            raise WorkspaceArchiveWriteError(path=path, **error_details(exc)) from None

    async def running(self) -> bool:
        if self._closed:
            return False
        try:
            return await self._sandbox.poll.aio() is None
        except floo_errors.NotFoundError:
            return False
        except (floo_errors.Error, OSError) as exc:
            raise ExecTransportError(command=("poll",), **error_details(exc)) from None

    async def persist_workspace(self) -> io.BytesIO:
        argv = ["tar", "--no-wildcards"]
        for path in sorted(self._persist_workspace_skip_relpaths()):
            argv.append(f"--exclude=./{path.as_posix()}")
        result = await self._run([*argv, "-cf", "-", "."])
        if not result.ok():
            raise WorkspaceArchiveReadError(
                path=ROOT, context={"exit_code": result.exit_code}
            )
        try:
            self._validate_workspace_archive(result.stdout)
        except ValueError:
            raise WorkspaceArchiveReadError(
                path=ROOT, context={"reason": "unsupported_archive_member"}
            ) from None
        return io.BytesIO(result.stdout)

    def _validate_workspace_archive(self, raw: bytes) -> None:
        validate_tar_bytes(
            raw,
            reject_rel_paths=self._persist_workspace_skip_relpaths(),
            allow_external_symlink_targets=False,
        )

    async def hydrate_workspace(self, data: io.IOBase) -> None:
        raw = data.read()
        try:
            self._validate_workspace_archive(raw)
        except (ValueError, TypeError):
            raise WorkspaceArchiveWriteError(
                path=ROOT, context={"reason": "invalid_archive"}
            ) from None
        # Only extract into an empty directory. Existing symlinks are not covered
        # by archive validation. The SDK clears the workspace before restoration.
        result = await self._run(
            [
                "sh",
                "-c",
                'first=$(find . -mindepth 1 -maxdepth 1 -print -quit) && test -z "$first" && exec tar -xf -',
            ],
            stdin=raw,
        )
        if not result.ok():
            raise WorkspaceArchiveWriteError(
                path=ROOT,
                context={"reason": "restore_failed", "exit_code": result.exit_code},
            )

    async def _persist_snapshot(self) -> None:
        if not self._closed and self.state.workspace_root_ready:
            await super()._persist_snapshot()

    async def stop(self) -> None:
        try:
            await super().stop()
        except BaseException:
            # The SDK wrapper can exit aclose early when persistence fails.
            await self.shutdown()
            raise

    async def _shutdown_backend(self) -> None:
        if self._closed:
            return
        try:
            await self._sandbox.terminate.aio()
        except floo_errors.NotFoundError:
            pass
        except (floo_errors.Error, OSError) as exc:
            raise WorkspaceStopError(path=ROOT, **error_details(exc)) from None
        self._closed = True
