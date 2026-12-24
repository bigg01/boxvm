# Python and TypeScript SDK

Use the SDK to give agents a sandbox from your own program. It starts a private
boxvm server by itself, so `boxvm` only has to be in your `PATH`. The packages
have no dependencies. They come with each [release](https://github.com/bigg01/boxvm/releases),
in the same version as `boxvm`.

## Python

```console
$ pip install https://github.com/bigg01/boxvm/releases/download/v0.8.0/boxvm-0.8.0-py3-none-any.whl
```

```python
from boxvm import Boxvm

with Boxvm() as boxvm, boxvm.create("python:3.13-slim", allow=["@pypi"]) as sandbox:
    sandbox.run("pip install -q pytest", check=True)
    sandbox.remove_rules("@pypi")               # no network from here on
    sandbox.write_file("/work/test_x.py", "def test_x(): assert 1 + 1 == 2")
    result = sandbox.run("python -m pytest -q", workdir="/work", timeout=60)
    print(result.code, result.stdout)
```

The calls block. In async code, wrap them: `await asyncio.to_thread(sandbox.run, "make")`.
One `Boxvm` object can be used from many threads.

## TypeScript

```console
$ npm install https://github.com/bigg01/boxvm/releases/download/v0.8.0/boxvm-0.8.0.tgz
```

```ts
import { Boxvm } from 'boxvm';

const boxvm = await Boxvm.connect();
const sandbox = await boxvm.create({ image: 'node:24-slim', allow: ['@npm'] });
try {
  const result = await sandbox.run('node --version', { timeout: 60 });
  console.log(result.code, result.stdout);
} finally {
  await sandbox.delete();
  await boxvm.close();
}
```

It needs Node.js 20 or later. `await using` works too.

## What you can do

| Python | TypeScript | |
|---|---|---|
| `boxvm.create(image, allow=…)` | `create({ image, allow })` | Takes the options of `boxvm create` |
| `boxvm.get(name)`, `list()` | same | Use sandboxes that already exist |
| `sandbox.run(command)` | same | A string runs in `sh`; a list runs as is |
| `run(command, on_output=f)` | `run(command, { onOutput: f })` | Calls `f("stdout", text)` or `f("stderr", text)` while it runs |
| `start_job(command)`, `jobs()`, `job(id)` | `startJob`, same | [In the background](manage.md#background-jobs). A job has `info`, `logs`, `wait` and `stop` |
| `upload(local, directory)`, `download(path, local)` | same | Files and directories of any size; need `tar` |
| `write_file`, `read_file` | `writeFile`, `readFile` | Text or binary, up to 64 MiB |
| `allow`, `deny`, `remove_rules` | `allow`, `deny`, `removeRules` | Applies at once |
| `set_network_default("allow")` | `setNetworkDefault('allow')` | When no rule matches |
| `allow_plugins`, `remove_plugins` | `allowPlugins`, `removePlugins` | Your [MCP plugins](mcp-plugins.md); `boxvm.plugins()` lists them |
| `network_log()` | `networkLog()` | Every connection attempt |
| `export()` | same | The settings, for `create(config=…)`: [the same sandbox again](tasks.md#create-the-same-sandbox-again) |
| `resize(cpus=…, memory=…, disk=…)` | `resize({ cpus, memory, disk })` | For the next start, or at once with `restart` |
| `update(ports=…, mounts=…, env=…)` | `update({ ports, mounts, env })` | [Ports, directories and variables](manage.md#change-a-sandbox) |
| `set_idle_timeout("2h")` | `setIdleTimeout('2h')` | Applies at once |
| `snapshot(name)`, `restore(name)`, `snapshots()`, `delete_snapshot(name)` | same, `deleteSnapshot` | [The disk](manage.md#snapshots-and-copies), while it is stopped or with `restart` |
| `fork(name)`, `rename(name)` | `fork({ name })`, same | `fork` returns the copy |
| `stats()`, `console()` | same | Use of CPU, memory, disk and network; kernel messages |
| `alerts()`, `clear_alerts()`, `stop_on_alert()` | `alerts`, `clearAlerts`, `stopOnAlert` | [Warnings](manage.md#watch-for-unusual-behavior) about unusual behavior; `boxvm.alerts()` has those of all |
| `boxvm.prune()` | same | Deletes image disks that no sandbox uses |
| `start`, `stop`, `delete` | same | |

A command that fails is a result with a `code`, not an exception, unless you set
`check`. Errors of boxvm itself raise `BoxvmError`.

> If your program is killed, its private server ends too, but its sandboxes keep
> running. They are named `sdk-…`; find them with `boxvm ls` and delete them
> with `boxvm rm -f`.

## Agent frameworks

Each adapter turns one sandbox into tools: `run_command`, `write_file`,
`read_file` and `network_log`. Your program chooses the image, shared
directories and network rules. The model cannot change them.

| Framework | Python | TypeScript |
|---|---|---|
| Claude Agent SDK | `from boxvm.claude_agent_sdk import server` | `boxvm/claude-agent-sdk` |
| LangChain, LangGraph | `from boxvm.langchain import tools` | `boxvm/langchain` |
| OpenAI Agents SDK | `from boxvm.openai_agents import tools` | `boxvm/openai-agents` |
| Vercel AI SDK | | `boxvm/ai-sdk` |
| Anything else | `from boxvm import sandbox_tools` | `sandboxTools` from `boxvm` |

For example, with LangChain:

```python
from boxvm.langchain import tools
from langchain.agents import create_agent

agent = create_agent("anthropic:claude-opus-5-6", tools=tools(sandbox))
```

`sandbox_tools` returns a name, a description, a JSON schema and a function for
each tool, which is what most model APIs need.

These adapters add tools and remove none. If your framework has built-in shell
or file tools, turn those off, as the [examples](examples.md) do.

## Remote servers and Kubernetes

To use a running server, such as the [web UI on Kubernetes](kubernetes.md), set
`BOXVM_URL` and `BOXVM_TOKEN`, or pass `url` and `token`. To have the private
server use your current cluster, set `BOXVM_K8S=true`.

For a [remote machine](remote.md), pass its name as `host`: `Boxvm(host="big")` or
`Boxvm.connect({ host: "big" })`.
