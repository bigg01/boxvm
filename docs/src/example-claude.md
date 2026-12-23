# Example: Claude Code writes and runs a program

In this example, Claude Code writes a Python tool and its tests. It has no
access to your shell or files. The only way it can run anything is through
boxvm's MCP tools, inside a microVM.

```mermaid
sequenceDiagram
  participant C as Claude Code
  participant M as boxvm mcp
  participant V as Sandbox (microVM)
  participant P as Your project
  C->>M: sandbox_create (python:3.13-slim, @pypi, project)
  M->>V: start
  C->>M: sandbox_write_file mdtable.py, test_mdtable.py
  M->>V: write
  V->>P: shared directory
  C->>M: sandbox_exec pip install, pytest
  M->>V: run
  V-->>C: 6 passed
  C->>M: sandbox_exec fetch example.com
  V--xV: denied by the host
  C->>M: sandbox_network_log
  C->>M: sandbox_delete
```

## Run it

You need [Claude Code](https://code.claude.com), signed in. The example uses
your account and takes about a minute.

```console
$ make example
```

The files Claude writes end up in `examples/claude-code/project`. To use another
directory, run `examples/claude-code/run.sh DIR`.

## What happens

This is from a real run, shortened. Yours will differ in the details.

```text
> sandbox_create {"image": "docker.io/library/python:3.13-slim", "allow": ["@pypi"], "mounts": [...], "name": "mdtable"}
    Created and started sandbox agent-mdtable. Network: @pypi.

> sandbox_write_file {"sandbox": "agent-mdtable", "path": ".../project/mdtable.py"}
    wrote 2012 bytes
> sandbox_write_file {"sandbox": "agent-mdtable", "path": ".../project/test_mdtable.py"}
    wrote 1556 bytes

> sandbox_exec   python -m venv /tmp/venv && /tmp/venv/bin/pip install -q pytest
    exit code: 0
> sandbox_exec   /tmp/venv/bin/pytest -v ...
    test_mdtable.py::test_columns_are_aligned PASSED                         [ 16%]
    test_mdtable.py::test_pipes_are_escaped_and_counted_in_the_width PASSED  [ 33%]
    ...

> sandbox_exec   python -c "... urlopen('https://example.com') ..."
    urllib.error.URLError: <urlopen error [SSL: UNEXPECTED_EOF_WHILE_READING] ...>
> sandbox_network_log
    {"host":"pypi.org", "port":443, "verdict":"allow", ...}
    {"host":"example.com", "port":443, "verdict":"deny", "reason":"no allow rule matches", ...}

> sandbox_delete {"sandbox": "agent-mdtable"}
    deleted agent-mdtable
```

The sandbox and the packages installed in it are gone. The two source files
remain, and they belong to you.

A denied connection looks like a network error to the program. The log has the
real reason, so tell your agent to check it when a download fails.

## How it is set up

`mcp.json` starts the server and narrows what the agent may allow to PyPI:

```json
{{#include ../../examples/claude-code/mcp.json}}
```

`run.sh` starts Claude Code without its own tools:

| Option | Effect |
|---|---|
| `--tools ""` | Removes the built-in shell and file tools |
| `--strict-mcp-config --mcp-config mcp.json` | Loads boxvm and no other MCP server |
| `--allowedTools mcp__boxvm` | Uses boxvm's tools without asking each time |

It changes to the project directory first, because boxvm lets an agent share
only the directory it was started in.

The task itself is in `prompt.md`:

```text
{{#include ../../examples/claude-code/prompt.md}}
```

## Use it in your own sessions

[Install the plugin](agents.md), start `claude` in your project and ask for a
sandbox:

> Write a script that converts our CSV exports to Markdown. Test it in a boxvm
> sandbox with Python 3.13, and do not run it on my machine.

In a normal session Claude also keeps its own shell and file tools. Your
permission settings still decide when it may use those.

> Generated code in a shared directory is only contained while it runs in the
> sandbox. Read it before you run it on your machine.
