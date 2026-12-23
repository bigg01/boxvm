"""Tools for the OpenAI Agents SDK. Needs ``openai-agents``."""

from __future__ import annotations

import asyncio
import json
from typing import Any

from agents import FunctionTool

from ._client import Sandbox
from ._tools import Tool, sandbox_tools


def tools(sandbox: Sandbox, *, timeout: int = 120) -> list[FunctionTool]:
    def convert(t: Tool) -> FunctionTool:
        async def invoke(_: Any, args: str) -> str:
            return await asyncio.to_thread(t.run, json.loads(args or "{}"))

        return FunctionTool(name=t.name, description=t.description, params_json_schema=t.input_schema, on_invoke_tool=invoke)

    return [convert(t) for t in sandbox_tools(sandbox, timeout=timeout)]
