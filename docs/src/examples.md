# Examples

All examples are in the repository. Those marked *model* use your account with
the model provider.

## Agents

| Example | What it shows |
|---|---|
| `sdk/python/examples/fan_out.py` | *Model.* Claude agents solve tasks in parallel, each in its own VM. The program checks each result itself |
| `sdk/typescript/examples/writer-reviewer.mjs` | *Model.* One agent writes code, a second one tries to break it, in the same VM |
| `examples/langgraph/main.py` | *Model.* A LangGraph loop writes code, tests it and repairs it |
| `examples/langgraph/factory.py` | *Model.* An [AI software factory](#ai-software-factory), described with the Open Factory Spec |
| `examples/claude-agent-sdk/plugin.py`, `plugin.ts` | *Model.* The Claude Agent SDK with the boxvm [plugin](agents.md) and its skills |
| `examples/agents/*.toml` | *Model.* [Pi, Hermes Agent and OpenMausBot](other-agents.md) in a sandbox |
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

### AI software factory

`factory.py` turns a task into a tested and reviewed change to your project. The factory
itself is not code: it is a directory in the format of the
[Open Factory Spec](https://github.com/warpdotdev/open-factory-spec) 0.2.0, which describes
the workers, their machines and the way from task to change.

```mermaid
flowchart TD
  task(("task")) --> plan["plan<br/>architect"] --> tests["tests<br/>tester, before any code"] --> implement["implement<br/>coder"]
  plan -. "breaks callers?" .-> you1{{"you"}} -. revise .-> plan
  implement --> check["pytest in a fresh microVM"]
  check -- failed --> implement
  check -- passed --> review["review<br/>reviewer"]
  review -- defects --> implement
  review -- approved --> you2{{"you"}}
  you2 -- revise --> implement
  you2 -- deliver --> handoff["handoff<br/>foreman"] --> patch(("patch"))
```

```console
$ pip install -e 'sdk/python[langchain]' langgraph langchain langchain-anthropic pyyaml jsonschema
$ export ANTHROPIC_API_KEY=...
$ python examples/langgraph/factory.py --repo ~/code/app "Add a --json option"
```

Your project is not touched. You get a patch, and the command to apply it. The factory
works on the last commit, and Python projects only until you change the runner.

This is how the parts of a factory become LangGraph and boxvm:

| In `examples/langgraph/factory/` | Becomes |
|---|---|
| `runners/python.yaml` | The image, CPUs and memory of a microVM. `setupCommands` run in it before the project arrives |
| `workers/*/worker.md` | An agent with this prompt and a microVM of its own. Stages of the same worker continue its conversation |
| `networkPolicy` | The network rules. `{}` means none at all |
| `blueprint.stages` | The nodes of the graph |
| `to` with conditions | The foreman, also a model, picks the first condition that is true |
| `gates` | The graph pauses and asks you |

To make your own, copy the directory and use `--factory DIR`. Every file is checked
against the schemas of the specification first.

**What we added.** Conditions of the specification are sentences that a model judges. For
"the tests passed" that is not good enough, so `x-boxvm`, which other tools ignore, adds:

| `x-boxvm` in | Meaning |
|---|---|
| a stage: `check` | A command that runs after the stage, in a fresh microVM |
| a transition: `check` | Taken if the check `passed` or `failed`. No model is asked |
| a stage: `accept` | The paths it may change. Other changes are dropped, so the coder cannot edit the tests |
| a runner: `setupHosts` | Hosts for `setupCommands` only. They are closed before the project arrives |

A stage runs at most four times. After that the factory gives up and delivers nothing.

**What is missing.** One repository and one task at a time, and no pull request at the end.
The factory refuses to start if it finds `extends`, `harness`, `secrets`, `mcpServers`,
`hooks`, nested stages, or no `networkPolicy`. It ignores `automations`, `scorers`,
`benchmarks`, `skills` and `imports`.

The patch is still written by a model. Read it before you apply it.

`test_factory.py` runs the whole factory with a scripted model and real microVMs, without
an API key. We have not run it with a real model yet.

<details>
<summary>The blueprint</summary>

```yaml
{{#include ../../examples/langgraph/factory/factory.yaml}}
```

</details>

<details>
<summary>How it becomes a graph</summary>

```python
{{#include ../../examples/langgraph/factory.py:graph}}
```

</details>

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
