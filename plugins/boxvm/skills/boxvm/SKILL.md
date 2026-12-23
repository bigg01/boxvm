---
name: boxvm
description: Run code in an isolated microVM sandbox. Use for untrusted or unfamiliar code, installing packages you do not want on the host, destructive experiments, or when the user asks for a sandbox or a clean Linux machine.
---

Use the `boxvm` MCP tools (`sandbox_create`, `sandbox_exec`, ...).

1. Create one sandbox per task with an image that has the toolchain you need, such as `python:3.13`, `node:24` or `rust:1`.
2. Ask for only the network you need, for example `["@pypi"]`. Without `allow` there is no network.
3. Mount the project only if the work needs it, `read_only` where possible. Mounted files are the user's real files.
4. If a download fails, call `sandbox_network_log`. If it shows a denial, tell the user which host is needed and why, and give them the command `boxvm net SANDBOX allow HOST:443`. Do not look for a way around it.
5. Only TCP works. `ping`, UDP and QUIC do not.
6. Delete the sandbox when you are done, unless the user wants to keep it.
