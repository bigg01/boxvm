"""Claude Agent SDK with the boxvm plugin: its skills and its MCP server.

    pip install claude-agent-sdk
    python examples/claude-agent-sdk/plugin.py

Here the agent creates its own sandboxes, within the limits of `boxvm mcp`. To
give an agent one sandbox that your program controls, see
sdk/python/examples/fan_out.py.
"""

import asyncio
import tempfile
from pathlib import Path

from claude_agent_sdk import AssistantMessage, ClaudeAgentOptions, ResultMessage, ToolUseBlock, query

PLUGIN = Path(__file__).resolve().parents[2] / "plugins" / "boxvm"
PROMPT = "/boxvm:build-in-sandbox a small Python function `parse_size` that turns '1.5G' or '200 MB' into bytes, with tests. Put both files in this project. Keep the final report short."


async def main() -> None:
    project = tempfile.mkdtemp(prefix="boxvm-plugin-")
    # ANCHOR: options
    options = ClaudeAgentOptions(
        plugins=[{"type": "local", "path": str(PLUGIN)}],
        cwd=project,  # the only directory the agent may share with a sandbox
        tools=["Skill"],  # no shell or file tools on this machine
        allowed_tools=["Skill", "mcp__plugin_boxvm_boxvm"],
        setting_sources=[],
    )
    # ANCHOR_END: options
    async for message in query(prompt=PROMPT, options=options):
        if isinstance(message, AssistantMessage):
            for block in message.content:
                if isinstance(block, ToolUseBlock):
                    print(">", block.name.split("__")[-1], block.input.get("command", block.input.get("path", "")))
        elif isinstance(message, ResultMessage):
            print(message.result or message.subtype)
    print("files:", *sorted(p.name for p in Path(project).iterdir()), "in", project)


if __name__ == "__main__":
    asyncio.run(main())
