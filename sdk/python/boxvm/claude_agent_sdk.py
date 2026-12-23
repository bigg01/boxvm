"""In-process MCP server for the Claude Agent SDK. Needs ``claude-agent-sdk``."""

from __future__ import annotations

import asyncio
from typing import Any

from claude_agent_sdk import SdkMcpTool, create_sdk_mcp_server, tool
from claude_agent_sdk.types import McpSdkServerConfig

from ._client import Sandbox
from ._tools import Tool, sandbox_tools


def tools(sandbox: Sandbox, *, timeout: int = 120) -> list[SdkMcpTool[Any]]:
    def convert(t: Tool) -> SdkMcpTool[Any]:
        @tool(t.name, t.description, t.input_schema)
        async def handler(args: dict[str, Any]) -> dict[str, Any]:
            return {"content": [{"type": "text", "text": await asyncio.to_thread(t.run, args)}]}

        return handler

    return [convert(t) for t in sandbox_tools(sandbox, timeout=timeout)]


def server(sandbox: Sandbox, *, timeout: int = 120) -> McpSdkServerConfig:
    """For ``ClaudeAgentOptions(mcp_servers={"sandbox": server(sandbox)})``."""
    return create_sdk_mcp_server("sandbox", tools=tools(sandbox, timeout=timeout))
