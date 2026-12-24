"""Run code in isolated boxvm microVMs.

    from boxvm import Boxvm

    with Boxvm() as boxvm, boxvm.create(image="python:3.13-slim") as sandbox:
        print(sandbox.run("python --version").stdout)
"""

from ._client import Boxvm, BoxvmError, CommandError, Job, Result, Sandbox
from ._tools import Tool, sandbox_tools

__all__ = ["Boxvm", "BoxvmError", "CommandError", "Job", "Result", "Sandbox", "Tool", "sandbox_tools"]
