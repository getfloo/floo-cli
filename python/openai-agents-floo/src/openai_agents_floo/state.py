from typing import Literal

from agents.sandbox.entries import Dir, File
from agents.sandbox.manifest import Manifest
from agents.sandbox.session import BaseSandboxClientOptions, SandboxSessionState
from pydantic import ConfigDict, Field


class FlooSandboxOptions(BaseSandboxClientOptions):
    model_config = ConfigDict(extra="forbid")
    type: Literal["floo"] = "floo"
    lifetime_seconds: int = Field(default=300, ge=1, le=86_400, strict=True)


class FlooSandboxState(SandboxSessionState):
    model_config = ConfigDict(extra="forbid")
    type: Literal["floo"] = "floo"
    app_name: str = Field(min_length=1)
    sandbox_id: str | None = None
    options: FlooSandboxOptions = Field(default_factory=FlooSandboxOptions)


def validate_manifest(manifest: Manifest) -> None:
    if manifest.root != "/workspace" or manifest.extra_path_grants:
        raise ValueError("floo supports /workspace without extra path grants")
    if manifest.users or manifest.groups or manifest.environment.value:
        raise ValueError(
            "floo does not support manifest users, groups, or environment variables"
        )
    for _, entry in manifest.iter_entries():
        if type(entry) not in (Dir, File) or entry.group is not None:
            raise ValueError(
                "floo supports inline File and Dir entries without group overrides"
            )
