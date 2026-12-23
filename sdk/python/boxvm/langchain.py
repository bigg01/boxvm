"""LangChain and LangGraph tools. Needs ``langchain-core``."""

from __future__ import annotations

import asyncio
from typing import Any

from langchain_core.tools import StructuredTool

from ._client import Sandbox
from ._tools import Tool, sandbox_tools


def tools(sandbox: Sandbox, *, timeout: int = 120) -> list[StructuredTool]:
    def convert(t: Tool) -> StructuredTool:
        def call(**args: Any) -> str:
            return t.run(args)

        async def acall(**args: Any) -> str:
            return await asyncio.to_thread(t.run, args)

        return StructuredTool.from_function(call, acall, name=t.name, description=t.description, args_schema=t.input_schema)

    return [convert(t) for t in sandbox_tools(sandbox, timeout=timeout)]
