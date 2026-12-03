from __future__ import annotations

from typing import TYPE_CHECKING

import floo_sandbox as floo
import pytest
from langchain_tests.integration_tests import SandboxIntegrationTests

from langchain_floo_sandbox import FlooSandbox

if TYPE_CHECKING:
    from collections.abc import Iterator


def _create_sandbox() -> floo.Sandbox:
    app = floo.App.lookup("deepagents-floo-tests", create_if_missing=True)
    return floo.Sandbox.create(app=app, image=floo.Image.debian_slim(), timeout=600)


def test_sandbox_lifecycle() -> None:
    sandbox = _create_sandbox()
    try:
        backend = FlooSandbox(sandbox=sandbox)
        assert backend.id == sandbox.object_id
        assert backend.write("/app/input.txt", "hello from floo\n").error is None
        command = backend.execute("tr a-z A-Z < /app/input.txt | tee /app/output.txt")
        assert command.exit_code == 0
        assert command.output == "HELLO FROM FLOO\n"
        (output,) = backend.download_files(["/app/output.txt"])
        assert output.error is None
        assert output.content == b"HELLO FROM FLOO\n"
        assert backend.write("/app/result/value", "old").error is None
        assert backend.write("/app/result/value", "new").error is None
        assert backend.execute("cat /app/result/value").output == "new"
        assert backend.execute("mkdir /app/result/subdir").exit_code == 0
        matches = backend.glob("*", path="/app/result")
        assert matches.error is None
        assert matches.matches == [{"path": "/app/result/value", "is_dir": False}]
    finally:
        sandbox.terminate(wait=True)
    assert sandbox.poll() is not None


# langchain-tests 1.2.0 predates the current BaseSandbox glob and write contracts.
# Run each assertion so a corrected standard test becomes a strict XPASS.
_LEGACY_ASSERTIONS = {
    "test_glob": "Glob results use absolute file paths.",
    "test_glob_basic_pattern": "Glob results use absolute file paths.",
    "test_glob_hidden_files_explicitly": "Glob results use absolute file paths.",
    "test_glob_with_character_class": "Glob results use absolute file paths.",
    "test_glob_with_question_mark": "Glob results use absolute file paths.",
    "test_glob_with_directories": "Glob returns files and filters directories.",
    "test_write_existing_file_fails": "Write replaces existing content.",
}


# The upstream contract suite defines its class-scoped fixture as an instance method.
@pytest.mark.filterwarnings("ignore::pytest.PytestRemovedIn10Warning")
class TestFlooSandboxStandard(SandboxIntegrationTests):
    @pytest.fixture(autouse=True)
    def _mark_legacy_assertion(self, request: pytest.FixtureRequest) -> None:
        if reason := _LEGACY_ASSERTIONS.get(request.node.name):
            request.applymarker(
                pytest.mark.xfail(reason=reason, strict=True, raises=AssertionError)
            )

    @pytest.fixture(scope="class")
    def sandbox(self) -> Iterator[FlooSandbox]:
        sandbox = _create_sandbox()
        try:
            yield FlooSandbox(sandbox=sandbox)
        finally:
            sandbox.terminate(wait=True)
