"""Several Claude agents work in parallel, each in its own microVM.

    pip install -e 'sdk/python[claude-agent-sdk]'
    python sdk/python/examples/fan_out.py
"""

import asyncio

from boxvm import Boxvm
from boxvm.claude_agent_sdk import server
from claude_agent_sdk import ClaudeAgentOptions, ResultMessage, query

TASKS = {
    "roman": "a function `to_roman(n)` for 1 to 3999",
    "rle": "functions `encode(s)` and `decode(s)` for run-length encoding, safe for digits in the text",
    "luhn": "a function `luhn_ok(number)` that ignores spaces and rejects other characters",
}


async def solve(boxvm: Boxvm, name: str, task: str) -> str:
    # boxvm calls block, so keep them off the event loop.
    sandbox = await asyncio.to_thread(boxvm.create, "docker.io/library/python:3.13-slim", memory="512M")
    try:
        options = ClaudeAgentOptions(
            mcp_servers={"sandbox": server(sandbox)},
            allowed_tools=["mcp__sandbox"],
            tools=[],  # none of the built-in tools, which act on this machine
            strict_mcp_config=True,
            setting_sources=[],
        )
        prompt = f"Write /work/{name}.py with {task}, and unittest tests in /work/test_{name}.py. Run them and fix the code until they pass. Answer with one sentence."
        answer = "no answer"
        async for message in query(prompt=prompt, options=options):
            if isinstance(message, ResultMessage):
                answer = message.result or message.subtype
        # Do not take the agent's word for it.
        check = await asyncio.to_thread(sandbox.run, f"python -m unittest test_{name}", workdir="/work")
        return f"{name}: {'verified' if check.ok else 'FAILED'}. {answer}"
    finally:
        await asyncio.to_thread(sandbox.delete)


async def main() -> None:
    with Boxvm() as boxvm:
        for done in asyncio.as_completed([solve(boxvm, n, t) for n, t in TASKS.items()]):
            print(await done, flush=True)


if __name__ == "__main__":
    asyncio.run(main())
