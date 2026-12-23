"""Tools for a model that works in one sandbox.

The sandbox is fixed by the developer. A model can use it, but cannot create
others, mount directories or change network rules.
"""

from __future__ import annotations

import json
from dataclasses import dataclass
from typing import Any, Callable

from ._client import BoxvmError, Sandbox

_SHOWN = 40_000


@dataclass(frozen=True)
class Tool:
    """A tool in the shape most model APIs use. ``run`` never raises for tool errors."""

    name: str
    description: str
    input_schema: dict[str, Any]
    run: Callable[[dict[str, Any]], str]


def _clip(text: str) -> str:
    if len(text) <= _SHOWN:
        return text
    half = _SHOWN // 2  # errors tend to be at the end, so keep both ends
    return f"{text[:half]}\n[... {len(text) - 2 * half} characters omitted ...]\n{text[-half:]}"


def sandbox_tools(sandbox: Sandbox, *, timeout: int = 120) -> list[Tool]:
    """Framework-neutral tools for ``sandbox``. ``timeout`` limits each command."""

    def run_command(a: dict[str, Any]) -> str:
        r = sandbox.run(str(a["command"]), timeout=timeout)
        parts = [f"exit code: {r.code}"]
        parts += [f"--- {k} ---\n{_clip(v)}" for k, v in (("stdout", r.stdout), ("stderr", r.stderr)) if v]
        return "\n".join(parts)

    def write_file(a: dict[str, Any]) -> str:
        sandbox.write_file(str(a["path"]), str(a["content"]))
        return f"wrote {a['path']}"

    def read_file(a: dict[str, Any]) -> str:
        return _clip(sandbox.read_file(str(a["path"])).decode(errors="replace"))

    def network_log(_: dict[str, Any]) -> str:
        return _clip("\n".join(json.dumps(e) for e in sandbox.network_log())) or "no connection attempts"

    def tool(fn: Callable[[dict[str, Any]], str], description: str, **params: str) -> Tool:
        def run(args: dict[str, Any]) -> str:
            missing = [p for p in params if p not in args]
            if missing:
                return f"error: missing {', '.join(missing)}"
            try:
                return fn(args)
            except BoxvmError as e:
                return f"error: {e}"

        props = {k: {"type": "string", "description": v} for k, v in params.items()}
        schema = {"type": "object", "properties": props, "required": list(params), "additionalProperties": False}
        return Tool(fn.__name__, description, schema, run)

    return [
        tool(run_command, "Run a shell command in an isolated Linux sandbox and return its output and exit code.", command="Shell command, run with sh -c"),
        tool(write_file, "Write a text file in the sandbox, creating parent directories.", path="Absolute path", content="File content"),
        tool(read_file, "Read a text file from the sandbox.", path="Absolute path"),
        tool(network_log, "Show recent connection attempts of the sandbox and why any were denied. Check this when a download fails."),
    ]
