# Claude Code, Codex and OpenCode

The plugin gives a coding agent tools to create sandboxes, run commands in them
and read or write their files. `boxvm` must be in your `PATH`.

**Claude Code**

```console
$ claude plugin marketplace add /path/to/this/repo
$ claude plugin install boxvm@boxvm
```

**Codex**

```console
$ codex plugin marketplace add /path/to/this/repo
$ codex plugin add boxvm@boxvm
```

**OpenCode**

```console
$ mkdir -p ~/.config/opencode/plugins
$ cp plugins/opencode/boxvm.js ~/.config/opencode/plugins/
```

**Pi**

```console
$ pi mcp add boxvm -- boxvm mcp
```

Any other MCP client can run `boxvm mcp` as a stdio server. To run an agent itself in a
sandbox, see [Pi, Hermes Agent and OpenMausBot](other-agents.md).

For a complete run, see the [example](example-claude.md). For more
ideas, see [Skills and example prompts](prompts.md).

## What an agent may do

An agent can be tricked by text it reads, so the plugin limits it. By default an
agent can:

- use only sandboxes it created. Their names start with `agent-`
- share only the directory it was started in. `.git/hooks` and `.git/config` are read-only in the sandbox
- allow only package registries and GitHub

It cannot change the network rules of an existing sandbox. When it needs another
host, it asks you to run `boxvm net NAME allow HOST`.

To change the limits, change the command the client runs:

```console
$ boxvm mcp --allow @pypi --allow internal.example.com:443 \
            --allow-mount ~/code --sandbox dev
```

`--allow` replaces the default list, and `--allow '*'` permits everything.

> These limits cover the boxvm tools only. An agent that can also run commands
> on your machine is limited by that agent's own permissions. To contain the
> agent itself, run it inside a sandbox: for Claude Code, use
> [`boxvm claude`](profiles.md#claude-code).

## Use sandboxes on Kubernetes

Set `BOXVM_K8S=true` in the environment of the agent. See [Kubernetes](kubernetes.md).
