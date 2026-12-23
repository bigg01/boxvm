# MCP plugins

An MCP plugin lets a sandbox use chosen tools of an external
[MCP](https://modelcontextprotocol.io) server, such as an issue tracker or a
documentation search. The sandbox needs no network access to that server and never
sees your login.

This is separate from the [network rules](network.md):

| | Network rules | MCP plugins |
|---|---|---|
| Decide | Which hosts it may connect to | Which tools it may call |
| Your login | Would have to be in the sandbox | Stays on your machine |
| Log | `boxvm net NAME log` | `boxvm mcps NAME log` |
| By default | Nothing is allowed | Nothing is allowed |

> Do not confuse this with `boxvm mcp`, which goes the other way: it lets an agent on
> your machine [use sandboxes](agents.md).

## Add a plugin

Describe the server in `~/.config/boxvm/mcp/NAME.toml`. This one needs no login:

```toml
# ~/.config/boxvm/mcp/deepwiki.toml
url = "https://mcp.deepwiki.com/mcp"
```

Ask the server which tools it has:

```console
$ boxvm mcps --tools deepwiki
-         ask_wiki_question                Ask any question about a GitHub repository's codebase and get an AI-powered answer
-         read_wiki_contents               View documentation about a GitHub repository.
-         read_wiki_structure              Get a list of documentation topics for a GitHub repository.
```

Then add the ones you want to allow. Everything else is refused:

```toml
tools = ["read_wiki_structure", "read_wiki_contents"]
```

| Setting | Meaning |
|---|---|
| `url` | Address of the server. Must be `https://`, or `http://` on your own machine |
| `tools` | Tools that sandboxes may call, by exact name |
| `token_file` | File with the token. A name without `/` is next to the plugin |
| `token_env` | Or: environment variable with the token |
| `header` | Header for the token, such as `X-API-Key`. Without it, the token is sent as `Authorization: Bearer` |

With `token_env`, the variable must be set where the sandbox is **started**. A file is
more reliable:

```console
$ install -m 600 /dev/null ~/.config/boxvm/mcp/github.token
$ $EDITOR ~/.config/boxvm/mcp/github.token      # paste the token, then: token_file = "github.token"
```

## Use it

```console
$ boxvm claude --mcp deepwiki                   # a new sandbox with Claude Code, already set up
$ boxvm create dev --mcp deepwiki               # any new sandbox
$ boxvm mcps dev allow deepwiki                 # an existing one
$ boxvm mcps dev remove deepwiki
```

Changes apply at once, also to the plugin's file. Other agents in the sandbox use this
address, with the transport "HTTP" and without a login:

```text
http://mcp.internal/deepwiki
```

To use a plugin in every sandbox of a kind, add it to a [profile](profiles.md) of your own:

```toml
mcp = ["deepwiki"]
```

A project cannot turn plugins on. `mcp` in a `boxvm.toml` is an error, and if a project
chooses one of your profiles, the plugins of that profile stay off.

## See what it did

```console
$ boxvm mcps                                    # all plugins and their tools
$ boxvm mcps dev log
2026-12-23T17:20:31Z allow deepwiki read_wiki_structure
2026-12-23T17:20:40Z deny  deepwiki ask_wiki_question  not in the list of tools
```

The log has no arguments or answers, because they can contain secrets.

## What it protects, and what not

```mermaid
flowchart LR
  agent["Agent in the sandbox"] -- "tool call" --> gw["boxvm on your machine:<br/>checks the tool, adds the login"]
  gw -- "HTTPS" --> server["MCP server"]
```

- **Allowed tools can still leak data.** An agent that may create an issue can write your
  code into it. Prefer tools that only read, and tokens with few rights.
- **Answers are not checked.** A document or issue can contain instructions for the agent.
- **The arguments are up to the agent.** If a tool can read every repository your token can
  read, so can the sandbox.
- Do not share the directory of a token file with a sandbox. boxvm hides
  `~/.config/boxvm` by itself, but not other places.

## Limits

- Only servers with the "streamable HTTP" transport, and only their tools; no resources or prompts.
- Login only with a token. Servers that need a browser login (OAuth) do not work yet.
- Only for sandboxes on this machine, not with `--host` or `--k8s`.
- Not in the web UI or terminal UI yet, except through a profile.
