from unittest.mock import MagicMock

import floo_sandbox as floo
import pytest
from deepagents.backends.protocol import (
    FILE_NOT_FOUND,
    INVALID_PATH,
    IS_DIRECTORY,
    PERMISSION_DENIED,
)
from floo_sandbox import exception

from langchain_floo_sandbox import FlooSandbox


def test_execute_keeps_both_streams_and_failure_status() -> None:
    sandbox = MagicMock(spec=floo.Sandbox)
    process = sandbox.exec.return_value
    process.stdout.read.return_value = b"hello"
    process.stderr.read.return_value = b"bad byte: \xff"
    process.wait.return_value = 7
    result = FlooSandbox(sandbox=sandbox).execute("anything", timeout=5)
    assert result.output == "hello\nbad byte: \ufffd"
    assert result.exit_code == 7  # noqa: PLR2004 - simulated shell exit status
    assert result.truncated is False
    sandbox.exec.assert_called_once_with(
        "bash", "-c", "anything", timeout=5, text=False
    )


def test_batch_preserves_success_and_individual_errors() -> None:
    sandbox = MagicMock(spec=floo.Sandbox)
    backend = FlooSandbox(sandbox=sandbox)
    sandbox.filesystem.write_bytes.side_effect = [
        exception.SandboxFilesystemPermissionError(),
        None,
    ]
    uploads = backend.upload_files(
        [("/locked", b""), ("relative", b""), ("/ok", b"\xff")]
    )
    assert [(r.path, r.error) for r in uploads] == [
        ("/locked", PERMISSION_DENIED),
        ("relative", INVALID_PATH),
        ("/ok", None),
    ]
    sandbox.filesystem.read_bytes.side_effect = [
        exception.SandboxFilesystemNotFoundError(),
        exception.SandboxFilesystemIsADirectoryError(),
        b"\xff",
    ]
    downloads = backend.download_files(["/missing", "/dir", "/bad\x00path", "/ok"])
    assert [(r.path, r.content, r.error) for r in downloads] == [
        ("/missing", None, FILE_NOT_FOUND),
        ("/dir", None, IS_DIRECTORY),
        ("/bad\x00path", None, INVALID_PATH),
        ("/ok", b"\xff", None),
    ]


def test_transport_error_propagates() -> None:
    sandbox = MagicMock(spec=floo.Sandbox)
    sandbox.filesystem.read_bytes.side_effect = exception.ConnectionError(
        "disconnected"
    )
    with pytest.raises(exception.ConnectionError, match="disconnected"):
        FlooSandbox(sandbox=sandbox).download_files(["/input"])
