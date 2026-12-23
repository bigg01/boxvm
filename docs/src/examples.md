# Examples

All examples are in the repository. Those marked *model* use your account with
the model provider.

## Agents

| Example | What it shows |
|---|---|
| `sdk/python/examples/fan_out.py` | *Model.* Claude agents solve tasks in parallel, each in its own VM. The program checks each result itself |
| `sdk/typescript/examples/writer-reviewer.mjs` | *Model.* One agent writes code, a second one tries to break it, in the same VM |
| `examples/langgraph/main.py` | *Model.* A LangGraph loop writes code, tests it and repairs it |
| `examples/claude-agent-sdk/plugin.py`, `plugin.ts` | *Model.* The Claude Agent SDK with the boxvm [plugin](agents.md) and its skills |
| `examples/claude-code/run.sh` | *Model.* [Claude Code writes and runs a program](example-claude.md) |

There are two ways to connect an agent:

- **SDK adapter:** your program creates the sandbox and hands it to the agent. Use this for orchestration.
- **Plugin:** the agent creates sandboxes itself, within the limits of `boxvm mcp`. Use this for open-ended work.

### LangGraph

The graph has two nodes. A failed test goes back to the model together with the
error, at most three times:

```mermaid
flowchart LR
  start(("start")) --> write["write<br/>model"] --> test["test<br/>in the microVM"]
  test -- "failed, fewer than 3 attempts" --> write
  test -- "passed, or gave up" --> stop(("end"))
```

```python
{{#include ../../examples/langgraph/main.py:graph}}
```

### Claude Agent SDK with the plugin

```python
{{#include ../../examples/claude-agent-sdk/plugin.py:options}}
```

## Languages

The same small program in five languages: create a sandbox, write a script, run
it, try an allowed and a denied host, print the log and clean up.

| Language | Uses | Run |
|---|---|---|
| Python | SDK | `python examples/python/main.py` |
| TypeScript | SDK | `cd examples/typescript && npm install && npm start` |
| Go | [HTTP API](web.md#api) | `cd examples/go && go run .` |
| Java | HTTP API | `java examples/java/Main.java` |
| Rust | HTTP API | `cd examples/rust && cargo run` |

The Go, Java and Rust programs need a running server:

```console
$ export BOXVM_TOKEN=$(openssl rand -hex 24)
$ boxvm serve &
$ java examples/java/Main.java
```

To run all five and check their output, use `make test-examples`.
