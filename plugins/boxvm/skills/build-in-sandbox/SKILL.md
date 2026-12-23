---
name: build-in-sandbox
description: Write code and prove that it works in an isolated boxvm microVM, without running it on the user's machine. Use when the user asks to build, generate or fix code and test it in a sandbox.
argument-hint: "[what to build]"
---

Build what the user asked for. Run generated code only with the `boxvm` MCP tools, never with a local shell.

1. **Plan.** Choose an image with the right toolchain (`python:3.13-slim`, `node:24-slim`, `golang:1`, `rust:1`) and the fewest network rules that will do, such as `["@pypi"]`. Omit `allow` if nothing has to be downloaded.
2. **Create one sandbox.** Mount the project directory only if the result belongs there. Otherwise work in `/work` inside the sandbox and show the code in your answer.
3. **Write the code and its tests.** Match the style of the project. Keep dependencies and build output out of a mounted directory, for example with a virtual environment in `/tmp`.
4. **Run the tests in the sandbox.** Read failures, fix the code and run them again. Do not weaken a test to make it pass. If you are still stuck after five rounds, stop and say what fails.
5. **Try it like a user would,** with at least one realistic input and one bad input.
6. **Delete the sandbox,** also when something went wrong.

If a download fails, call `sandbox_network_log`. For a denied host, tell the user which one is needed and why, and give them `boxvm net SANDBOX allow HOST:443`. Do not work around it.

Finish with: the files you wrote, the test result as it really was, one example of input and output, and anything you did not verify.
