"""Run Deep Agents file and shell operations in a floo sandbox."""

from __future__ import annotations

from typing import TYPE_CHECKING

from deepagents.backends.protocol import (
    FILE_NOT_FOUND,
    INVALID_PATH,
    IS_DIRECTORY,
    PERMISSION_DENIED,
    ExecuteResponse,
    FileDownloadResponse,
    FileUploadResponse,
)
from deepagents.backends.sandbox import BaseSandbox
from floo_sandbox import exception

if TYPE_CHECKING:
    from floo_sandbox import Sandbox


# Keep each SDK request below the filesystem and transport size limits.
_CHUNK_BYTES = 512 * 1024
# Leave room for request metadata in the SDK's 8 MiB transport frame.
_MAX_INLINE_UPLOAD = 7 * 1024 * 1024

# Stage beside the destination so a short or interrupted upload leaves it intact.
_WRITE_STREAM = """
import os
import shutil
import stat
import sys
import tempfile
from pathlib import Path

path = Path(sys.argv[1]).resolve()
path.parent.mkdir(parents=True, exist_ok=True)
with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as temp:
    try:
        shutil.copyfileobj(sys.stdin.buffer, temp)
        if temp.tell() != int(sys.argv[2]):
            sys.exit("Incomplete file upload")
        temp.flush()
        if path.exists():
            mode = path.stat().st_mode
            if not stat.S_ISREG(mode):
                sys.exit("Destination is not a regular file")
            os.chmod(temp.name, mode & 0o777)
        os.replace(temp.name, path)
    finally:
        Path(temp.name).unlink(missing_ok=True)
"""


# Measure the opened file, including when the requested path is a symlink.
_READ_STREAM = """
import os
import shutil
import sys

with open(sys.argv[1], "rb") as source:
    print(os.fstat(source.fileno()).st_size, file=sys.stderr)
    shutil.copyfileobj(source, sys.stdout.buffer)
"""


def _file_error(error: exception.SandboxFilesystemError) -> str:
    if isinstance(
        error,
        (
            exception.SandboxFilesystemNotFoundError,
            exception.SandboxFilesystemNotADirectoryError,
        ),
    ):
        return FILE_NOT_FOUND
    if isinstance(error, exception.SandboxFilesystemIsADirectoryError):
        return IS_DIRECTORY
    if isinstance(error, exception.SandboxFilesystemPermissionError):
        return PERMISSION_DENIED
    return str(error)


class FlooSandbox(BaseSandbox):
    """Deep Agents backend for a caller-owned floo sandbox."""

    def __init__(self, *, sandbox: Sandbox) -> None:
        """Wrap an existing sandbox. The caller owns its lifetime."""
        self._sandbox = sandbox

    @property
    def id(self) -> str:
        """Return the floo sandbox ID."""
        return self._sandbox.object_id

    def execute(self, command: str, *, timeout: int | None = None) -> ExecuteResponse:
        """Run a shell command with an optional timeout in seconds."""
        process = self._sandbox.exec("bash", "-c", command, timeout=timeout, text=False)
        code = process.wait()
        streams = (process.stdout.read(), process.stderr.read())
        output = b"\n".join(part for part in streams if part).decode(errors="replace")
        return ExecuteResponse(output=output, exit_code=code, truncated=False)

    def _write_bytes(self, path: str, content: bytes) -> str | None:
        if len(content) <= _MAX_INLINE_UPLOAD:
            try:
                self._sandbox.filesystem.write_bytes(content, path)
            except exception.SandboxFilesystemFileTooLargeError:
                pass  # Fall back to streaming when the workspace rejects the size.
            else:
                return None
        process = self._sandbox.exec(
            "python3", "-c", _WRITE_STREAM, path, str(len(content)), timeout=300
        )
        try:
            for start in range(0, len(content), _CHUNK_BYTES):
                process.stdin.write(content[start : start + _CHUNK_BYTES])
                process.stdin.drain()
        finally:
            process.stdin.write_eof()
            process.stdin.drain()
        return None if process.wait() == 0 else process.stderr.read() or "Upload failed"

    def upload_files(self, files: list[tuple[str, bytes]]) -> list[FileUploadResponse]:
        """Write each file to its absolute workspace path."""
        results = []
        for path, content in files:
            result = FileUploadResponse(path=path)
            if not path.startswith("/") or "\x00" in path:
                result.error = INVALID_PATH
            else:
                try:
                    result.error = self._write_bytes(path, content)
                except exception.SandboxFilesystemError as error:
                    result.error = _file_error(error)
            results.append(result)
        return results

    def _read_bytes(self, path: str) -> FileDownloadResponse:
        try:
            return FileDownloadResponse(
                path=path, content=self._sandbox.filesystem.read_bytes(path)
            )
        except exception.SandboxFilesystemFileTooLargeError:
            process = self._sandbox.exec(
                "python3", "-c", _READ_STREAM, path, text=False
            )
            if process.wait() != 0:
                return FileDownloadResponse(
                    path=path,
                    error=process.stderr.read().decode(errors="replace")
                    or "Download failed",
                )
            content = process.stdout.read()
            if process.stderr.read().strip() != str(len(content)).encode():
                return FileDownloadResponse(path=path, error="Incomplete file download")
            return FileDownloadResponse(path=path, content=content)

    def download_files(self, paths: list[str]) -> list[FileDownloadResponse]:
        """Read each file as bytes, returning a result for each requested path."""
        results = []
        for path in paths:
            result = FileDownloadResponse(path=path)
            if not path.startswith("/") or "\x00" in path:
                result.error = INVALID_PATH
            else:
                try:
                    result = self._read_bytes(path)
                except exception.SandboxFilesystemError as error:
                    result.error = _file_error(error)
            results.append(result)
        return results
