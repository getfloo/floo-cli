from unittest.mock import patch

import floo_sandbox as floo
from floo_sandbox import carrier, wire

from langchain_floo_sandbox import FlooSandbox


def test_execute_with_installed_sdk() -> None:
    client = wire.Remote(carrier.floo("fixture", "http://127.0.0.1:1"))
    with patch.object(carrier.Kept, "answer") as request:
        response = request.return_value.__enter__.return_value
        response.status = 200
        response.read.side_effect = [
            carrier.packed({}),
            carrier.packed(
                {"process_id": "p", "chunks": [[1, 3]], "ended": True, "returncode": 0},
                b"42\n",
            ),
        ]
        sandbox = floo.Sandbox.from_id("sb-test", client=client)
        result = FlooSandbox(sandbox=sandbox).execute("echo 42")

    assert result.output == "42\n"
    assert result.exit_code == 0
    assert [c.args[0].split("/")[-1] for c in request.call_args_list] == [
        "session",
        "run",
    ]
    assert wire.WIRE_HEADER.lower() == "floo-sandbox-wire"
    minimum_wire = 2
    for call in request.call_args_list:
        version = call.args[2][wire.WIRE_HEADER]
        wire.served(version)
        assert int(version) >= minimum_wire
